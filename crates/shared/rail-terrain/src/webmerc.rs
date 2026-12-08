//! 経緯度 ⇔ タイル座標（Web メルカトル、03章 §2.3）。

use rail_core::geo::LonLat;

/// タイル番号。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileId {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

pub const TILE_PX: u32 = 256;

/// ズーム `z` の世界全体の画素座標（実数）。タイル (x,y) の画素 (i,j) は `(x*256+i, y*256+j)`。
pub fn world_px(p: LonLat, z: u8) -> (f64, f64) {
    let n = f64::from(1u32 << z) * f64::from(TILE_PX);
    let lat = p.lat.clamp(-85.051_128_78, 85.051_128_78).to_radians();
    let x = (p.lon + 180.0) / 360.0 * n;
    let y = (1.0 - (lat.tan() + 1.0 / lat.cos()).ln() / std::f64::consts::PI) / 2.0 * n;
    (x, y)
}

/// 画素座標 → 経緯度（`world_px` の逆）。
pub fn from_world_px(x: f64, y: f64, z: u8) -> LonLat {
    let n = f64::from(1u32 << z) * f64::from(TILE_PX);
    let lon = x / n * 360.0 - 180.0;
    let lat = (std::f64::consts::PI * (1.0 - 2.0 * y / n))
        .sinh()
        .atan()
        .to_degrees();
    LonLat::new(lon, lat)
}

/// 経緯度を含むタイル。
pub fn tile_of(p: LonLat, z: u8) -> TileId {
    let (x, y) = world_px(p, z);
    TileId {
        z,
        x: (x / f64::from(TILE_PX)).floor() as u32,
        y: (y / f64::from(TILE_PX)).floor() as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_tile() {
        // 東京駅付近は z14 で (14552, 6451)
        let t = tile_of(LonLat::new(139.7671, 35.6812), 14);
        assert_eq!((t.x, t.y), (14552, 6451));
        assert_eq!(tile_of(LonLat::new(0.0, 0.0), 1), TileId { z: 1, x: 1, y: 1 });
    }

    #[test]
    fn roundtrip() {
        for &(lon, lat) in &[
            (139.7671, 35.6812),
            (130.4017, 33.5904),
            (141.3544, 43.0618),
            (127.6809, 26.2124),
        ] {
            let (x, y) = world_px(LonLat::new(lon, lat), 15);
            let p = from_world_px(x, y, 15);
            assert!((p.lon - lon).abs() < 1e-9 && (p.lat - lat).abs() < 1e-9);
        }
    }
}
