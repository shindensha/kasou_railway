//! # rail-runcalc
//!
//! 車両と走行計算（05章、F02 の CR-01・CR-04）。
//!
//! - [`curve`]：性能曲線（速度 → 加速度・減速度・引張力）。区分線形補間と検証（T-302）
//! - [`vehicle`]：車両形式（重量・長さ・両数・走行抵抗・対応電化・対応軌間・積載、T-301）
//! - [`consist`]：車両個体と編成。編成は「車両個体の順序付きリスト」（CR-01、FT-002）で、
//!   連結・解結・向きの反転・並べ替えを行う（T-307）
//! - [`dynamics`]：編成の力学的な合成。引張力は動力車（電車・機関車）の和、質量・走行抵抗・
//!   ブレーキ力は全車の和（機関車牽引、CR-04、FT-005）。牽引定数の照査
//! - [`path`]：走行する経路の縦断・曲線・制限速度・電化の情報
//! - [`run`]：走行計算（制限速度プロファイル・前進／後退積分・停車パターン、T-304）
//!
//! 単位：入出力は km/h・km/h/s・kN・t・m（設計書の単位）。内部は SI（m/s・N・kg）。
//! 決定論：浮動小数の演算は固定順序・固定刻みで、標準の関数だけを使う（05章 §4.5）。
//!
//! trace: T-301, T-302, T-304, T-307, FT-002, FT-005

pub mod consist;
pub mod curve;
pub mod dynamics;
pub mod path;
pub mod run;
pub mod vehicle;

pub use consist::{Consist, ConsistIssue, InstanceId, Slot, Stock, TypeId, UnitInstance};
pub use curve::{CurveError, CurveKind, CurvePoint, PerfCurve};
pub use dynamics::TrainDyn;
pub use path::{PowerSpan, RunPath, SpeedLimit};
pub use run::{
    compute_run, Phase, ProfilePoint, RunError, RunOptions, RunRequest, RunResult, RunWarning, SectionTime,
    StopSpec,
};
pub use vehicle::{Category, Resistance, TonnageRating, Traction, VehicleIssue, VehicleType};

/// 重力加速度 [m/s²]
pub const G: f64 = 9.80665;
/// km/h → m/s
pub const KMH: f64 = 1.0 / 3.6;
