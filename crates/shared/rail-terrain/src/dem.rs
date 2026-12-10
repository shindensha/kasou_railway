//! 標高 PNG のデコード（03章 §2.2）。
//!
//! ```text
//! x = R·2^16 + G·2^8 + B
//! x <  2^23 : h = x · 0.01 [m]
//! x =  2^23 : 無効値（(R,G,B) = (128,0,0)）
//! x >  2^23 : h = (x − 2^24) · 0.01 [m]
//! ```

use crate::webmerc::TILE_PX;
use crate::TerrainError;

/// 1画素の標高（None＝無効値）。
pub fn decode_rgb(r: u8, g: u8, b: u8) -> Option<f64> {
    let x = (i64::from(r) << 16) | (i64::from(g) << 8) | i64::from(b);
    const H: i64 = 1 << 23;
    match x.cmp(&H) {
        std::cmp::Ordering::Less => Some(x as f64 * 0.01),
        std::cmp::Ordering::Equal => None,
        std::cmp::Ordering::Greater => Some((x - (1 << 24)) as f64 * 0.01),
    }
}

/// 標高 → RGB（テスト用・ツール用）。
pub fn encode_rgb(h: Option<f64>) -> (u8, u8, u8) {
    match h {
        None => (128, 0, 0),
        Some(h) => {
            let mut x = (h * 100.0).round() as i64;
            if x < 0 {
                x += 1 << 24;
            }
            (
                ((x >> 16) & 0xff) as u8,
                ((x >> 8) & 0xff) as u8,
                (x & 0xff) as u8,
            )
        }
    }
}

/// デコード済みの標高タイル（256×256、[m]、None＝無効）。
#[derive(Debug, Clone, PartialEq)]
pub struct DemTile {
    /// 行優先。無効値は NaN で持つ（メモリ節約のため f32）。
    data: Vec<f32>,
}

impl DemTile {
    pub fn get(&self, i: u32, j: u32) -> Option<f64> {
        if i >= TILE_PX || j >= TILE_PX {
            return None;
        }
        let v = *self.data.get((j * TILE_PX + i) as usize)?;
        if v.is_nan() {
            None
        } else {
            Some(f64::from(v))
        }
    }

    /// すべて無効値のタイル。
    pub fn empty() -> Self {
        Self {
            data: vec![f32::NAN; (TILE_PX * TILE_PX) as usize],
        }
    }

    pub fn from_fn(f: impl Fn(u32, u32) -> Option<f64>) -> Self {
        let mut data = Vec::with_capacity((TILE_PX * TILE_PX) as usize);
        for j in 0..TILE_PX {
            for i in 0..TILE_PX {
                data.push(f(i, j).map(|v| v as f32).unwrap_or(f32::NAN));
            }
        }
        Self { data }
    }

    /// PNG（RGB / RGBA / パレット）をデコードする。
    pub fn decode_png(bytes: &[u8]) -> Result<Self, TerrainError> {
        let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
        dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = dec.read_info().map_err(|e| TerrainError::Decode(e.to_string()))?;
        let header = reader.info();
        if header.width != TILE_PX || header.height != TILE_PX {
            return Err(TerrainError::Decode(format!(
                "画像の大きさが {}×{} です",
                header.width, header.height
            )));
        }
        let size = reader
            .output_buffer_size()
            .ok_or_else(|| TerrainError::Decode("画像が大きすぎます".into()))?;
        let mut buf = vec![0u8; size];
        let info = reader
            .next_frame(&mut buf)
            .map_err(|e| TerrainError::Decode(e.to_string()))?;
        if info.width != TILE_PX || info.height != TILE_PX {
            return Err(TerrainError::Decode(format!(
                "画像の大きさが {}×{} です",
                info.width, info.height
            )));
        }
        let ch = match info.color_type {
            png::ColorType::Rgb => 3,
            png::ColorType::Rgba => 4,
            other => {
                return Err(TerrainError::Decode(format!(
                    "対応していない色形式です（{other:?}）"
                )))
            }
        };
        let mut data = Vec::with_capacity((TILE_PX * TILE_PX) as usize);
        for j in 0..TILE_PX as usize {
            let row = &buf[j * info.line_size..j * info.line_size + TILE_PX as usize * ch];
            for px in row.chunks_exact(ch) {
                // 透明（α=0）の画素も無効扱い
                let transparent = ch == 4 && px[3] == 0;
                let v = if transparent {
                    None
                } else {
                    decode_rgb(px[0], px[1], px[2])
                };
                data.push(v.map(|v| v as f32).unwrap_or(f32::NAN));
            }
        }
        Ok(Self { data })
    }
}

/// テスト・ツール用：標高の関数から PNG を作る。
pub fn encode_png(f: impl Fn(u32, u32) -> Option<f64>) -> Result<Vec<u8>, TerrainError> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, TILE_PX, TILE_PX);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc
            .write_header()
            .map_err(|e| TerrainError::Decode(e.to_string()))?;
        let mut buf = Vec::with_capacity((TILE_PX * TILE_PX * 3) as usize);
        for j in 0..TILE_PX {
            for i in 0..TILE_PX {
                let (r, g, b) = encode_rgb(f(i, j));
                buf.extend_from_slice(&[r, g, b]);
            }
        }
        w.write_image_data(&buf)
            .map_err(|e| TerrainError::Decode(e.to_string()))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formula() {
        assert_eq!(decode_rgb(128, 0, 0), None);
        assert_eq!(decode_rgb(0, 0, 0), Some(0.0));
        assert_eq!(decode_rgb(0, 0, 1), Some(0.01));
        // 3776.24m（富士山頂付近の値の例）= 377624 = 0x05_C3_18
        assert!((decode_rgb(0x05, 0xC3, 0x18).unwrap_or(0.0) - 3776.24).abs() < 1e-9);
        // 負の値：-1.00m = 2^24 - 100
        let (r, g, b) = encode_rgb(Some(-1.0));
        assert_eq!((r, g, b), (0xff, 0xff, 0x9c));
        assert!((decode_rgb(r, g, b).unwrap_or(0.0) + 1.0).abs() < 1e-9);
        for h in [-412.34, -0.01, 0.0, 12.34, 3776.24, 8848.86] {
            let (r, g, b) = encode_rgb(Some(h));
            assert!((decode_rgb(r, g, b).unwrap_or(f64::NAN) - h).abs() < 1e-9, "{h}");
        }
    }

    #[test]
    fn png_roundtrip_with_invalid() -> Result<(), TerrainError> {
        let bytes = encode_png(|i, j| {
            if i == 5 && j == 7 {
                None
            } else {
                Some(f64::from(i) + f64::from(j) * 0.01)
            }
        })?;
        let t = DemTile::decode_png(&bytes)?;
        assert_eq!(t.get(5, 7), None);
        assert!((t.get(10, 20).unwrap_or(0.0) - 10.20).abs() < 1e-4);
        assert!((t.get(255, 255).unwrap_or(0.0) - 257.55).abs() < 1e-4);
        assert!(DemTile::decode_png(b"not png").is_err());
        assert_eq!(t.get(TILE_PX, 0), None);
        assert_eq!(t.get(0, TILE_PX), None);
        // 256×256 以外の PNG はバッファ確保前に拒否する
        let mut small = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut small, 1, 1);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc
                .write_header()
                .map_err(|e| TerrainError::Decode(e.to_string()))?;
            w.write_image_data(&[0, 0, 0])
                .map_err(|e| TerrainError::Decode(e.to_string()))?;
        }
        assert!(DemTile::decode_png(&small).is_err());
        Ok(())
    }
}
