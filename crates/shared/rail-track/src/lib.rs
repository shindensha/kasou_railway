//! # rail-track
//!
//! 線路網のトポロジ（03章 §3.1、T-104）。
//!
//! - [`Node`]：端点・接続点・分岐器（[`NodeKind::Switch`]）・車止め（[`NodeKind::BufferStop`]）
//! - [`Segment`]：2つのノードを結ぶ1本の線路（無向。走行の向きは [`Dir`] で表す）
//! - 到達可能性：分岐器は「先端（toe）から入れば定位・反位のどちらへも、定位・反位から入れば先端へ」だけ通れる
//! - グラフ検証：孤立端点・分岐器の脚の欠落・自己ループ・重複セグメントなど
//!
//! - 属性（T-115）：軌間・電化方式・デッドセクション・三線軌条。[`TrackGraph::route_for`] は車両に合わない線路を除外する
//!
//! 平面線形・縦断線形（T-105 以降）はこの上に足す。決定論のため、集合はすべて BTreeMap/BTreeSet。
//!
//! trace: T-104, T-115

mod attrs;
mod graph;
mod validate;

pub use attrs::{
    AcHz, DeadSection, Electrification, Gauge, GaugeSet, Incompat, TrackAttrs, TrackClass, VehicleCompat,
};
pub use graph::{Dir, Node, NodeKind, Segment, SwitchLegs, TrackError, TrackGraph, Travel};
pub use validate::{Issue, IssueKind};

rail_core::define_id!(NodeId, "NOD");
rail_core::define_id!(SegmentId, "SEG");
