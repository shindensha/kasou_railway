//! 線路網の保存と読み込み、下書きの確定（T-111・T-112・T-116）。
//!
//! - 読み込み：共通スキーマ v2 の表（node・segment・switch・h_ip・v_ip・line・line_segment）から線路網を作る
//! - 確定：線形の下書き（IP・VIP・線数）を、制約を確かめてから線路網に加える。1回の「元に戻す」で取り消せる
//! - 並行線（複線・複々線）は親の線路の IP を持たず、親からのずれ（`offset_m`）だけを保存する。親を変えると追従する
//! - 確定した線路ごとに路線（line）を1つ作り、キロ程を表示する
//!
//! trace: T-111, T-112, T-116

use crate::align::{solve, IpInput};
use crate::api::{ApiError, ApiResult};
use crate::profile::{self, ProfileInput, VipInput};
use rail_core::geo::LonLat;
use rail_core::ErrorCode;
use rail_geo::offset::parallel_ips;
use rail_geo::{IntersectionPoint, RadiusMode, Transition};
use rail_store::edit::RowEdit;
use rail_track::{
    format_km, AcHz, DeadSection, Dir, Electrification, GaugeSet, KmBreak, Node, NodeKind, Route, Segment,
    SegmentId, SwitchLegs, TrackAttrs, TrackClass, TrackGraph, Travel,
};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;

/// 線路の線形（保存されている形）。
#[derive(Debug, Clone, PartialEq)]
pub struct SegGeom {
    /// 自分の IP（並行線なら空）
    pub ips: Vec<IntersectionPoint>,
    pub vips: Vec<VipInput>,
    pub parent: Option<SegmentId>,
    pub offset_m: f64,
}

/// 読み込んだ線路網。
#[derive(Debug, Clone, Default)]
pub struct Network {
    pub graph: TrackGraph,
    pub geom: BTreeMap<SegmentId, SegGeom>,
    pub lines: BTreeMap<i64, Route>,
    /// 分岐器の番数（T-110 の分岐側の制限速度）
    pub switch_numbers: BTreeMap<rail_track::NodeId, u8>,
    /// 手動で指定した構造物（ID、区間）
    pub structures: BTreeMap<SegmentId, Vec<(i64, rail_geo::structure::StructureSpan)>>,
    /// 手動の速度制限（ID、区間）
    pub speeds: BTreeMap<SegmentId, Vec<(i64, rail_geo::speed::ManualLimit)>>,
    pub line_colors: BTreeMap<i64, Option<String>>,
    /// 分岐側の制限速度の上書き [km/h]（T-203。なければ番数から）
    pub switch_speeds: BTreeMap<rail_track::NodeId, f64>,
    /// 駅（T-201。線路は持たず、エリアの内側の線路が駅の線路）
    pub stations: BTreeMap<i64, rail_station::Station>,
    /// 線路の役割（番線名・用途、T-204・FT-003）
    pub roles: BTreeMap<SegmentId, rail_station::TrackRole>,
    /// ホームの面（T-202）
    pub platforms: BTreeMap<i64, rail_station::PlatformFace>,
    /// 軌道回路の継目（T-207。軌道回路は継目で線路を区切って求める）
    pub joints: BTreeMap<i64, rail_interlock::Joint>,
    /// 信号機（T-208）
    pub signals: BTreeMap<i64, rail_interlock::Signal>,
    /// 駅間区間の閉塞方式（T-211。区間の目印の線路 → 設定。ないものは既定）
    pub block_cfg: BTreeMap<SegmentId, BlockCfg>,
    /// 貨物駅の荷役区間・コンテナホーム（FT-401、貨物の表に保存）
    pub facilities: crate::facility::Facilities,
}

impl Network {
    /// 照査に使う線路網：建築限界の指定がない線路は、トンネルがあれば狭小とみなす（FT-009）。
    /// 経路探索（車両が入れない線路は通らない）と走行計算の照査はこちらを使う。
    pub fn effective_graph(&self) -> TrackGraph {
        let mut g = self.graph.clone();
        for (sid, st) in &self.structures {
            let tunnel = st
                .iter()
                .any(|(_, s)| s.kind == rail_geo::structure::StructureKind::Tunnel);
            if !tunnel {
                continue;
            }
            if let Some(seg) = g.segment(*sid) {
                if seg.attrs.clearance.is_none() {
                    let mut a = seg.attrs.clone();
                    a.clearance = Some(rail_track::Clearance::Reduced);
                    let _ = g.set_attrs(*sid, a);
                }
            }
        }
        g
    }

    /// 線路 `s` の照査に使う属性（[`Self::effective_graph`] と同じ規則）。
    pub fn effective_attrs(&self, s: SegmentId) -> Option<TrackAttrs> {
        let seg = self.graph.segment(s)?;
        let mut a = seg.attrs.clone();
        if a.clearance.is_none()
            && self.structures.get(&s).is_some_and(|st| {
                st.iter()
                    .any(|(_, x)| x.kind == rail_geo::structure::StructureKind::Tunnel)
            })
        {
            a.clearance = Some(rail_track::Clearance::Reduced);
        }
        Some(a)
    }
}

/// 駅間区間の閉塞方式の設定（T-211）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockCfg {
    pub method: rail_interlock::BlockMethod,
    /// 票券閉塞の授受時間 [s]
    pub exchange_s: f64,
}

pub(crate) fn db(e: rusqlite::Error) -> ApiError {
    ApiError::new(ErrorCode::new("DB", 21), "線路網を読み込めません").with_detail(e.to_string())
}

pub(crate) fn bad(msg: impl Into<String>) -> ApiError {
    ApiError::new(ErrorCode::new("DB", 22), "線路網のデータが壊れています").with_detail(msg.into())
}

// ---- 属性の文字列表現（10章 §4.2） ----

pub(crate) fn gauges_to_str(g: GaugeSet) -> String {
    g.iter().map(|x| x.mm().to_string()).collect::<Vec<_>>().join(",")
}

