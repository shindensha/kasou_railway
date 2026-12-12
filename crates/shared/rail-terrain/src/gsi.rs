//! 国土地理院の標高タイルによる [`TerrainProvider`]（03章 §2）。
//!
//! - 画素単位の優先合成：z15 の DEM5A → 無効なら DEM5B → 無効なら DEM10B（z14 を補間）
//! - 任意点は画素中心に値があるとみなした双一次補間。4点に無効値があれば有効点だけの重み付き平均、
//!   すべて無効なら None
//! - デコード済みの標高タイルはメモリ上にだけ一時保持（既定 64 枚 ≒ 16MB、古いものから捨てる）

use crate::dem::DemTile;
use crate::source::{DemLayer, TileKind, TileSource};
use crate::webmerc::{world_px, TileId, TILE_PX};
use crate::{Attribution, Coverage, LayerId, TerrainError, TerrainProvider, TileBytes};
use rail_core::geo::LonLat;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};

pub const ATTRIBUTION: Attribution = Attribution {
    text: "出典：国土地理院（地理院タイル）",
    url: "https://maps.gsi.go.jp/development/ichiran.html",
    processed_note: "地理院タイル（標高タイル）を加工して作成",
};

/// 日本の外接矩形（与那国島〜南鳥島、沖ノ鳥島〜択捉島を含む）。
pub const JAPAN: Coverage = Coverage {
    min: LonLat {
        lon: 122.0,
        lat: 20.0,
    },
    max: LonLat {
        lon: 154.5,
        lat: 46.0,
    },
};

type Key = (DemLayer, TileId);

/// タイル不在（404）の記憶上限（実データを持たないため軽量。ディスクには書かない）
const MISSING_CAP: usize = 4096;

/// デコード済みタイルのメモリ上の一時保持（ディスクには書かない）。
/// 404（不在）は実データを持たないので、実タイルの上限（既定 64 枚）とは別に保持する。
struct MemCache {
    cap: usize,
    map: BTreeMap<Key, Arc<DemTile>>,
    order: VecDeque<Key>,
    missing: BTreeSet<Key>,
    missing_order: VecDeque<Key>,
}

impl MemCache {
    fn get(&mut self, k: &Key) -> Option<Option<Arc<DemTile>>> {
        if let Some(v) = self.map.get(k).cloned() {
            self.order.retain(|x| x != k);
            self.order.push_back(*k);
            return Some(Some(v));
        }
        if self.missing.contains(k) {
            return Some(None);
        }
        None
    }
    fn put(&mut self, k: Key, v: Option<Arc<DemTile>>) {
        match v {
            Some(tile) => {
                self.missing.remove(&k);
                if self.map.insert(k, tile).is_none() {
                    self.order.push_back(k);
                }
                while self.map.len() > self.cap {
                    match self.order.pop_front() {
                        Some(old) => {
                            self.map.remove(&old);
                        }
                        None => break,
                    }
                }
            }
            None => {
                if self.missing.insert(k) {
                    self.missing_order.push_back(k);
                }
                while self.missing.len() > MISSING_CAP {
                    match self.missing_order.pop_front() {
                        Some(old) => {
                            self.missing.remove(&old);
                        }
                        None => break,
                    }
                }
            }
        }
    }
}

pub struct GsiTerrain {
    source: Box<dyn TileSource>,
    cache: Mutex<MemCache>,
}

impl GsiTerrain {
    pub fn new(source: Box<dyn TileSource>) -> Self {
        Self::with_capacity(source, 64)
    }

    pub fn with_capacity(source: Box<dyn TileSource>, tiles: usize) -> Self {
        Self {
            source,
            cache: Mutex::new(MemCache {
                cap: tiles.max(4),
                map: BTreeMap::new(),
                order: VecDeque::new(),
                missing: BTreeSet::new(),
                missing_order: VecDeque::new(),
            }),
        }
    }

