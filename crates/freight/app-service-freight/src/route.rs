//! 自動ルート候補（03章 §8、T-113）：下書きの IP（始点・経由点・終点）から、最短距離・勾配優先・バランス
//! （建設費モードなら建設費優先も）の候補を作り、制約を確かめて比較表にする。
//!
//! 1. 始点〜終点を含む範囲を格子（50〜200m）にし、粗い標高（DEM10B）を取る
//! 2. 経由点の間ごとに [`rail_geo::route_search::search`]（半径の制約付きの A*）
//! 3. Douglas–Peucker で IP にし、線形を解く。曲線が成り立たなければ間引きを強めてやり直す（最大4回）
//! 4. 縦断の自動生成・制約・構造物・建設費は縦断の計算（[`crate::profile`]）をそのまま使う
//!
//! trace: T-113

use crate::align::{solve, IpInput};
use crate::api::{ApiError, ApiResult};
use crate::network::Network;
use crate::profile::{self, ProfileInput};
use rail_core::geo::LonLat;
use rail_core::ErrorCode;
use rail_geo::route_search::{grid_extent, run_steps, search, simplify, ElevGrid, SearchSpec, Weights};
use rail_geo::Enu;
use rail_terrain::{TerrainError, TerrainProvider};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct CandidateInput {
    /// 始点・経由点・終点（下書きの IP。位置だけを使う）
    pub ips: Vec<IpInput>,
    #[serde(default)]
    pub cost_mode: bool,
    #[serde(default = "main")]
    pub class: String,
}