pub(crate) fn gauges_from_str(s: &str) -> ApiResult<GaugeSet> {
    let mut v = Vec::new();
    for p in s.split(',') {
        v.push(match p.trim() {
            "762" => rail_track::Gauge::G762,
            "1067" => rail_track::Gauge::G1067,
            "1435" => rail_track::Gauge::G1435,
            x => return Err(bad(format!("軌間：{x}"))),
        });
    }
    Ok(GaugeSet::of(&v))
}

pub(crate) fn elec_to_str(e: Electrification) -> String {
    match e {
        Electrification::None => "none".into(),
        Electrification::Dc { volt } => format!("dc{volt}"),
        Electrification::Ac { volt, hz } => format!("ac{volt}_{}", if hz == AcHz::Hz50 { 50 } else { 60 }),
    }
}

pub(crate) fn elec_from_str(s: &str) -> ApiResult<Electrification> {
    if s == "none" {
        return Ok(Electrification::None);
    }
    if let Some(v) = s.strip_prefix("dc") {
        return v
            .parse()
            .map(|volt| Electrification::Dc { volt })
            .map_err(|_| bad(format!("電化方式：{s}")));
    }
    if let Some(rest) = s.strip_prefix("ac") {
        let (v, hz) = rest
            .split_once('_')
            .ok_or_else(|| bad(format!("電化方式：{s}")))?;
        let volt = v.parse().map_err(|_| bad(format!("電化方式：{s}")))?;
        let hz = match hz {
            "50" => AcHz::Hz50,
            "60" => AcHz::Hz60,
            _ => return Err(bad(format!("電化方式：{s}"))),
        };
        return Ok(Electrification::Ac { volt, hz });
    }
    Err(bad(format!("電化方式：{s}")))
}

pub(crate) fn class_to_str(c: TrackClass) -> &'static str {
    match c {
        TrackClass::Main => "main",
        TrackClass::SubMain => "submain",
        TrackClass::Siding => "siding",
        TrackClass::Depot => "depot",
    }
}

pub(crate) fn class_from_str(s: &str) -> ApiResult<TrackClass> {
    Ok(match s {
        "main" => TrackClass::Main,
        "submain" => TrackClass::SubMain,
        "siding" => TrackClass::Siding,
        "depot" => TrackClass::Depot,
        x => return Err(bad(format!("線種：{x}"))),
    })
}

pub(crate) fn dead_to_str(d: Option<DeadSection>) -> Option<&'static str> {
    d.map(|d| match d {
        DeadSection::DcAc => "dc_ac",
        DeadSection::AcFrequency => "ac_frequency",
        DeadSection::AcPhase => "ac_phase",
    })
}

pub(crate) fn dead_from_str(s: Option<String>) -> ApiResult<Option<DeadSection>> {
    Ok(match s.as_deref() {
        None => None,
        Some("dc_ac") => Some(DeadSection::DcAc),
        Some("ac_frequency") => Some(DeadSection::AcFrequency),
        Some("ac_phase") => Some(DeadSection::AcPhase),
        Some(x) => return Err(bad(format!("デッドセクション：{x}"))),
    })
}

// ---- 読み込み ----

