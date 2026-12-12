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
use rail_geo::offset::{parallel_ips, track_offsets, TRACK_SPACING_M};
use rail_geo::{IntersectionPoint, RadiusMode, Transition};
use rail_store::edit::{row, RowChange, RowEdit};
use rail_track::{
    format_km, AcHz, DeadSection, Dir, Electrification, GaugeSet, KmBreak, Node, NodeKind, Route, Segment,
    SegmentId, SwitchLegs, TrackAttrs, TrackClass, TrackGraph, Travel,
};
use rusqlite::{Connection, OptionalExtension};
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
}

fn db(e: rusqlite::Error) -> ApiError {
    ApiError::new(ErrorCode::new("DB", 21), "線路網を読み込めません").with_detail(e.to_string())
}

fn bad(msg: impl Into<String>) -> ApiError {
    ApiError::new(ErrorCode::new("DB", 22), "線路網のデータが壊れています").with_detail(msg.into())
}

// ---- 属性の文字列表現（10章 §4.2） ----

fn gauges_to_str(g: GaugeSet) -> String {
    g.iter().map(|x| x.mm().to_string()).collect::<Vec<_>>().join(",")
}

fn gauges_from_str(s: &str) -> ApiResult<GaugeSet> {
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

fn elec_to_str(e: Electrification) -> String {
    match e {
        Electrification::None => "none".into(),
        Electrification::Dc { volt } => format!("dc{volt}"),
        Electrification::Ac { volt, hz } => format!("ac{volt}_{}", if hz == AcHz::Hz50 { 50 } else { 60 }),
    }
}

fn elec_from_str(s: &str) -> ApiResult<Electrification> {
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

fn class_to_str(c: TrackClass) -> &'static str {
    match c {
        TrackClass::Main => "main",
        TrackClass::SubMain => "submain",
        TrackClass::Siding => "siding",
        TrackClass::Depot => "depot",
    }
}

fn class_from_str(s: &str) -> ApiResult<TrackClass> {
    Ok(match s {
        "main" => TrackClass::Main,
        "submain" => TrackClass::SubMain,
        "siding" => TrackClass::Siding,
        "depot" => TrackClass::Depot,
        x => return Err(bad(format!("線種：{x}"))),
    })
}

fn dead_to_str(d: Option<DeadSection>) -> Option<&'static str> {
    d.map(|d| match d {
        DeadSection::DcAc => "dc_ac",
        DeadSection::AcFrequency => "ac_frequency",
        DeadSection::AcPhase => "ac_phase",
    })
}

