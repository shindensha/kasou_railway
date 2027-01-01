//! # rail-station
//!
//! 駅と配線（04章 §2、CR-02）。駅は独自の線路を持たず、線路網（rail-track）の線路に
//! 役割（番線・用途）・ホームを付けたものとして表す（STN-016：1つの線路グラフ、2つのビュー）。
//!
//! - [`model`]：駅の種別（CR-02 の操車場・引き込み線・コンテナホームを含む）、線路の用途タグ、ホーム
//! - [`platform`]：有効長の既定値と、停車できるかの検査（STN-003、T-202）
//! - [`switch`]：分岐器の属性（番数・開き方向・リード長・制限速度の既定値、T-203）
//! - [`priority`]：線路の種別・用途から進路の既定優先度（T-204）
//! - [`area`]：駅エリア（多角形）と線路の所属
//! - [`schematic`]：地理の線形から配線図（模式図）の座標を作る（T-201）
//! - [`depot`]：車両基地の留置線の収容能力と留置計画の検査（T-213）
//! - [`capability`]：配線能力の自動判定（交換・同時進入・1線スルー・追越し・折返し、T-206）
//!
//! 座標は呼び出し側が局所の平面直角座標（m、東・北）に直して渡す。
//!
//! trace: T-201, T-202, T-203, T-204, FT-003

pub mod area;
pub mod capability;
pub mod depot;
pub mod model;
pub mod platform;
pub mod priority;
pub mod schematic;
pub mod switch;

pub use capability::{CapInput, Capability, CrossCap, End, OvertakeCap};
pub use model::{PlatformFace, Side, Station, StationKind, TrackRole, TrackUse};
pub use platform::{check_stop, default_effective_len, fouling_m, EndKind, StopError, STOP_MARGIN_M};
pub use priority::default_route_priority;
pub use schematic::{layout, SchematicInput, SchematicLayout, SchematicSeg, SchematicSwitch};
pub use switch::{lead_len_m, Hand, SwitchInfo};

/// 局所の平面座標 [m]（東, 北）
pub type Pt = (f64, f64);