/// プロジェクトファイルから線路網を読む。
pub fn load(conn: &Connection) -> ApiResult<Network> {
    let mut switches: BTreeMap<i64, SwitchLegs> = BTreeMap::new();
    let mut crossings: BTreeMap<i64, rail_track::CrossingLegs> = BTreeMap::new();
    {
        let mut st = conn
            .prepare("SELECT node_id, pair1_a, pair1_b, pair2_a, pair2_b FROM crossing")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    [
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                    ],
                ))
            })
            .map_err(db)?;
        for x in rows {
            let (n, v) = x.map_err(db)?;
            let s = |i: usize| SegmentId::new(v[i]);
            crossings.insert(
                n,
                rail_track::CrossingLegs {
                    pairs: [(s(0), s(1)), (s(2), s(3))],
                },
            );
        }
    }
    {
        let mut st = conn
            .prepare("SELECT node_id, leg_toe, leg_normal, leg_reverse FROM switch")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                ))
            })
            .map_err(db)?;
        for x in rows {
            let (n, toe, normal, rev) = x.map_err(db)?;
            let mut branches = vec![SegmentId::new(normal)];
            branches.extend(rev.map(SegmentId::new));
            switches.insert(
                n,
                SwitchLegs {
                    toe: SegmentId::new(toe),
                    branches,
                },
            );
        }
    }
    let mut nodes = Vec::new();
    {
        let mut st = conn
            .prepare("SELECT id, kind, lon, lat FROM node ORDER BY id")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, f64>(2)?,
                    r.get::<_, f64>(3)?,
                ))
            })
            .map_err(db)?;
        for x in rows {
            let (id, kind, lon, lat) = x.map_err(db)?;
            let kind = match kind.as_str() {
                "buffer" => NodeKind::BufferStop,
                "crossing" => NodeKind::Crossing(
                    crossings
                        .remove(&id)
                        .ok_or_else(|| bad(format!("平面交差 {id} の脚がありません")))?,
                ),
                "switch" => NodeKind::Switch(
                    switches
                        .remove(&id)
                        .ok_or_else(|| bad(format!("分岐器 {id} の脚がありません")))?,
                ),
                _ => NodeKind::Plain,
            };
            nodes.push(Node {
                id: rail_track::NodeId::new(id),
                pos: LonLat::new(lon, lat),
                kind,
            });
        }
    }
    let mut segments = Vec::new();
    let mut geom = BTreeMap::new();
    {
        let mut st = conn
            .prepare(
                "SELECT id, node_a, node_b, length_m, track_class, gauges, electrification, max_speed_kmh, dead_section, \
                 parent_segment, offset_m, clearance, max_axle_load_t FROM segment ORDER BY id",
            )
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, f64>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, Option<i64>>(7)?,
                    r.get::<_, Option<String>>(8)?,
                    r.get::<_, Option<i64>>(9)?,
                    r.get::<_, Option<f64>>(10)?,
                    r.get::<_, Option<String>>(11)?,
                    r.get::<_, Option<f64>>(12)?,
                ))
            })
            .map_err(db)?;
        for x in rows {
            let (id, a, b, len, class, gauges, elec, vmax, dead, parent, offset, clearance, axle) =
                x.map_err(db)?;
            let attrs = TrackAttrs {
                gauges: gauges_from_str(&gauges)?,
                electrification: elec_from_str(&elec)?,
                track_class: class_from_str(&class)?,
                max_speed_kmh: vmax.and_then(|v| u16::try_from(v).ok()),
                dead_section: dead_from_str(dead)?,
                clearance: match clearance.as_deref() {
                    None => None,
                    Some(c) => Some(
                        rail_track::Clearance::from_code(c).ok_or_else(|| bad(format!("建築限界：{c}")))?,
                    ),
                },
                max_axle_load_t: axle,
            };
            let sid = SegmentId::new(id);
            segments.push(Segment {
                id: sid,
                a: rail_track::NodeId::new(a),
                b: rail_track::NodeId::new(b),
                length_m: len,
                attrs,
            });
            geom.insert(
                sid,
                SegGeom {
                    ips: vec![],
                    vips: vec![],
                    parent: parent.map(SegmentId::new),
                    offset_m: offset.unwrap_or(0.0),
                },
            );
        }
    }
    {
        let mut st = conn
            .prepare("SELECT segment_id, lon, lat, radius_m, radius_mode, transition FROM h_ip ORDER BY segment_id, seq")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, f64>(1)?,
                    r.get::<_, f64>(2)?,
                    r.get::<_, Option<f64>>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })
            .map_err(db)?;
        for x in rows {
            let (sid, lon, lat, r, mode, tr) = x.map_err(db)?;
            let ip = IntersectionPoint {
                p: LonLat::new(lon, lat),
                radius_m: r,
                mode: if mode == "manual" {
                    RadiusMode::Manual
                } else {
                    RadiusMode::Auto
                },
                transition: if tr == "none" {
                    Transition::None
                } else {
                    Transition::Auto
                },
            };
            geom.get_mut(&SegmentId::new(sid))
                .ok_or_else(|| bad(format!("h_ip の線路 {sid}")))?
                .ips
                .push(ip);
        }
    }
    {
        let mut st = conn
            .prepare("SELECT segment_id, s_m, z_m, rv_m FROM v_ip ORDER BY segment_id, seq")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, f64>(1)?,
                    r.get::<_, f64>(2)?,
                    r.get::<_, Option<f64>>(3)?,
                ))
            })
            .map_err(db)?;
        for x in rows {
            let (sid, s, z, rv) = x.map_err(db)?;
            geom.get_mut(&SegmentId::new(sid))
                .ok_or_else(|| bad(format!("v_ip の線路 {sid}")))?
                .vips
                .push(VipInput {
                    s_m: s,
                    z_m: z,
                    rv_m: rv,
                });
        }
    }
    let graph = TrackGraph::from_parts(nodes, segments).map_err(|e| bad(e.to_string()))?;
    let mut lines = BTreeMap::new();
    {
        let mut st = conn
            .prepare("SELECT id, name, km_origin_m, km_breaks FROM line ORDER BY id")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, f64>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .map_err(db)?;
        for x in rows {
            let (id, name, km0, breaks) = x.map_err(db)?;
            let breaks: Vec<KmBreak> = serde_json::from_str(&breaks).map_err(|e| bad(e.to_string()))?;
            let mut route = Route::new(name, vec![]);
            route.start_km_m = km0;
            route.breaks = breaks;
            lines.insert(id, route);
        }
        let mut st = conn
            .prepare("SELECT line_id, segment_id, dir FROM line_segment ORDER BY line_id, seq")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))
            })
            .map_err(db)?;
        for x in rows {
            let (lid, sid, dir) = x.map_err(db)?;
            let dir = if dir == "ba" { Dir::BtoA } else { Dir::AtoB };
            lines
                .get_mut(&lid)
                .ok_or_else(|| bad(format!("line_segment の路線 {lid}")))?
                .steps
                .push(Travel {
                    seg: SegmentId::new(sid),
                    dir,
                });
        }
    }
    let mut net = Network {
        graph,
        geom,
        lines,
        ..Network::default()
    };
    crate::netmodel::load_extras(conn, &mut net)?;
    Ok(net)
}

impl Network {
    /// 線路の IP（並行線は親から作り直す）。
    pub fn ips_of(&self, s: SegmentId) -> ApiResult<Vec<IntersectionPoint>> {
        let g = self
            .geom
            .get(&s)
            .ok_or_else(|| bad(format!("線路 {s} の線形がありません")))?;
        match g.parent {
            None => Ok(g.ips.clone()),
            Some(p) => {
                let pg = self
                    .geom
                    .get(&p)
                    .ok_or_else(|| bad(format!("並行線 {s} の親 {p} がありません")))?;
                if pg.parent.is_some() {
                    return Err(bad(format!("並行線 {s} の親 {p} も並行線です")));
                }
                let solved = solve_ips(&pg.ips)?;
                parallel_ips(&solved, &pg.ips, g.offset_m).map_err(|e| bad(e.to_string()))
            }
        }
    }
}

pub(crate) fn to_input(ips: &[IntersectionPoint]) -> Vec<IpInput> {
    ips.iter()
        .map(|ip| IpInput {
            lon: ip.p.lon,
            lat: ip.p.lat,
            radius_m: if ip.mode == RadiusMode::Manual {
                ip.radius_m
            } else {
                None
            },
            transition: ip.transition != Transition::None,
        })
        .collect()
}

pub(crate) fn solve_ips(ips: &[IntersectionPoint]) -> ApiResult<rail_geo::Solved> {
    solve(&to_input(ips))
}

/// 平面線形を、局所平面の折れ線（交差判定用）にする。
pub fn trace_of(h: &rail_geo::Solved) -> rail_geo::crossing::Trace {
    rail_geo::crossing::Trace::from_points(h.polyline(5.0).into_iter().map(|p| h.enu.to_local(p)).collect())
}