fn dead_from_str(s: Option<String>) -> ApiResult<Option<DeadSection>> {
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
                 parent_segment, offset_m FROM segment ORDER BY id",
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
                ))
            })
            .map_err(db)?;
        for x in rows {
            let (id, a, b, len, class, gauges, elec, vmax, dead, parent, offset) = x.map_err(db)?;
            let attrs = TrackAttrs {
                gauges: gauges_from_str(&gauges)?,
                electrification: elec_from_str(&elec)?,
                track_class: class_from_str(&class)?,
                max_speed_kmh: vmax.and_then(|v| u16::try_from(v).ok()),
                dead_section: dead_from_str(dead)?,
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
    Ok(Network { graph, geom, lines })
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

fn to_input(ips: &[IntersectionPoint]) -> Vec<IpInput> {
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

fn solve_ips(ips: &[IntersectionPoint]) -> ApiResult<rail_geo::Solved> {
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
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct CommitInput {
    pub profile: ProfileInput,
    /// 線数（1・2・4）
    pub track_count: u8,
}

/// 確定の結果。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CommitResult {
    pub label: String,
    pub segments: Vec<i64>,
    pub line_id: i64,
}

fn next_id(conn: &Connection, table: &str) -> ApiResult<i64> {
    let max: Option<i64> = conn
        .query_row(&format!("SELECT max(id) FROM {table}"), [], |r| r.get(0))
        .optional()
        .map_err(db)?
        .flatten();
    Ok(max.unwrap_or(0) + 1)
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
    let p = &input.profile;
    let class = match p.class.as_str() {
        "main" | "submain" | "siding" => p.class.as_str(),
        _ => {
            return Err(ApiError::new(
                ErrorCode::new("TRK", 203),
                "線種が正しくありません",
            ))
        }
    };
    let center = solve(&p.ips)?;
    let center_ips = center_ips(&p.ips);
    let offs = track_offsets(input.track_count, TRACK_SPACING_M);
    let offset_err =
        |e: rail_geo::offset::OffsetError| ApiError::new(ErrorCode::new("TRK", 209), e.to_string());
    // 親（1本目）の IP と、その線形
    let parent_ips = parallel_ips(&center, &center_ips, offs[0]).map_err(offset_err)?;
    let parent = solve_ips(&parent_ips)?;
    let mut n_id = next_id(conn, "node")?;
    let s_first = next_id(conn, "segment")?;
    let line_id = next_id(conn, "line")?;
    let mut changes = Vec::new();
    let mut seg_ids = Vec::new();
    let vips = p.vips.clone().unwrap_or_default();
    for (k, off) in offs.iter().enumerate() {
        let rel = off - offs[0];
        let (ips, len) = if k == 0 {
            (parent_ips.clone(), parent.total_len)
        } else {
            let ips = parallel_ips(&parent, &parent_ips, rel).map_err(offset_err)?;
            let len = solve_ips(&ips)?.total_len;
            (ips, len)
        };
        let (Some(first), Some(last)) = (ips.first(), ips.last()) else {
            return Err(ApiError::new(ErrorCode::new("TRK", 202), "IP が足りません"));
        };
        let (a, b) = (n_id, n_id + 1);
        n_id += 2;
        for (id, pt) in [(a, first.p), (b, last.p)] {
            changes.push(RowChange {
                table: "node",
                key: vec![("id", id)],
                row: Some(row(
                    json!({"id": id, "kind": "buffer", "lon": pt.lon, "lat": pt.lat}),
                )),
            });
        }
        let attrs = TrackAttrs::default();
        let sid = s_first + k as i64;
        changes.push(RowChange {
            table: "segment",
            key: vec![("id", sid)],
            row: Some(row(json!({
                "id": sid, "node_a": a, "node_b": b, "length_m": len, "track_class": class,
                "gauges": gauges_to_str(attrs.gauges), "electrification": elec_to_str(attrs.electrification),
                "max_speed_kmh": attrs.max_speed_kmh, "dead_section": dead_to_str(attrs.dead_section),
                "parent_segment": if k == 0 { None } else { Some(seg_ids[0]) },
                "offset_m": if k == 0 { None } else { Some(rel) },
            }))),
        });
        if k == 0 {
            for (i, ip) in ips.iter().enumerate() {
                changes.push(RowChange {
                    table: "h_ip",
                    key: vec![("segment_id", sid), ("seq", i as i64)],
                    row: Some(row(json!({
                        "segment_id": sid, "seq": i, "lon": ip.p.lon, "lat": ip.p.lat, "radius_m": ip.radius_m,
                        "radius_mode": if ip.mode == RadiusMode::Manual { "manual" } else { "auto" },
                        "transition": if ip.transition == Transition::None { "none" } else { "auto" },
                    }))),
                });
            }
            let scale = if center.total_len > 0.0 {
                parent.total_len / center.total_len
            } else {
                1.0
            };
            for (i, v) in vips.iter().enumerate() {
                let s_m = if (v.s_m - center.total_len).abs() < 1e-6 {
                    parent.total_len
                } else {
                    v.s_m * scale
                };
                changes.push(RowChange {
                    table: "v_ip",
                    key: vec![("segment_id", sid), ("seq", i as i64)],
                    row: Some(row(
                        json!({"segment_id": sid, "seq": i, "s_m": s_m, "z_m": v.z_m, "rv_m": v.rv_m}),
                    )),
                });
            }
        }
        seg_ids.push(sid);
    }
    // 路線（1本目の線路）
    changes.push(RowChange {
        table: "line",
        key: vec![("id", line_id)],
        row: Some(row(
            json!({"id": line_id, "name": format!("路線 {line_id}"), "km_origin_m": 0.0, "km_breaks": "[]"}),
        )),
    });
    changes.push(RowChange {
        table: "line_segment",
        key: vec![("line_id", line_id), ("seq", 0)],
        row: Some(row(
            json!({"line_id": line_id, "seq": 0, "segment_id": seg_ids[0], "dir": "ab"}),
        )),
    });
    let kind = match input.track_count {
        1 => "単線",
        2 => "複線",
        _ => "複々線",
    };
    let label = format!("線路の確定（{kind} {:.2} km）", center.total_len / 1000.0);
    Ok((
        RowEdit::new(label.clone(), changes),
        CommitResult {
            label,
            segments: seg_ids,
            line_id,
        },
    ))
}

/// 下書きの IP をそのまま線路の IP にする（手動の半径・緩和の有無を保つ）。
fn center_ips(ips: &[IpInput]) -> Vec<IntersectionPoint> {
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
    w.call(move |st| {
        let s = st.store.as_mut().ok_or_else(crate::writer::no_project)?;
        let (edit, res) = commit_changes(s.conn(), &prepared)?;
        st.history.execute(s, Box::new(edit))?;
        Ok(res)
    })?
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
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LineView {
    pub id: i64,
    pub name: String,
    pub length_m: f64,
    pub km_from: String,
    pub km_to: String,
    pub segments: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NetView {
    pub segments: Vec<SegView>,
    pub lines: Vec<LineView>,
    /// 線路網の検証の結果（孤立した端など）
    pub issues: Vec<String>,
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
        });
    }
    issues.extend(net.graph.validate().iter().map(|i| i.message_ja().to_string()));
    let lines = net
        .lines
        .iter()
        .map(|(id, r)| {
            let len = r.length(&net.graph);
            LineView {
                id: *id,
                name: r.name.clone(),
                length_m: (len * 100.0).round() / 100.0,
                km_from: format_km(r.km_at_distance(&net.graph, 0.0)),
                km_to: format_km(r.km_at_distance(&net.graph, len)),
                segments: r.steps.len(),
            }
        })
        .collect();
    NetView {
        segments,
        lines,
        issues,
    }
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
            },
            track_count: count,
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
