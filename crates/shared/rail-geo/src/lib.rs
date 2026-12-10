//! # rail-geo
//!
//! 線形の幾何（03章 §3.2、T-105）。
//!
//! - [`enu`]：経緯度 ⇔ 局所接平面（東・北、ENU）。WGS84 の厳密な変換
//! - [`horizontal`]：平面線形。IP（交点）から「直線＋緩和曲線（クロソイド）＋円曲線＋緩和曲線＋直線」を作る
//! - [`cant`]：カント・カント不足量・緩和曲線長（規格プリセットの係数で計算）
//!
//! 角度はラジアン、長さはメートル。向きは ENU の数学的な角度（東から反時計回り）。
//!
//! trace: T-105

pub mod cant;
pub mod enu;
pub mod horizontal;

pub use cant::CantSpec;
pub use enu::Enu;
pub use horizontal::{
    AlignError, AlignIssue, AlignSpec, Element, ElementKind, HorizontalAlignment, IntersectionPoint,
    RadiusMode, Solved, Transition,
};