/// 確定した線路の、交差判定用の形（下書きの局所平面 `enu` に置き直す）。
pub struct CommittedTrace {
    pub id: SegmentId,
    pub trace: rail_geo::crossing::Trace,
    pub profile: rail_geo::vertical::VerticalProfile,
    pub electrified: bool,
}

/// 確定した線路それぞれの形と縦断。線形を作れない線路は飛ばす。並行線の縦断は親と共有する。
pub fn committed_traces(net: &Network, enu: &rail_geo::Enu) -> Vec<CommittedTrace> {
    let mut out = Vec::new();
    for s in net.graph.segments() {
        let Ok(h) = net.ips_of(s.id).and_then(|ips| solve_ips(&ips)) else {
            continue;
        };
        let Some(g) = net.geom.get(&s.id) else { continue };
        let vips = match g.parent {
            Some(p) => net.geom.get(&p).map(|x| x.vips.clone()).unwrap_or_default(),
            None => g.vips.clone(),
        };
        if vips.len() < 2 {
            continue;
        }
        // 縦断の距離は親の長さで保存されているので、自分の長さに合わせて伸び縮みさせる
        let base = vips.last().map(|v| v.s_m).unwrap_or(h.total_len).max(1e-9);
        let k = h.total_len / base;
        let profile = rail_geo::vertical::VerticalProfile {
            ground: vec![],
            vips: vips
                .iter()
                .map(|v| rail_geo::vertical::VerticalIp {
                    s_m: v.s_m * k,
                    z_m: v.z_m,
                    rv_m: v.rv_m,
                    locked: true,
                })
                .collect(),
        };
        let pts = h.polyline(5.0).into_iter().map(|p| enu.to_local(p)).collect();
        out.push(CommittedTrace {
            id: s.id,
            trace: rail_geo::crossing::Trace::from_points(pts),
            profile,
            electrified: s.attrs.electrification.is_electrified(),
        });
    }
    out
}

/// 開いているプロジェクトの線路網（プロジェクトがなければ空）。
pub fn current(w: &crate::Writer) -> ApiResult<Network> {
    w.call(|st| match st.store.as_ref() {
        Some(s) => load(s.conn()),
        None => Ok(Network::default()),
    })?
}

/// 建設費モード（プロジェクト設定 `cost_mode`）。プロジェクトがなければ false。
pub fn cost_mode(w: &crate::Writer) -> ApiResult<bool> {
    w.call(|st| match st.store.as_ref() {
        Some(s) => Ok(rail_store::edit::get_setting(s, "cost_mode")?
            .and_then(|v| v.as_bool())
            .unwrap_or(false)),
        None => Ok(false),
    })?
}

/// 建設費モードを変える（元に戻せる）。
pub fn set_cost_mode(w: &crate::Writer, on: bool) -> ApiResult<()> {
    w.call(move |st| {
        let s = st.store.as_mut().ok_or_else(crate::writer::no_project)?;
        let cmd = rail_store::edit::SetSetting {
            key: "cost_mode".into(),
            value: Some(json!(on)),
            label: if on {
                "建設費モードをオン".into()
            } else {
                "建設費モードをオフ".into()
            },
        };
        st.history.execute(s, Box::new(cmd))?;
        Ok(())
    })?
}

// ---- 確定 ----

/// 下書きの確定の入力。
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct CommitInput {
    pub profile: ProfileInput,
    /// 線数（1・2・4）
    pub track_count: u8,
    /// 始点・終点を既存の線路に分岐でつなぐ（T-112）
    #[serde(default)]
    pub connect_start: Option<crate::netedit::Connect>,
    #[serde(default)]
    pub connect_end: Option<crate::netedit::Connect>,
    /// 線路の属性（T-115）
    #[serde(default)]
    pub attrs: crate::netedit::AttrsInput,
}

/// 確定の結果。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CommitResult {
    pub label: String,
    pub segments: Vec<i64>,
    pub line_id: i64,
}

/// 確定の前の計算（標高の取得を含むので、書き込みスレッドの外で行う）：制約を確かめ、VIP を決める。
pub fn prepare_commit(
    input: &CommitInput,
    terrain: &dyn rail_terrain::TerrainProvider,
    net: &Network,
) -> ApiResult<CommitInput> {
    if !matches!(input.track_count, 1 | 2 | 4) {
        return Err(ApiError::new(
            ErrorCode::new("TRK", 207),
            "線数は 1・2・4 から選んでください",
        ));
    }
    let view = profile::compute_with(&input.profile, terrain, net)?;
    if !view.can_commit {
        let n = view.violations.iter().filter(|v| v.error).count();
        return Err(ApiError::new(
            ErrorCode::new("TRK", 208),
            format!(
                "制約違反（エラー {n} 件）があるため確定できません。直すか、制約無視モードにしてください"
            ),
        ));
    }
    let mut out = input.clone();
    out.profile.vips = Some(view.vips);
    Ok(out)
}

/// 確定する行の変更を作る（書き込みスレッドで呼ぶ）。`input.profile.vips` は [`prepare_commit`] で決めたもの。
pub fn commit_changes(conn: &Connection, input: &CommitInput) -> ApiResult<(RowEdit, CommitResult)> {
    let old = load(conn)?;
    let mut new = old.clone();
    let r = crate::netedit::commit_into(&mut new, input)?;
    let changes = crate::netmodel::diff(&crate::netmodel::to_rows(&old), &crate::netmodel::to_rows(&new));
    Ok((RowEdit::new(r.label.clone(), changes), r))
}

/// 下書きの IP をそのまま線路の IP にする（手動の半径・緩和の有無を保つ）。
pub(crate) fn center_ips(ips: &[IpInput]) -> Vec<IntersectionPoint> {
    ips.iter()
        .map(|p| IntersectionPoint {
            p: LonLat::new(p.lon, p.lat),
            radius_m: p.radius_m,
            mode: if p.radius_m.is_some() {
                RadiusMode::Manual
            } else {
                RadiusMode::Auto
            },
            transition: if p.transition {
                Transition::Auto
            } else {
                Transition::None
            },
        })
        .collect()
}

