//! # rail-geo
//!
//! 線形の幾何（03章 §3.2、T-105）。
//!
//! - [`enu`]：経緯度 ⇔ 局所接平面（東・北、ENU）。WGS84 の厳密な変換
//! - [`horizontal`]：平面線形。IP（交点）から「直線＋緩和曲線（クロソイド）＋円曲線＋緩和曲線＋直線」を作る
//! - [`cant`]：カント・カント不足量・緩和曲線長（規格プリセットの係数で計算）
//! - [`vertical`]：縦断線形。地表の標高と計画高（VIP）を別々に持ち、勾配・縦曲線を計算する（T-106）
//! - [`constraints`]：線形制約（最小半径・最大勾配・縦曲線半径・反向曲線間の直線）の検査（T-107）
//! - [`structure`]：構造物（トンネル・橋梁・盛土・切土・高架・取付け）の自動判定と手動指定（T-108）
//! - [`crossing`]：立体交差の判定（交点・必要離隔・修正案、T-109）
//! - [`cost`]：建設費（評価指標、架空の単価、T-114）
//! - [`offset`]：並行線（線数・線間距離、T-111）
//! - [`route_search`]：自動ルート候補の探索（コストグリッド上の A*、T-113）
//! - [`speed`]：制限速度（曲線・分岐器・下り勾配・手動）の自動計算（T-110）
//!
//! 角度はラジアン、長さはメートル。向きは ENU の数学的な角度（東から反時計回り）。
//!
//! trace: T-105, T-106, T-107, T-108, T-109, T-110, T-111, T-113, T-114

pub mod cant;
pub mod constraints;
pub mod cost;
pub mod crossing;
pub mod enu;
pub mod horizontal;
pub mod offset;
pub mod route_search;
pub mod speed;
pub mod structure;
pub mod vertical;

pub use cant::CantSpec;
pub use enu::Enu;
pub use horizontal::{
    AlignError, AlignIssue, AlignSpec, Element, ElementKind, HorizontalAlignment, IntersectionPoint,
    RadiusMode, Solved, Transition,
};
