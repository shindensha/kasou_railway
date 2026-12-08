//! タイルの取得元。

use crate::webmerc::TileId;
use crate::TerrainError;
use rail_net::{Fetched, NetClient};
use std::sync::Arc;

/// 標高タイルの種類（03章 §2.1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DemLayer {
    /// 航空レーザ（第1優先、z15）
    Dem5a,
    /// 写真測量（第2優先、z15）
    Dem5b,
    /// 全国（第3優先、z14）
    Dem10b,
}

impl DemLayer {
    pub fn gsi_path(self) -> &'static str {
        match self {
            DemLayer::Dem5a => "dem5a_png",
            DemLayer::Dem5b => "dem5b_png",
            DemLayer::Dem10b => "dem_png",
        }
    }
    pub fn zoom(self) -> u8 {
        match self {
            DemLayer::Dem5a | DemLayer::Dem5b => 15,
            DemLayer::Dem10b => 14,
        }
    }
}

/// 取得するタイルの種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TileKind {
    Dem(DemLayer),
    /// 表示用（パス名, 拡張子）
    Raster(&'static str, &'static str),
}

/// タイルの取得元。`Ok(None)` はその位置にタイルがない（404）。
pub trait TileSource: Send + Sync {
    fn fetch(&self, kind: TileKind, t: TileId) -> Result<Option<Vec<u8>>, TerrainError>;
}

/// 国土地理院のタイル配信から取得する（[`NetClient`] 経由。保存はしない）。
pub struct NetTileSource {
    client: Arc<NetClient>,
}

impl NetTileSource {
    pub fn new(client: Arc<NetClient>) -> Self {
        Self { client }
    }

    pub fn url(kind: TileKind, t: TileId) -> String {
        let (path, ext) = match kind {
            TileKind::Dem(l) => (l.gsi_path(), "png"),
            TileKind::Raster(p, e) => (p, e),
        };
        format!(
            "https://cyberjapandata.gsi.go.jp/xyz/{path}/{}/{}/{}.{ext}",
            t.z, t.x, t.y
        )
    }
}

impl TileSource for NetTileSource {
    fn fetch(&self, kind: TileKind, t: TileId) -> Result<Option<Vec<u8>>, TerrainError> {
        match self.client.get(&Self::url(kind, t))? {
            Fetched::Ok { body, .. } => Ok(Some(body)),
            Fetched::NotFound => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_allowed_by_policy() {
        let p = rail_net::NetPolicy::gsi_only();
        let t = TileId {
            z: 15,
            x: 29105,
            y: 12903,
        };
        for k in [
            TileKind::Dem(DemLayer::Dem5a),
            TileKind::Dem(DemLayer::Dem5b),
            TileKind::Dem(DemLayer::Dem10b),
            TileKind::Raster("pale", "png"),
            TileKind::Raster("seamlessphoto", "jpg"),
        ] {
            let u = NetTileSource::url(k, t);
            assert!(p.check(&u).is_ok(), "{u}");
        }
        assert_eq!(
            NetTileSource::url(
                TileKind::Dem(DemLayer::Dem10b),
                TileId {
                    z: 14,
                    x: 14552,
                    y: 6451
                }
            ),
            "https://cyberjapandata.gsi.go.jp/xyz/dem_png/14/14552/6451.png"
        );
    }
}