/// 確定を書き込みスレッドで行い、元に戻せる操作として記録する。
pub fn commit(w: &crate::Writer, prepared: CommitInput) -> ApiResult<CommitResult> {
    crate::netmodel::edit(w, move |n| {
        let r = crate::netedit::commit_into(n, &prepared)?;
        Ok((r.label.clone(), r))
    })
}

/// 開いているプロジェクトの線路網（プロジェクトがなければ空）。
pub fn current_view(w: &crate::Writer) -> ApiResult<NetView> {
    w.call(|st| match st.store.as_ref() {
        Some(s) => load(s.conn()).map(|n| view(&n)),
        None => Ok(view(&Network::default())),
    })?
}

// ---- 表示 ----

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SegView {
    pub id: i64,
    pub track_class: &'static str,
    pub parallel: bool,
    pub length_m: f64,
    pub line: Vec<[f64; 2]>,
    /// この線路を通る路線
    pub lines: Vec<i64>,
    /// 最初の路線の色
    pub color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LineView {
    pub id: i64,
    pub name: String,
    pub color: Option<String>,
    pub length_m: f64,
    pub start_km_m: f64,
    pub km_from: String,
    pub km_to: String,
    pub segments: usize,
    /// キロ程の飛び（路線の起点からの距離、そこからのキロ程）
    pub breaks: Vec<crate::netedit::BreakInput>,
}

/// 分岐器・平面交差の印（地図用）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NodeView {
    pub id: i64,
    /// "switch" | "crossing"
    pub kind: &'static str,
    pub lon: f64,
    pub lat: f64,
    pub number: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NetView {
    pub segments: Vec<SegView>,
    pub lines: Vec<LineView>,
    pub nodes: Vec<NodeView>,
    /// 線路網の検証の結果（孤立した端など）
    pub issues: Vec<String>,
}

/// 同じ2点を結ぶ2本の線路が同じ形か（1m 間隔で調べて、離れが 1m 未満）。T-104 の重複の判定を形で行う。
fn same_shape(net: &Network, a: SegmentId, b: SegmentId) -> bool {
    let (Ok(ha), Ok(hb)) = (
        net.ips_of(a).and_then(|i| solve_ips(&i)),
        net.ips_of(b).and_then(|i| solve_ips(&i)),
    ) else {
        return false;
    };
    let pts = |h: &rail_geo::Solved| -> Vec<(f64, f64)> {
        let n = (h.total_len / 5.0).ceil().max(1.0) as usize;
        (0..=n)
            .map(|i| {
                let (x, y, _) = h.pose_at((i as f64 * 5.0).min(h.total_len));
                ha.enu.to_local(h.enu.to_lonlat(x, y))
            })
            .collect()
    };
    let (pa, pb) = (pts(&ha), pts(&hb));
    let near = |p: &(f64, f64), q: &[(f64, f64)]| {
        q.iter()
            .map(|r| (r.0 - p.0).hypot(r.1 - p.1))
            .fold(f64::INFINITY, f64::min)
    };
    pa.iter().all(|p| near(p, &pb) < 3.0) && pb.iter().all(|p| near(p, &pa) < 3.0)
}

/// 地図と一覧に出す線路網。
pub fn view(net: &Network) -> NetView {
    let mut segments = Vec::new();
    let mut issues = Vec::new();
    for s in net.graph.segments() {
        let line = match net.ips_of(s.id).and_then(|ips| solve_ips(&ips)) {
            Ok(h) => h.polyline(10.0).into_iter().map(|p| [p.lon, p.lat]).collect(),
            Err(e) => {
                issues.push(format!("線路 {}：{}", s.id.raw(), e.message_ja));
                // 線形が作れなければ両端を直線で結ぶ
                [s.a, s.b]
                    .iter()
                    .filter_map(|n| net.graph.node(*n))
                    .map(|n| [n.pos.lon, n.pos.lat])
                    .collect()
            }
        };
        segments.push(SegView {
            id: s.id.raw(),
            track_class: class_to_str(s.attrs.track_class),
            parallel: net.geom.get(&s.id).is_some_and(|g| g.parent.is_some()),
            length_m: (s.length_m * 100.0).round() / 100.0,
            line,
            lines: net
                .lines
                .iter()
                .filter(|(_, r)| r.steps.iter().any(|t| t.seg == s.id))
                .map(|(k, _)| *k)
                .collect(),
            color: net
                .lines
                .iter()
                .find(|(_, r)| r.steps.iter().any(|t| t.seg == s.id))
                .and_then(|(k, _)| net.line_colors.get(k).cloned().flatten()),
        });
    }
    for i in net.graph.validate() {
        // 重複は、形が違えば（輪になった線路など）問題にしない
        if i.kind == rail_track::IssueKind::DuplicateSegment
            && !(i.segments.len() == 2 && same_shape(net, i.segments[0], i.segments[1]))
        {
            continue;
        }
        let ids: Vec<String> = i.segments.iter().map(|s| s.raw().to_string()).collect();
        issues.push(if ids.is_empty() {
            i.message_ja().to_string()
        } else {
            format!("{}（線路 {}）", i.message_ja(), ids.join("・"))
        });
    }
    let nodes = net
        .graph
        .nodes()
        .filter_map(|n| {
            let kind = match n.kind {
                NodeKind::Switch(_) => "switch",
                NodeKind::Crossing(_) => "crossing",
                _ => return None,
            };
            Some(NodeView {
                id: n.id.raw(),
                kind,
                lon: n.pos.lon,
                lat: n.pos.lat,
                number: net.switch_numbers.get(&n.id).copied(),
            })
        })
        .collect();
    let lines = net
        .lines
        .iter()
        .map(|(id, r)| {
            let len = r.length(&net.graph);
            LineView {
                id: *id,
                name: r.name.clone(),
                color: net.line_colors.get(id).cloned().flatten(),
                length_m: (len * 100.0).round() / 100.0,
                start_km_m: r.start_km_m,
                km_from: format_km(r.km_at_distance(&net.graph, 0.0)),
                km_to: format_km(r.km_at_distance(&net.graph, len)),
                segments: r.steps.len(),
                breaks: r
                    .breaks
                    .iter()
                    .filter_map(|b| {
                        r.distance_of(&net.graph, b.seg, b.offset_m)
                            .map(|d| crate::netedit::BreakInput {
                                distance_m: (d * 100.0).round() / 100.0,
                                km_m: b.km_m,
                            })
                    })
                    .collect(),
            }
        })
        .collect();
    NetView {
        segments,
        lines,
        nodes,
        issues,
    }
}

// ---- 線路の設定（プロジェクト設定、元に戻せる） ----

/// 線路まわりのプロジェクト設定：立体交差の必要離隔（T-109）と建設費の単価（T-114）。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TrackSettings {
    pub clearance: rail_geo::crossing::ClearanceSpec,
    pub unit_costs: rail_geo::cost::UnitCosts,
}

