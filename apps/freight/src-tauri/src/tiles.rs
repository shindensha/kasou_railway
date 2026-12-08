//! 地図タイルのカスタムプロトコル `gsi`（03章 §1.1、T-103）。
//!
//! MapLibre には `gsi://localhost/{layer}/{z}/{x}/{y}`（Windows では `http://gsi.localhost/...`）を渡し、
//! この処理が Rust 側で国土地理院から取得して返す。WebView 自身は外部に接続しない（CSP で遮断）。
//! 取得したタイルは保存しない（OI-02）。応答にも `Cache-Control: no-store` を付ける。
//!
//! trace: T-103

use rail_terrain::{LayerId, TerrainProvider, TileBytes};
use std::sync::Arc;
use tauri::http::{header, Request, Response, StatusCode};

/// `/{layer}/{z}/{x}/{y}`（末尾の拡張子は無視）を解釈する。
pub fn parse_tile_path(path: &str) -> Option<(LayerId, u8, u32, u32)> {
    let mut it = path.trim_start_matches('/').split('/');
    let layer = LayerId::parse(it.next()?)?;
    let z: u8 = it.next()?.parse().ok()?;
    let x: u32 = it.next()?.parse().ok()?;
    let y_part = it.next()?;
    let y: u32 = y_part.split('.').next()?.parse().ok()?;
    if it.next().is_some() {
        return None;
    }
    Some((layer, z, x, y))
}

fn empty(status: StatusCode) -> Response<Vec<u8>> {
    Response::builder()
        .status(status)
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .body(Vec::new())
        .unwrap_or_else(|_| Response::new(Vec::new()))
}

/// リクエストを処理して応答を作る（ブロッキング。呼び出し側で別スレッドに出す）。
pub fn handle(terrain: &Arc<dyn TerrainProvider>, req: &Request<Vec<u8>>) -> Response<Vec<u8>> {
    let Some((layer, z, x, y)) = parse_tile_path(req.uri().path()) else {
        return empty(StatusCode::BAD_REQUEST);
    };
    match terrain.raster_tile(layer, z, x, y) {
        Ok(TileBytes::Image { bytes, content_type }) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, content_type)
            .header(header::CACHE_CONTROL, "no-store")
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
            .body(bytes)
            .unwrap_or_else(|_| empty(StatusCode::INTERNAL_SERVER_ERROR)),
        Ok(TileBytes::Missing) => empty(StatusCode::NOT_FOUND),
        Err(rail_terrain::TerrainError::BadZoom(_)) => empty(StatusCode::NOT_FOUND),
        Err(e) => {
            tracing::warn!(layer = layer.as_str(), z, x, y, error = %e, "地図タイルを取得できません");
            empty(StatusCode::BAD_GATEWAY)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rail_core::geo::LonLat;
    use rail_terrain::{Attribution, Coverage, ElevSample, TerrainError};

    struct Fake;
    impl TerrainProvider for Fake {
        fn id(&self) -> &'static str {
            "fake"
        }
        fn coverage(&self) -> Coverage {
            rail_terrain::gsi::JAPAN
        }
        fn attribution(&self) -> Attribution {
            rail_terrain::gsi::ATTRIBUTION
        }
        fn elevation_at(&self, _p: LonLat) -> Result<Option<f64>, TerrainError> {
            Ok(None)
        }
        fn elevation_profile(&self, _l: &[LonLat], _s: f64) -> Result<Vec<ElevSample>, TerrainError> {
            Ok(vec![])
        }
        fn raster_tile(&self, _l: LayerId, z: u8, x: u32, _y: u32) -> Result<TileBytes, TerrainError> {
            match (z, x) {
                (3, _) => Err(TerrainError::BadZoom(3)),
                (10, 0) => Ok(TileBytes::Missing),
                (10, 1) => Err(TerrainError::Fetch(rail_net::FetchError::Transport(
                    "offline".into(),
                ))),
                _ => Ok(TileBytes::Image {
                    bytes: b"png".to_vec(),
                    content_type: "image/png",
                }),
            }
        }
    }

    #[test]
    fn parse_paths() {
        assert_eq!(parse_tile_path("/pale/5/28/12"), Some((LayerId::Pale, 5, 28, 12)));
        assert_eq!(
            parse_tile_path("/std/18/232000/103000.png"),
            Some((LayerId::Std, 18, 232000, 103000))
        );
        for bad in [
            "",
            "/",
            "/pale/5/28",
            "/unknown/5/1/1",
            "/pale/a/1/1",
            "/pale/5/1/1/extra",
            "/../etc/passwd",
        ] {
            assert_eq!(parse_tile_path(bad), None, "{bad}");
        }
    }

    #[test]
    fn responses() {
        let t: Arc<dyn TerrainProvider> = Arc::new(Fake);
        let req = |p: &str| {
            Request::builder()
                .uri(format!("gsi://localhost{p}"))
                .body(Vec::new())
                .unwrap_or_default()
        };
        let ok = handle(&t, &req("/pale/12/3638/1612"));
        assert_eq!(ok.status(), StatusCode::OK);
        assert_eq!(
            ok.headers().get(header::CACHE_CONTROL).map(|v| v.as_bytes()),
            Some(&b"no-store"[..])
        );
        assert_eq!(handle(&t, &req("/pale/10/0/0")).status(), StatusCode::NOT_FOUND);
        assert_eq!(handle(&t, &req("/pale/10/1/0")).status(), StatusCode::BAD_GATEWAY);
        assert_eq!(handle(&t, &req("/pale/3/0/0")).status(), StatusCode::NOT_FOUND);
        assert_eq!(handle(&t, &req("/nope")).status(), StatusCode::BAD_REQUEST);
    }
}