    fn tile(&self, layer: DemLayer, t: TileId) -> Result<Option<Arc<DemTile>>, TerrainError> {
        let key = (layer, t);
        if let Some(v) = self.lock().get(&key) {
            return Ok(v);
        }
        let v = match self.source.fetch(TileKind::Dem(layer), t)? {
            Some(bytes) => Some(Arc::new(DemTile::decode_png(&bytes)?)),
            None => None,
        };
        self.lock().put(key, v.clone());
        Ok(v)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MemCache> {
        match self.cache.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }

    /// あるズームの世界画素 (gi, gj) の値を1枚のレイヤから読む。
    fn pixel(&self, layer: DemLayer, gi: i64, gj: i64) -> Result<Option<f64>, TerrainError> {
        let z = layer.zoom();
        let n = i64::from(1u32 << z) * i64::from(TILE_PX);
        if gi < 0 || gj < 0 || gi >= n || gj >= n {
            return Ok(None);
        }
        let t = TileId {
            z,
            x: (gi / i64::from(TILE_PX)) as u32,
            y: (gj / i64::from(TILE_PX)) as u32,
        };
        Ok(self
            .tile(layer, t)?
            .and_then(|tile| tile.get((gi % i64::from(TILE_PX)) as u32, (gj % i64::from(TILE_PX)) as u32)))
    }

    /// z15 の画素 (gi, gj) の合成値：DEM5A → DEM5B → DEM10B（z14 で補間）。
    fn z15_value(&self, gi: i64, gj: i64) -> Result<Option<f64>, TerrainError> {
        if let Some(v) = self.pixel(DemLayer::Dem5a, gi, gj)? {
            return Ok(Some(v));
        }
        if let Some(v) = self.pixel(DemLayer::Dem5b, gi, gj)? {
            return Ok(Some(v));
        }
        // z15 の画素中心を z14 の画素座標にすると ((gi+0.5)/2, (gj+0.5)/2)
        let (x14, y14) = ((gi as f64 + 0.5) / 2.0, (gj as f64 + 0.5) / 2.0);
        self.bilinear(x14, y14, &|i, j| self.pixel(DemLayer::Dem10b, i, j))
    }

    /// 画素中心に値があるとみなした双一次補間（無効値は除いて重みを付け直す）。
    fn bilinear(
        &self,
        x: f64,
        y: f64,
        value: &dyn Fn(i64, i64) -> Result<Option<f64>, TerrainError>,
    ) -> Result<Option<f64>, TerrainError> {
        let (fx, fy) = (x - 0.5, y - 0.5);
        let (i0, j0) = (fx.floor() as i64, fy.floor() as i64);
        let (tx, ty) = (fx - fx.floor(), fy - fy.floor());
        const EPS: f64 = 1e-12;
        let mut sum = 0.0;
        let mut wsum = 0.0;
        for (di, dj, w) in [
            (0, 0, (1.0 - tx) * (1.0 - ty)),
            (1, 0, tx * (1.0 - ty)),
            (0, 1, (1.0 - tx) * ty),
            (1, 1, tx * ty),
        ] {
            if w <= EPS {
                continue; // 重み 0 の画素は読まない（画素中心ちょうどなら1画素だけ読む）
            }
            if let Some(v) = value(i0 + di, j0 + dj)? {
                sum += v * w;
                wsum += w;
            }
        }
        Ok(if wsum > EPS { Some(sum / wsum) } else { None })
    }
}

impl TerrainProvider for GsiTerrain {
    fn id(&self) -> &'static str {
        "gsi-jp"
    }
    fn coverage(&self) -> Coverage {
        JAPAN
    }
    fn attribution(&self) -> Attribution {
        ATTRIBUTION
    }

    fn elevation_at(&self, p: LonLat) -> Result<Option<f64>, TerrainError> {
        if !JAPAN.contains(p) {
            return Err(TerrainError::OutOfCoverage);
        }
        let (x, y) = world_px(p, 15);
        self.bilinear(x, y, &|i, j| self.z15_value(i, j))
    }