fn main() -> String {
    "main".into()
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CandidateStats {
    pub length_m: f64,
    pub max_grade_permil: f64,
    pub mean_grade_permil: f64,
    pub min_radius_m: Option<f64>,
    pub tunnel_m: f64,
    pub bridge_viaduct_m: f64,
    pub earthwork_m3: f64,
    /// 建設費モードのときだけ
    pub cost: Option<f64>,
    /// 制限速度いっぱいで走った時分（加減速なし）[秒]
    pub run_time_s: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CandidateView {
    pub key: &'static str,
    pub name: &'static str,
    pub ips: Vec<IpInput>,
    pub line: Vec<[f64; 2]>,
    pub stats: CandidateStats,
    /// 制約を満たす（確定できる）か
    pub valid: bool,
    pub errors: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CandidatesView {
    pub cell_m: f64,
    pub candidates: Vec<CandidateView>,
    pub notes: Vec<String>,
}

const MAX_LEN_M: f64 = 150_000.0;

fn err(n: u16, msg: impl Into<String>) -> ApiError {
    ApiError::new(ErrorCode::new("TRK", n), msg.into())
}

/// 標高の格子を作る。取得に失敗したら打ち切る（範囲外の点は水域扱い）。
fn elevation_grid(
    enu: &Enu,
    pts: &[(f64, f64)],
    cell: f64,
    terrain: &dyn TerrainProvider,
) -> ApiResult<ElevGrid> {
    let (x0, y0, nx, ny) = grid_extent(pts, cell);
    let mut z = Vec::with_capacity(nx * ny);
    for j in 0..ny {
        for i in 0..nx {
            let p = enu.to_lonlat(x0 + i as f64 * cell, y0 + j as f64 * cell);
            match terrain.elevation_coarse_at(p) {
                Ok(v) => z.push(v),
                Err(TerrainError::OutOfCoverage) => z.push(None),
                Err(e) => {
                    return Err(err(210, "地表の標高を取得できないため、ルート候補を作れません")
                        .with_detail(e.to_string()))
                }
            }
        }
    }
    Ok(ElevGrid {
        x0,
        y0,
        cell_m: cell,
        nx,
        ny,
        z,
    })
}

/// ルート候補を作る。
pub fn compute(
    input: &CandidateInput,
    terrain: &dyn TerrainProvider,
    net: &Network,
) -> ApiResult<CandidatesView> {
    if input.ips.len() < 2 {
        return Err(err(211, "始点と終点（IP を2つ以上）を置いてください"));
    }
    if input.ips.len() > 10 {
        return Err(err(211, "経由点は8つまでです"));
    }
    let origin = LonLat::new(input.ips[0].lon, input.ips[0].lat);
    let enu = Enu::new(origin);
    let pts: Vec<(f64, f64)> = input
        .ips
        .iter()
        .map(|p| enu.to_local(LonLat::new(p.lon, p.lat)))
        .collect();
    let dist: f64 = pts
        .windows(2)
        .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
        .sum();
    if dist > MAX_LEN_M {
        return Err(err(206, "ルート候補は 150 km までの区間で作ります"));
    }
    // 格子の大きさ：近ければ細かく。状態数が上限を超えるなら粗くする
    let spec = SearchSpec::default();
    let mut cell: f64 = if dist <= 8_000.0 {
        50.0
    } else if dist <= 40_000.0 {
        100.0
    } else {
        200.0
    };
    loop {
        let (_, _, nx, ny) = grid_extent(&pts, cell);
        if nx * ny * 16 * (run_steps(&spec, cell) + 1) <= spec.max_states {
            break;
        }
        cell *= 2.0;
    }
    let grid = elevation_grid(&enu, &pts, cell, terrain)?;
    let cells: Vec<(usize, usize)> = pts
        .iter()
        .map(|&(x, y)| {
            grid.cell_of(x, y)
                .ok_or_else(|| err(212, "IP が探索範囲の外にあります"))
        })
        .collect::<ApiResult<_>>()?;

    let mut sets: Vec<(&'static str, &'static str, Weights)> = vec![
        ("shortest", "最短距離", Weights::SHORTEST),
        ("gentle", "勾配優先", Weights::GENTLE),
        ("balanced", "バランス", Weights::BALANCED),
    ];
    if input.cost_mode {
        sets.push(("cost", "建設費優先", Weights::COST_FIRST));
    }
    let mut out = Vec::new();
    let mut notes = Vec::new();
    for (key, name, w) in sets {
        // 経由点の間ごとに探す
        let mut legs: Vec<Vec<(f64, f64)>> = Vec::new();
        let mut failed = None;
        for k in 0..cells.len() - 1 {
            match search(&grid, cells[k], cells[k + 1], &w, &spec) {
                Ok(path) => {
                    let mut leg: Vec<(f64, f64)> = path.iter().map(|c| grid.center(c.0, c.1)).collect();
                    // 端は格子の中心ではなく、置いた IP そのもの
                    if let Some(f) = leg.first_mut() {
                        *f = pts[k];
                    }
                    if let Some(l) = leg.last_mut() {
                        *l = pts[k + 1];
                    }
                    legs.push(leg);
                }
                Err(e) => {
                    failed = Some(e.to_string());
                    break;
                }
            }
        }
        if let Some(e) = failed {
            notes.push(format!("{name}：{e}"));
            continue;
        }
        // 間引きを強めながら、曲線が成り立つ IP の列を探す
        let mut chosen = None;
        for mult in [1.0, 2.0, 4.0, 8.0] {
            let mut ips_xy: Vec<(f64, f64)> = Vec::new();
            for leg in &legs {
                let s = simplify(leg, cell * mult);
                let skip = usize::from(!ips_xy.is_empty());
                ips_xy.extend(s.into_iter().skip(skip));
            }
            let ips: Vec<IpInput> = ips_xy
                .iter()
                .map(|&(x, y)| {
                    let p = enu.to_lonlat(x, y);
                    IpInput {
                        lon: p.lon,
                        lat: p.lat,
                        radius_m: None,
                        transition: true,
                    }
                })
                .collect();
            if let Ok(h) = solve(&ips) {
                if h.is_valid() {
                    chosen = Some((ips, h));
                    break;
                }
            }
        }
        let Some((ips, h)) = chosen else {
            notes.push(format!("{name}：曲線が成り立つ IP の列を作れませんでした"));
            continue;
        };
        let view = profile::compute_with(
            &ProfileInput {
                ips: ips.clone(),
                vips: None,
                manual_structures: vec![],
                class: input.class.clone(),
                relaxed: false,
                track_count: 1,
                cost_mode: true,
                ..Default::default()
            },
            terrain,
            net,
        )?;
        let len = view.total_len_m;
        let (mut gmax, mut gsum) = (0.0_f64, 0.0);
        for g in &view.grades {
            gmax = gmax.max(g.permil.abs());
            gsum += g.permil.abs() * (g.to_m - g.from_m);
        }
        let span_len = |k: &[&str]| -> f64 {
            view.structures
                .iter()
                .filter(|s| k.contains(&s.kind))
                .map(|s| s.to_m - s.from_m)
                .sum()
        };
        let earth = view
            .cost
            .as_ref()
            .and_then(|c| c.items.iter().find(|i| i.key == "earthwork").map(|i| i.quantity))
            .unwrap_or(0.0);
        let run_time: f64 = view
            .speed
            .iter()
            .map(|s| (s.to_m - s.from_m) / (s.v_kmh.max(5.0) / 3.6))
            .sum();
        let errors = view.violations.iter().filter(|v| v.error).count();
        let r1 = |v: f64| (v * 10.0).round() / 10.0;
        out.push(CandidateView {
            key,
            name,
            line: h.polyline(20.0).into_iter().map(|p| [p.lon, p.lat]).collect(),
            ips,
            stats: CandidateStats {
                length_m: len,
                max_grade_permil: r1(gmax),
                mean_grade_permil: r1(if len > 0.0 { gsum / len } else { 0.0 }),
                min_radius_m: h.curves.iter().map(|c| c.radius_m).reduce(f64::min),
                tunnel_m: r1(span_len(&["tunnel"])),
                bridge_viaduct_m: r1(span_len(&["bridge", "viaduct"])),
                earthwork_m3: earth.round(),
                cost: if input.cost_mode {
                    view.cost.as_ref().map(|c| c.total)
                } else {
                    None
                },
                run_time_s: run_time.round(),
            },
            valid: view.can_commit,
            errors,
        });
    }
    if out.is_empty() {
        return Err(err(
            213,
            "制約を満たすルート候補が見つかりません。経由点を足すか、範囲を変えてください",
        )
        .with_detail(notes.join("／")));
    }
    if !profile_ground_ok(terrain, origin) {
        notes.push("地表の標高（詳細）を取得できないため、縦断・構造物は地表なしで評価しています".into());
    }
    Ok(CandidatesView {
        cell_m: cell,
        candidates: out,
        notes,
    })
}

fn profile_ground_ok(terrain: &dyn TerrainProvider, p: LonLat) -> bool {
    terrain.elevation_at(p).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rail_terrain::{Attribution, Coverage, LayerId, TileBytes};

    /// 始点と終点の間に高さ 60m の丘（半径 1.5km）
    struct Hill;
    impl TerrainProvider for Hill {
        fn id(&self) -> &'static str {
            "hill"
        }
        fn coverage(&self) -> Coverage {
            Coverage {
                min: LonLat::new(120.0, 20.0),
                max: LonLat::new(150.0, 46.0),
            }
        }
        fn attribution(&self) -> Attribution {
            Attribution {
                text: "",
                url: "",
                processed_note: "",
            }
        }
        fn elevation_at(&self, p: LonLat) -> Result<Option<f64>, TerrainError> {
            let enu = Enu::new(LonLat::new(139.70, 35.60));
            let (x, y) = enu.to_local(p);
            let d = (x - 3000.0).hypot(y);
            Ok(Some(if d < 1500.0 {
                60.0 * (1.0 - d / 1500.0)
            } else {
                0.0
            }))
        }
        fn raster_tile(&self, _: LayerId, _: u8, _: u32, _: u32) -> Result<TileBytes, TerrainError> {
            Ok(TileBytes::Missing)
        }
    }

    struct Offline;
    impl TerrainProvider for Offline {
        fn id(&self) -> &'static str {
            "offline"
        }
        fn coverage(&self) -> Coverage {
            Hill.coverage()
        }
        fn attribution(&self) -> Attribution {
            Hill.attribution()
        }
        fn elevation_at(&self, _: LonLat) -> Result<Option<f64>, TerrainError> {
            Err(TerrainError::Decode("通信できません".into()))
        }
        fn raster_tile(&self, _: LayerId, _: u8, _: u32, _: u32) -> Result<TileBytes, TerrainError> {
            Ok(TileBytes::Missing)
        }
    }

    fn ip(lon: f64, lat: f64) -> IpInput {
        IpInput {
            lon,
            lat,
            radius_m: None,
            transition: true,
        }
    }

    #[test]
    fn three_candidates_satisfy_constraints() {
        let enu = Enu::new(LonLat::new(139.70, 35.60));
        let end = enu.to_lonlat(6000.0, 0.0);
        let input = CandidateInput {
            ips: vec![ip(139.70, 35.60), ip(end.lon, end.lat)],
            cost_mode: true,
            class: "main".into(),
        };
        let v = compute(&input, &Hill, &Network::default()).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(v.cell_m, 50.0);
        let keys: Vec<&str> = v.candidates.iter().map(|c| c.key).collect();
        assert_eq!(keys, vec!["shortest", "gentle", "balanced", "cost"]);
        for c in &v.candidates {
            assert!(c.valid, "{} は制約を満たす：{} 件のエラー", c.name, c.errors);
            assert!(
                c.stats.max_grade_permil <= 25.0 + 0.05,
                "{}：{}",
                c.name,
                c.stats.max_grade_permil
            );
            assert!(
                c.stats.min_radius_m.is_none_or(|r| r >= 400.0),
                "{}：{:?}",
                c.name,
                c.stats.min_radius_m
            );
            assert!(c.stats.cost.is_some() && c.stats.run_time_s > 0.0);
            assert!(c.ips.len() >= 2 && c.line.len() >= 2);
            // 端点は置いた IP のまま
            assert!((c.ips[0].lon - 139.70).abs() < 1e-9);
        }
        let len = |k: &str| {
            v.candidates
                .iter()
                .find(|c| c.key == k)
                .map(|c| c.stats.length_m)
                .unwrap_or(0.0)
        };
        assert!(
            len("shortest") <= len("gentle"),
            "最短距離が一番短い：{} {}",
            len("shortest"),
            len("gentle")
        );
        // 比較表の値は、同じ IP で縦断を計算し直した値と一致する
        let c = &v.candidates[1];
        let again = profile::compute_with(
            &ProfileInput {
                ips: c.ips.clone(),
                vips: None,
                manual_structures: vec![],
                class: "main".into(),
                relaxed: false,
                track_count: 1,
                cost_mode: true,
                ..Default::default()
            },
            &Hill,
            &Network::default(),
        )
        .unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(again.total_len_m, c.stats.length_m);
        assert_eq!(again.cost.map(|x| x.total), c.stats.cost);
        // 決定的（同じ入力なら同じ候補）
        let v2 = compute(&input, &Hill, &Network::default()).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(v2, v);
    }

    #[test]
    fn errors() {
        let one = CandidateInput {
            ips: vec![ip(139.7, 35.6)],
            cost_mode: false,
            class: "main".into(),
        };
        assert_eq!(
            compute(&one, &Hill, &Network::default()).err().map(|e| e.code),
            Some("E-TRK-211".into())
        );
        let far = CandidateInput {
            ips: vec![ip(135.0, 35.0), ip(137.0, 35.0)],
            cost_mode: false,
            class: "main".into(),
        };
        assert_eq!(
            compute(&far, &Hill, &Network::default()).err().map(|e| e.code),
            Some("E-TRK-206".into())
        );
        let near = CandidateInput {
            ips: vec![ip(139.70, 35.60), ip(139.72, 35.60)],
            cost_mode: false,
            class: "main".into(),
        };
        assert_eq!(
            compute(&near, &Offline, &Network::default())
                .err()
                .map(|e| e.code),
            Some("E-TRK-210".into())
        );
        // 建設費モードでなければ3案で、費用は出さない
        let v = compute(&near, &Hill, &Network::default()).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(v.candidates.len(), 3);
        assert!(v.candidates.iter().all(|c| c.stats.cost.is_none()));
    }

    /// 起伏のある地形（性能の計測用）
    struct Rolling;
    impl TerrainProvider for Rolling {
        fn id(&self) -> &'static str {
            "rolling"
        }
        fn coverage(&self) -> Coverage {
            Hill.coverage()
        }
        fn attribution(&self) -> Attribution {
            Hill.attribution()
        }
        fn elevation_at(&self, p: LonLat) -> Result<Option<f64>, TerrainError> {
            let (x, y) = Enu::new(LonLat::new(139.70, 35.60)).to_local(p);
            Ok(Some(
                80.0 + 60.0 * (x / 2300.0).sin() * (y / 1700.0).cos() + 25.0 * (x / 700.0 + y / 900.0).sin(),
            ))
        }
        fn raster_tile(&self, _: LayerId, _: u8, _: u32, _: u32) -> Result<TileBytes, TerrainError> {
            Ok(TileBytes::Missing)
        }
    }

    /// 直線距離 30km の性能（目標 10 秒以内、§8.2）。`cargo test --release -- --ignored route_30km` で測る
    #[test]
    #[ignore]
    fn route_30km_performance() {
        let end = Enu::new(LonLat::new(139.70, 35.60)).to_lonlat(30_000.0, 4_000.0);
        let input = CandidateInput {
            ips: vec![ip(139.70, 35.60), ip(end.lon, end.lat)],
            cost_mode: true,
            class: "main".into(),
        };
        let t = std::time::Instant::now();
        let v = compute(&input, &Rolling, &Network::default()).unwrap_or_else(|e| panic!("{e:?}"));
        let el = t.elapsed();
        eprintln!("30km：{:?}、格子 {}m、候補 {}", el, v.cell_m, v.candidates.len());
        for c in &v.candidates {
            eprintln!(
                "  {} {:.0}m 最大{}‰ 有効={}",
                c.name, c.stats.length_m, c.stats.max_grade_permil, c.valid
            );
        }
        assert!(el.as_secs_f64() < 10.0);
    }
}