/// 設定を読む（なければ既定。プロジェクトがなくても既定）。
pub fn settings(w: &crate::Writer) -> ApiResult<TrackSettings> {
    w.call(|st| {
        let Some(s) = st.store.as_ref() else {
            return Ok(TrackSettings::default());
        };
        let get = |k: &str| rail_store::edit::get_setting(s, k);
        Ok(TrackSettings {
            clearance: get("track_clearance")?
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default(),
            unit_costs: get("track_unit_costs")?
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default(),
        })
    })?
}

/// 設定を変える（元に戻せる）。値の範囲を確かめる。
pub fn set_settings(w: &crate::Writer, t: TrackSettings) -> ApiResult<()> {
    let c = &t.clearance;
    let ok_c = [c.structure_m, c.gauge_electrified_m, c.gauge_non_electrified_m]
        .iter()
        .all(|v| v.is_finite() && (0.0..=20.0).contains(v));
    let u = serde_json::to_value(&t.unit_costs).map_err(|e| ApiError::internal(e.to_string()))?;
    let ok_u = u.as_object().is_some_and(|m| {
        m.values().all(|v| {
            v.as_f64()
                .is_some_and(|x| x.is_finite() && (0.0..=1.0e6).contains(&x))
        })
    });
    if !(ok_c && ok_u) {
        return Err(ApiError::new(
            ErrorCode::new("TRK", 226),
            "設定の値が範囲外です（0 以上の数）",
        ));
    }
    let cv = serde_json::to_value(&t.clearance).map_err(|e| ApiError::internal(e.to_string()))?;
    w.call(move |st| {
        let s = st.store.as_mut().ok_or_else(crate::writer::no_project)?;
        let old_c = rail_store::edit::get_setting(s, "track_clearance")?;
        let old_u = rail_store::edit::get_setting(s, "track_unit_costs")?;
        if old_c.as_ref() != Some(&cv) {
            st.history.execute(
                s,
                Box::new(rail_store::edit::SetSetting {
                    key: "track_clearance".into(),
                    value: Some(cv),
                    label: "立体交差の離隔の設定".into(),
                }),
            )?;
        }
        if old_u.as_ref() != Some(&u) {
            st.history.execute(
                s,
                Box::new(rail_store::edit::SetSetting {
                    key: "track_unit_costs".into(),
                    value: Some(u),
                    label: "建設費の単価の設定".into(),
                }),
            )?;
        }
        Ok(())
    })?
}

/// 線路網全体の建設費（T-114）：線路ごとに地表を測って構造物を判定し、費用を合計する。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NetCost {
    pub total: f64,
    pub segments: Vec<(i64, f64)>,
    pub switches: usize,
    pub switch_cost: f64,
    pub notes: Vec<String>,
}

pub fn network_cost(
    net: &Network,
    terrain: &dyn rail_terrain::TerrainProvider,
    set: &TrackSettings,
) -> ApiResult<NetCost> {
    let mut out = NetCost {
        total: 0.0,
        segments: vec![],
        switches: 0,
        switch_cost: 0.0,
        notes: vec![],
    };
    for s in net.graph.segments() {
        let ips = net.ips_of(s.id)?;
        let vips = crate::netedit::seg_vips(net, s.id);
        let input = ProfileInput {
            ips: to_input(&ips),
            vips: (vips.len() >= 2).then_some(vips),
            manual_structures: net
                .structures
                .get(&s.id)
                .into_iter()
                .flatten()
                .map(|(_, x)| profile::ManualStructure {
                    kind: crate::netmodel::structure_id(x.kind).into(),
                    from_m: x.from_m,
                    to_m: x.to_m,
                })
                .collect(),
            class: class_to_str(s.attrs.track_class).into(),
            relaxed: true,
            track_count: 1,
            cost_mode: true,
            unit_costs: Some(set.unit_costs.clone()),
            ..Default::default()
        };
        let v = profile::compute(&input, terrain)?;
        if !v.ground_available && out.notes.is_empty() {
            out.notes
                .push("地表の標高を取得できない線路は、構造物を判定せずに計算しています".into());
        }
        let c = v.cost.map(|c| c.total).unwrap_or(0.0);
        out.segments.push((s.id.raw(), (c * 100.0).round() / 100.0));
        out.total += c;
    }
    out.switches = net
        .graph
        .nodes()
        .filter(|n| matches!(n.kind, NodeKind::Switch(_)))
        .count();
    out.switch_cost = out.switches as f64 * set.unit_costs.switch_each;
    out.total = ((out.total + out.switch_cost) * 100.0).round() / 100.0;
    Ok(out)
}

// ---- 画面からの編集（書き込みスレッドの外で検査してから、元に戻せる操作として記録する） ----

