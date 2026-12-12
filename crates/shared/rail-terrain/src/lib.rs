//! # rail-terrain
//!
//! 地形の読み取り（03章 §2、02章 §4.1 `TerrainProvider`）。
//!
//! - [`webmerc`]：経緯度 ⇔ タイル座標（Web メルカトル）
//! - [`dem`]：標高 PNG のデコード（無効値 `(128,0,0)` は `None`）
//! - [`gsi`]：国土地理院の標高タイル（DEM5A → DEM5B → DEM10B の優先合成、双一次補間）
//! - [`source`]：タイルの取得元（本番は [`rail_net::NetClient`]、テストは偽物）
//!
//! 地図タイルはディスクに保存しない（OI-02）。計算中に同じタイルを何度も取りに行かないよう、
//! デコード済みの標高タイルだけを**メモリ上に**一時的に持つ（上限つき、アプリ終了で消える）。
//!
//! trace: T-101

pub mod dem;
pub mod gsi;
pub mod source;
pub mod webmerc;

use rail_core::geo::LonLat;
use serde::Serialize;

pub use gsi::GsiTerrain;
pub use source::{NetTileSource, TileSource};

/// 地図の表示用レイヤ（03章 §1.1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub enum LayerId {
    /// 標準地図
    Std,
    /// 淡色地図（既定）
    Pale,
    /// 写真
    Photo,
    /// 陰影起伏図
    Hillshade,
}

impl LayerId {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "std" => Some(Self::Std),
            "pale" => Some(Self::Pale),
            "photo" => Some(Self::Photo),
            "hillshade" => Some(Self::Hillshade),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Std => "std",
            Self::Pale => "pale",
            Self::Photo => "photo",
            Self::Hillshade => "hillshade",
        }
    }
    /// 地理院タイルのパス名と拡張子
    pub fn gsi_path(self) -> (&'static str, &'static str) {
        match self {
            Self::Std => ("std", "png"),
            Self::Pale => ("pale", "png"),
            Self::Photo => ("seamlessphoto", "jpg"),
            Self::Hillshade => ("hillshademap", "png"),
        }
    }
    pub fn zoom_range(self) -> (u8, u8) {
        match self {
            Self::Std | Self::Pale => (5, 18),
            Self::Photo => (2, 18),
            Self::Hillshade => (2, 16),
        }
    }
}

/// 出典（常時表示する文言とリンク、MAP-003）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Attribution {
    pub text: &'static str,
    pub url: &'static str,
    /// 「出典・ライセンス」画面に書く加工の旨
    pub processed_note: &'static str,
}

/// 対応範囲。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Coverage {
    pub min: LonLat,
    pub max: LonLat,
}

impl Coverage {
    pub fn contains(&self, p: LonLat) -> bool {
        p.is_valid()
            && (self.min.lon..=self.max.lon).contains(&p.lon)
            && (self.min.lat..=self.max.lat).contains(&p.lat)
    }
}

/// 縦断の標本点。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct ElevSample {
    /// 線の始点からの距離 [m]
    pub dist_m: f64,
    pub at: LonLat,
    /// 標高 [m]（None＝海・欠測）
    pub elev_m: Option<f64>,
}

/// 表示用タイル。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TileBytes {
    Image {
        bytes: Vec<u8>,
        content_type: &'static str,
    },
    /// その位置にタイルがない（範囲外・海など）
    Missing,
}

#[derive(Debug, thiserror::Error)]
pub enum TerrainError {
    #[error("対応範囲外です")]
    OutOfCoverage,
    #[error("ズームが範囲外です（{0}）")]
    BadZoom(u8),
    #[error("標高タイルを読めません：{0}")]
    Decode(String),
    #[error(transparent)]
    Fetch(#[from] rail_net::FetchError),
}

impl TerrainError {
    pub fn to_domain(&self) -> rail_core::DomainError {
        use rail_core::{DomainError, ErrorCode};
        match self {
            TerrainError::OutOfCoverage => DomainError::new(ErrorCode::new("MAP", 1), "対応範囲外です"),
            TerrainError::BadZoom(_) => {
                DomainError::new(ErrorCode::new("MAP", 2), "地図の拡大率が範囲外です")
            }
            TerrainError::Decode(d) => {
                DomainError::new(ErrorCode::new("MAP", 3), "標高データを読めませんでした")
                    .with_detail(d.clone())
            }
            TerrainError::Fetch(e) => e.to_domain(),
        }
    }
}

/// 地形の提供元（02章 §4.1）。国・地域ごとに実装を足せるようにする（MAP-005）。
pub trait TerrainProvider: Send + Sync {
    /// 例：`"gsi-jp"`（プロジェクトの `terrain_provider` に記録する）
    fn id(&self) -> &'static str;
    fn coverage(&self) -> Coverage;
    fn attribution(&self) -> Attribution;
    /// 任意点の標高。None は海・湖・欠測。
    fn elevation_at(&self, p: LonLat) -> Result<Option<f64>, TerrainError>;
    /// 粗い標高（10m 格子程度。広い範囲を格子で調べる自動ルート探索用、T-113）。既定は [`Self::elevation_at`]。
    fn elevation_coarse_at(&self, p: LonLat) -> Result<Option<f64>, TerrainError> {
        self.elevation_at(p)
    }
    /// 折れ線に沿って `step_m` 間隔で標高を取る（始点・終点を含む）。
    fn elevation_profile(&self, line: &[LonLat], step_m: f64) -> Result<Vec<ElevSample>, TerrainError> {
        let step = step_m.clamp(2.0, 50.0);
        let mut out = Vec::new();
        let Some(&first) = line.first() else {
            return Ok(out);
        };
        out.push(ElevSample {
            dist_m: 0.0,
            at: first,
            elev_m: self.elevation_at(first)?,
        });
        let mut acc = 0.0;
        let mut next = step;
        for w in line.windows(2) {
            let (a, b) = (w[0], w[1]);
            let len = a.haversine(&b).0;
            if len <= 0.0 {
                continue;
            }
            while next < acc + len - 1e-9 {
                let t = (next - acc) / len;
                let p = LonLat::new(a.lon + (b.lon - a.lon) * t, a.lat + (b.lat - a.lat) * t);
                out.push(ElevSample {
                    dist_m: next,
                    at: p,
                    elev_m: self.elevation_at(p)?,
                });
                next += step;
            }
            acc += len;
        }
        if let Some(&last) = line.last() {
            if line.len() > 1 && acc > 0.0 {
                out.push(ElevSample {
                    dist_m: acc,
                    at: last,
                    elev_m: self.elevation_at(last)?,
                });
            }
        }
        Ok(out)
    }
    /// 表示用の地図タイル。
    fn raster_tile(&self, layer: LayerId, z: u8, x: u32, y: u32) -> Result<TileBytes, TerrainError>;
}