    /// DEM10B（z14）だけを補間する。z15 の3層を読むより取得するタイルが少ない（T-113）。
    fn elevation_coarse_at(&self, p: LonLat) -> Result<Option<f64>, TerrainError> {
        if !JAPAN.contains(p) {
            return Err(TerrainError::OutOfCoverage);
        }
        let (x, y) = world_px(p, 14);
        self.bilinear(x, y, &|i, j| self.pixel(DemLayer::Dem10b, i, j))
    }

    fn raster_tile(&self, layer: LayerId, z: u8, x: u32, y: u32) -> Result<TileBytes, TerrainError> {
        let (zmin, zmax) = layer.zoom_range();
        if z < zmin || z > zmax {
            return Err(TerrainError::BadZoom(z));
        }
        let n = 1u32 << z;
        if x >= n || y >= n {
            return Ok(TileBytes::Missing);
        }
        let (path, ext) = layer.gsi_path();
        Ok(
            match self
                .source
                .fetch(TileKind::Raster(path, ext), TileId { z, x, y })?
            {
                Some(bytes) => TileBytes::Image {
                    bytes,
                    content_type: if ext == "jpg" { "image/jpeg" } else { "image/png" },
                },
                None => TileBytes::Missing,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dem::encode_png;
    use crate::webmerc::from_world_px;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// (レイヤ, z, x, y) → 画素ごとの標高の関数。登録のないタイルは 404。
    type PixelFn = Box<dyn Fn(i64, i64) -> Option<f64> + Send + Sync>;

    struct FakeSource {
        layers: BTreeMap<DemLayer, PixelFn>,
        /// 404 にするタイル
        missing: Vec<(DemLayer, TileId)>,
        calls: Arc<AtomicUsize>,
    }

    impl TileSource for FakeSource {
        fn fetch(&self, kind: TileKind, t: TileId) -> Result<Option<Vec<u8>>, TerrainError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let TileKind::Dem(layer) = kind else {
                return Ok(Some(b"raster".to_vec()));
            };
            if self.missing.contains(&(layer, t)) {
                return Ok(None);
            }
            let Some(f) = self.layers.get(&layer) else {
                return Ok(None);
            };
            let (ox, oy) = (i64::from(t.x) * 256, i64::from(t.y) * 256);
            encode_png(|i, j| f(ox + i64::from(i), oy + i64::from(j))).map(Some)
        }
    }

    // 東京駅付近の z15 の世界画素
    fn base() -> (i64, i64) {
        let (x, y) = world_px(LonLat::new(139.7671, 35.6812), 15);
        (x.floor() as i64, y.floor() as i64)
    }

    fn center(gi: i64, gj: i64) -> LonLat {
        from_world_px(gi as f64 + 0.5, gj as f64 + 0.5, 15)
    }

    fn src(layers: Vec<(DemLayer, PixelFn)>, missing: Vec<(DemLayer, TileId)>) -> FakeSource {
        FakeSource {
            layers: layers.into_iter().collect(),
            missing,
            calls: Arc::new(AtomicUsize::new(0)),
        }
    }

    #[test]
    fn pixel_center_is_exact_and_between_is_bilinear() -> Result<(), TerrainError> {
        // 標高 = 10 + 0.01·i（i は世界画素の列）。補間は線形なので中間点も厳密に出る
        let f: PixelFn = Box::new(|i, _j| Some(10.0 + 0.01 * (i % 10_000) as f64));
        let g = GsiTerrain::new(Box::new(src(vec![(DemLayer::Dem5a, f)], vec![])));
        let (gi, gj) = base();
        let h = g.elevation_at(center(gi, gj))?.unwrap_or(f64::NAN);
        assert!(
            (h - (10.0 + 0.01 * (gi % 10_000) as f64)).abs() < 0.005,
            "画素中心は直読値（±0.05m 以内）: {h}"
        );
        let mid = from_world_px(gi as f64 + 1.0, gj as f64 + 0.5, 15);
        let hm = g.elevation_at(mid)?.unwrap_or(f64::NAN);
        assert!(
            (hm - (10.0 + 0.01 * ((gi % 10_000) as f64 + 0.5))).abs() < 0.005,
            "{hm}"
        );
        Ok(())
    }

    #[test]
    fn invalid_pixels_are_skipped_and_all_invalid_is_none() -> Result<(), TerrainError> {
        let (gi, gj) = base();
        // 左の画素だけ無効（海岸線）、右は 20m
        let f: PixelFn = Box::new(move |i, _| if i <= gi { None } else { Some(20.0) });
        let g = GsiTerrain::new(Box::new(src(vec![(DemLayer::Dem5a, f)], vec![])));
        let mid = from_world_px(gi as f64 + 1.0, gj as f64 + 0.5, 15);
        assert_eq!(g.elevation_at(mid)?, Some(20.0), "有効な点だけで平均");
        assert_eq!(g.elevation_at(center(gi, gj))?, None, "全部無効（海）なら None");
        // (128,0,0) が並ぶタイル＝すべて無効
        let sea: PixelFn = Box::new(|_, _| None);
        let g2 = GsiTerrain::new(Box::new(src(vec![(DemLayer::Dem5a, sea)], vec![])));
        assert_eq!(g2.elevation_at(center(gi, gj))?, None);
        Ok(())
    }

    #[test]
    fn priority_dem5a_then_5b_then_10b() -> Result<(), TerrainError> {
        let (gi, gj) = base();
        let t15 = TileId {
            z: 15,
            x: (gi / 256) as u32,
            y: (gj / 256) as u32,
        };
        let a: PixelFn = Box::new(|_, _| Some(100.0));
        let b: PixelFn = Box::new(|_, _| Some(200.0));
        let c: PixelFn = Box::new(|_, _| Some(300.0));
        let p = center(gi, gj);
        // 5A があれば 5A
        let g = GsiTerrain::new(Box::new(src(
            vec![(DemLayer::Dem5a, a), (DemLayer::Dem5b, b), (DemLayer::Dem10b, c)],
            vec![],
        )));
        assert_eq!(g.elevation_at(p)?, Some(100.0));
        // 5A のタイルが無ければ 5B
        let b2: PixelFn = Box::new(|_, _| Some(200.0));
        let c2: PixelFn = Box::new(|_, _| Some(300.0));
        let g = GsiTerrain::new(Box::new(src(
            vec![(DemLayer::Dem5b, b2), (DemLayer::Dem10b, c2)],
            vec![],
        )));
        assert_eq!(g.elevation_at(p)?, Some(200.0));
        // 5A・5B とも無効なら DEM10B（z14 を補間）
        let a3: PixelFn = Box::new(|_, _| None);
        let c3: PixelFn = Box::new(|i, _| Some(300.0 + (i % 2) as f64));
        let g = GsiTerrain::new(Box::new(src(
            vec![(DemLayer::Dem5a, a3), (DemLayer::Dem10b, c3)],
            vec![(DemLayer::Dem5b, t15)],
        )));
        let h = g.elevation_at(p)?.unwrap_or(f64::NAN);
        assert!((300.0..=301.0).contains(&h), "{h}");
        Ok(())
    }

    #[test]
    fn coarse_reads_only_dem10b() -> Result<(), TerrainError> {
        // 5A は 100m、10B は 300m：粗い標高は 10B だけを読む（T-113）
        let a: PixelFn = Box::new(|_, _| Some(100.0));
        let c: PixelFn = Box::new(|_, _| Some(300.0));
        let s = src(vec![(DemLayer::Dem5a, a), (DemLayer::Dem10b, c)], vec![]);
        let calls = s.calls.clone();
        let g = GsiTerrain::new(Box::new(s));
        let (gi, gj) = base();
        assert_eq!(g.elevation_coarse_at(center(gi, gj))?, Some(300.0));
        assert_eq!(calls.load(Ordering::SeqCst), 1, "10B のタイル1枚だけ");
        assert!(matches!(
            g.elevation_coarse_at(LonLat::new(0.0, 0.0)),
            Err(TerrainError::OutOfCoverage)
        ));
        Ok(())
    }

    #[test]
    fn tiles_are_fetched_once_and_out_of_range_is_rejected() -> Result<(), TerrainError> {
        let f: PixelFn = Box::new(|_, _| Some(5.0));
        let s = src(vec![(DemLayer::Dem5a, f)], vec![]);
        let counter = s.calls.clone();
        let g = GsiTerrain::new(Box::new(s));
        let (gi, gj) = base();
        for k in 0..50 {
            g.elevation_at(from_world_px(
                gi as f64 + 0.3 + k as f64 * 0.1,
                gj as f64 + 0.7,
                15,
            ))?;
        }
        let calls = counter.load(Ordering::SeqCst);
        assert!(calls <= 4, "同じタイルを何度も取りに行かない（{calls} 回）");
        assert!(matches!(
            g.elevation_at(LonLat::new(0.0, 0.0)),
            Err(TerrainError::OutOfCoverage)
        ));
        assert!(matches!(
            g.raster_tile(LayerId::Pale, 3, 0, 0),
            Err(TerrainError::BadZoom(3))
        ));
        assert!(matches!(
            g.raster_tile(LayerId::Photo, 10, 900, 400),
            Ok(TileBytes::Image {
                content_type: "image/jpeg",
                ..
            })
        ));
        Ok(())
    }

    #[test]
    fn profile_samples_every_step_with_endpoints() -> Result<(), TerrainError> {
        let f: PixelFn = Box::new(|_, _| Some(1.0));
        let g = GsiTerrain::new(Box::new(src(vec![(DemLayer::Dem5a, f)], vec![])));
        let a = LonLat::new(139.7671, 35.6812);
        let b = LonLat::new(139.7671 + 0.001, 35.6812); // 約 90m 東
        let s = g.elevation_profile(&[a, b], 10.0)?;
        let len = a.haversine(&b).0;
        assert_eq!(s.first().map(|x| x.dist_m), Some(0.0));
        assert!((s.last().map(|x| x.dist_m).unwrap_or(0.0) - len).abs() < 1e-9);
        assert_eq!(s.len(), (len / 10.0).ceil() as usize + 1);
        assert!(s.iter().all(|x| x.elev_m == Some(1.0)));
        Ok(())
    }

    #[test]
    fn missing_tiles_do_not_evict_loaded_tiles() -> Result<(), TerrainError> {
        // 404（不在）のタイルが増えても、デコード済み実タイルのキャッシュ枠（cap=4）を押し出さない
        let (gi, gj) = base();
        let tx0 = gi / 256;
        let f: PixelFn = Box::new(move |i, _| if i / 256 == tx0 { Some(12.0) } else { None });
        let s = src(vec![(DemLayer::Dem5a, f)], vec![]);
        let calls = s.calls.clone();
        let g = GsiTerrain::with_capacity(Box::new(s), 4);
        assert_eq!(g.elevation_at(center(gi, gj))?, Some(12.0));
        // 別の 8 タイル（DEM10B は不在）を参照して 404 記憶を増やす
        for k in 1..=8 {
            let _ = g.elevation_coarse_at(center(gi + k * 512, gj))?;
        }
        let after_first = calls.load(Ordering::SeqCst);
        // 同じ実タイルと 404 タイルを再参照しても HTTP 取得が増えない
        assert_eq!(g.elevation_at(center(gi, gj))?, Some(12.0));
        for k in 1..=8 {
            let _ = g.elevation_coarse_at(center(gi + k * 512, gj))?;
        }
        assert_eq!(calls.load(Ordering::SeqCst), after_first);
        Ok(())
    }
}