/// 縦断の計算の入力に、プロジェクト設定と編集中の線路の除外を反映した線路網を返す。
pub fn prepare_profile(w: &crate::Writer, input: &mut ProfileInput) -> ApiResult<Network> {
    let set = settings(w)?;
    if input.clearance.is_none() {
        input.clearance = Some(set.clearance);
    }
    if input.unit_costs.is_none() {
        input.unit_costs = Some(set.unit_costs);
    }
    let net = current(w)?;
    Ok(match input.exclude_segment {
        Some(id) => crate::netedit::without_group(&net, SegmentId::new(id)),
        None => net,
    })
}

/// 確定した線路の変更：制約を確かめてから記録する。
pub fn update_checked(
    w: &crate::Writer,
    terrain: &dyn rail_terrain::TerrainProvider,
    u: crate::netedit::UpdateInput,
) -> ApiResult<()> {
    let net0 = current(w)?;
    let d = crate::netedit::detail(&net0, SegmentId::new(u.segment))?;
    let mut input = ProfileInput {
        ips: u.ips.clone(),
        vips: Some(u.vips.clone()),
        manual_structures: u
            .structures
            .iter()
            .map(|r| profile::ManualStructure {
                kind: r.kind.clone().unwrap_or_default(),
                from_m: r.from_m,
                to_m: r.to_m,
            })
            .collect(),
        class: u.class.clone(),
        relaxed: u.relaxed,
        track_count: 1,
        manual_speeds: u.speeds.clone(),
        switch_zones: d.switch_zones.clone(),
        exclude_segment: Some(u.segment),
        ..Default::default()
    };
    let net = prepare_profile(w, &mut input)?;
    let v = profile::compute_with(&input, terrain, &net)?;
    if !v.can_commit {
        let n = v.violations.iter().filter(|x| x.error).count();
        return Err(ApiError::new(
            ErrorCode::new("TRK", 208),
            format!(
                "制約違反（エラー {n} 件）があるため変更できません。直すか、制約無視モードにしてください"
            ),
        ));
    }
    crate::netmodel::edit(w, move |n| Ok((crate::netedit::update(n, &u)?, ())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rail_core::command::History;
    use rail_store::Store;

    fn store(dir: &tempfile::TempDir) -> Store {
        Store::create(
            &dir.path().join("a.krf"),
            freight_world::freight_profile(),
            rail_store::NewProject {
                name: "t".into(),
                seed: 1,
                now_ms: 0,
                uuid: "u".into(),
            },
        )
        .unwrap_or_else(|e| panic!("{e}"))
    }

    fn input(count: u8) -> CommitInput {
        let ip = |lon: f64, lat: f64| IpInput {
            lon,
            lat,
            radius_m: None,
            transition: true,
        };
        CommitInput {
            profile: ProfileInput {
                ips: vec![ip(139.70, 35.60), ip(139.73, 35.60), ip(139.75, 35.62)],
                vips: Some(vec![
                    VipInput {
                        s_m: 0.0,
                        z_m: 10.0,
                        rv_m: None,
                    },
                    VipInput {
                        s_m: 5000.0,
                        z_m: 20.0,
                        rv_m: None,
                    },
                ]),
                manual_structures: vec![],
                class: "main".into(),
                relaxed: false,
                track_count: 1,
                cost_mode: false,
                ..Default::default()
            },
            track_count: count,
            ..Default::default()
        }
    }

    #[test]
    fn commit_double_track_and_undo() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let mut s = store(&dir);
        let mut h: History<Store> = History::default();
        let mut inp = input(2);
        let center = solve(&inp.profile.ips).unwrap_or_else(|e| panic!("{e:?}"));
        if let Some(vips) = inp.profile.vips.as_mut() {
            vips[1].s_m = center.total_len;
        }
        let (edit, res) = commit_changes(s.conn(), &inp).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(res.label.contains("複線"));
        h.execute(&mut s, Box::new(edit))
            .unwrap_or_else(|e| panic!("{e}"));
        let net = load(s.conn()).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(net.graph.segments().count(), 2);
        assert!(net.graph.validate().is_empty(), "{:?}", net.graph.validate());
        // 2本目は親からのずれだけを持ち、線形は親から作り直す
        let child = SegmentId::new(res.segments[1]);
        assert_eq!(net.geom[&child].parent, Some(SegmentId::new(res.segments[0])));
        assert_eq!(net.geom[&child].offset_m, -4.0);
        assert!(net.geom[&child].ips.is_empty());
        let ips = net.ips_of(child).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(ips.len(), 3);
        // 左曲がりなので、左の1本目（内側）が短い
        let len = |id: i64| {
            net.graph
                .segment(SegmentId::new(id))
                .map(|x| x.length_m)
                .unwrap_or(0.0)
        };
        assert!(len(res.segments[0]) < len(res.segments[1]));
        // 親線の v_ip は親線の延長に合わせて保存される
        let parent_vips = &net.geom[&SegmentId::new(res.segments[0])].vips;
        assert_eq!(parent_vips.last().map(|v| v.s_m), Some(len(res.segments[0])));
        // 路線とキロ程
        let v = view(&net);
        assert_eq!(v.lines.len(), 1);
        assert_eq!(v.lines[0].km_from, "0k000");
        assert!(
            v.lines[0].km_to.starts_with('4') || v.lines[0].km_to.starts_with('5'),
            "{:?}",
            v.lines[0]
        );
        assert_eq!(v.segments.len(), 2);
        assert!(v.segments.iter().all(|x| x.line.len() > 10));
        assert!(v.issues.is_empty(), "{:?}", v.issues);
        // 2回目の確定は ID を続きから振る
        let (edit2, res2) = commit_changes(s.conn(), &input(1)).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(res2.segments, vec![res.segments[1] + 1]);
        h.execute(&mut s, Box::new(edit2))
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(load(s.conn()).map(|n| n.graph.segments().count()).unwrap_or(0), 3);
        // 元に戻す
        h.undo(&mut s).unwrap_or_else(|e| panic!("{e}"));
        h.undo(&mut s).unwrap_or_else(|e| panic!("{e}"));
        let net = load(s.conn()).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!((net.graph.segments().count(), net.lines.len()), (0, 0));
    }

    #[test]
    fn quadruple_and_attribute_codecs() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let mut s = store(&dir);
        let (edit, res) = commit_changes(s.conn(), &input(4)).unwrap_or_else(|e| panic!("{e:?}"));
        let mut h: History<Store> = History::default();
        h.execute(&mut s, Box::new(edit))
            .unwrap_or_else(|e| panic!("{e}"));
        let net = load(s.conn()).unwrap_or_else(|e| panic!("{e:?}"));
        let offs: Vec<f64> = res
            .segments
            .iter()
            .map(|id| net.geom[&SegmentId::new(*id)].offset_m)
            .collect();
        assert_eq!(offs, vec![0.0, -4.0, -8.0, -12.0]);
        // 属性の文字列表現は往復する
        for e in [
            Electrification::None,
            Electrification::DC1500,
            Electrification::AC20K_60,
        ] {
            assert_eq!(elec_from_str(&elec_to_str(e)).ok(), Some(e));
        }
        assert_eq!(
            gauges_from_str(&gauges_to_str(GaugeSet::DUAL_1067_1435)).ok(),
            Some(GaugeSet::DUAL_1067_1435)
        );
        assert!(elec_from_str("ac1").is_err() && gauges_from_str("9").is_err());
    }

    /// 平らな地形（標高 0m）
    struct Flat;
    impl rail_terrain::TerrainProvider for Flat {
        fn id(&self) -> &'static str {
            "flat"
        }
        fn coverage(&self) -> rail_terrain::Coverage {
            rail_terrain::Coverage {
                min: LonLat::new(120.0, 20.0),
                max: LonLat::new(150.0, 46.0),
            }
        }
        fn attribution(&self) -> rail_terrain::Attribution {
            rail_terrain::Attribution {
                text: "",
                url: "",
                processed_note: "",
            }
        }
        fn elevation_at(&self, _: LonLat) -> Result<Option<f64>, rail_terrain::TerrainError> {
            Ok(Some(0.0))
        }
        fn raster_tile(
            &self,
            _: rail_terrain::LayerId,
            _: u8,
            _: u32,
            _: u32,
        ) -> Result<rail_terrain::TileBytes, rail_terrain::TerrainError> {
            Ok(rail_terrain::TileBytes::Missing)
        }
    }

    #[test]
    fn crossing_with_committed_line_and_cost() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let mut s = store(&dir);
        let mut h: History<Store> = History::default();
        // 東西の線（高さ 0m）を確定
        let ip = |lon: f64, lat: f64| IpInput {
            lon,
            lat,
            radius_m: None,
            transition: true,
        };
        let mut east = input(1);
        east.profile.ips = vec![ip(139.70, 35.60), ip(139.76, 35.60)];
        east.profile.vips = Some(vec![
            VipInput {
                s_m: 0.0,
                z_m: 0.0,
                rv_m: None,
            },
            VipInput {
                s_m: 5430.0,
                z_m: 0.0,
                rv_m: None,
            },
        ]);
        let (edit, _) = commit_changes(s.conn(), &east).unwrap_or_else(|e| panic!("{e:?}"));
        h.execute(&mut s, Box::new(edit))
            .unwrap_or_else(|e| panic!("{e}"));
        let net = load(s.conn()).unwrap_or_else(|e| panic!("{e:?}"));
        // 南北の下書きを、高さ 5m で交差させる（電化の相手の上を越えるには 7.2m 要る）
        let mut north = east.profile.clone();
        north.ips = vec![ip(139.73, 35.58), ip(139.73, 35.62)];
        north.vips = Some(vec![
            VipInput {
                s_m: 0.0,
                z_m: 5.0,
                rv_m: None,
            },
            VipInput {
                s_m: 4440.0,
                z_m: 5.0,
                rv_m: None,
            },
        ]);
        let v = profile::compute_with(&north, &Flat, &net).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(v.crossings.len(), 1, "{:?}", v.crossings);
        let c = &v.crossings[0];
        assert!(!c.ok && c.above && (c.dz - 5.0).abs() < 1e-6 && (c.required - 7.2).abs() < 1e-9);
        assert!((c.s_m - 2220.0).abs() < 30.0, "{}", c.s_m);
        assert!(!v.can_commit);
        assert!(
            v.violations
                .iter()
                .any(|x| x.error && x.message.contains("7.2m") && x.message.contains("7.2m 以上")),
            "{:?}",
            v.violations
        );
        // 確定の前の検査でも止まる
        let blocked = prepare_commit(
            &CommitInput {
                profile: north.clone(),
                track_count: 1,
                ..Default::default()
            },
            &Flat,
            &net,
        );
        assert_eq!(blocked.err().map(|e| e.code), Some("E-TRK-208".into()));
        // 8m に上げれば交差できる
        north.vips = Some(vec![
            VipInput {
                s_m: 0.0,
                z_m: 8.0,
                rv_m: None,
            },
            VipInput {
                s_m: 4440.0,
                z_m: 8.0,
                rv_m: None,
            },
        ]);
        let v = profile::compute_with(&north, &Flat, &net).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(v.crossings[0].ok && v.can_commit, "{:?}", v.violations);
        assert!(v.cost.is_none(), "建設費モードでなければ出さない");
        // 建設費モード：高さ 8m の線は高架橋（構造物）として費用に入る
        north.cost_mode = true;
        let v = profile::compute_with(&north, &Flat, &net).unwrap_or_else(|e| panic!("{e:?}"));
        let cost = v.cost.unwrap_or_else(|| panic!("建設費がない"));
        assert!(cost.items.iter().any(|i| i.key == "viaduct"), "{:?}", cost.items);
        assert!(cost.total > 0.0);
        let again = profile::compute_with(&north, &Flat, &net)
            .ok()
            .and_then(|v| v.cost);
        assert_eq!(again.map(|c| c.total), Some(cost.total), "再現可能");
    }
}
