//! 線路網の保存形式（行）との相互変換と差分（M2 の仕上げ：線路の編集の基盤）。
//!
//! 編集は「読み込んだ線路網を複製して変える → 前後を行に直して比べる → 差分を1つの元に戻せる操作にする」で行う。
//! 行の削除は子の表から、追加・変更は親の表から並べる（`ON DELETE CASCADE` で子の行が黙って消え、
//! 元に戻せなくなるのを防ぐ）。外部キーの検査はトランザクションの終わりなので、順序の都合で失敗はしない。
//!
//! trace: T-111, T-112, T-116

use crate::api::{ApiError, ApiResult};
use crate::network::{bad, class_to_str, db, dead_to_str, elec_to_str, gauges_to_str, Network};
use rail_core::ErrorCode;
use rail_geo::speed::ManualLimit;
use rail_geo::structure::{StructureKind, StructureSpan};
use rail_geo::{RadiusMode, Transition};
use rail_store::edit::{RowChange, RowEdit};
use rail_track::{Dir, NodeKind, SegmentId};
use rusqlite::Connection;
use serde_json::{json, Map, Value as Json};
use std::collections::BTreeMap;

/// 表名と主キーの値 → 行
pub type Rows = BTreeMap<(&'static str, Vec<i64>), Map<String, Json>>;

/// 親から子の順の表と、主キーの列
const TABLES: [(&str, &[&str]); 19] = [
    ("node", &["id"]),
    ("segment", &["id"]),
    ("switch", &["node_id"]),
    ("crossing", &["node_id"]),
    ("h_ip", &["segment_id", "seq"]),
    ("v_ip", &["segment_id", "seq"]),
    ("structure_span", &["id"]),
    ("speed_restriction", &["id"]),
    ("line", &["id"]),
    ("line_segment", &["line_id", "seq"]),
    ("station", &["id"]),
    ("track_role", &["segment_id"]),
    ("platform_face", &["id"]),
    ("tvd_joint", &["id"]),
    ("signal", &["id"]),
    ("block_section_cfg", &["segment_id"]),
    // 貨物の拡張スキーマ（FT-401）
    ("f_loading_spot", &["id"]),
    ("f_container_platform", &["id"]),
    ("f_platform_track", &["platform_id", "seq"]),
];

fn obj(v: Json) -> Map<String, Json> {
    match v {
        Json::Object(m) => m,
        _ => Map::new(),
    }
}

pub(crate) fn structure_id(k: StructureKind) -> &'static str {
    match k {
        StructureKind::AtGrade => "at_grade",
        StructureKind::Embankment => "embankment",
        StructureKind::Cut => "cut",
        StructureKind::Viaduct => "viaduct",
        StructureKind::Tunnel => "tunnel",
        StructureKind::Bridge => "bridge",
        StructureKind::Slope => "slope",
    }
}

pub(crate) fn structure_from_id(s: &str) -> Option<StructureKind> {
    Some(match s {
        "at_grade" => StructureKind::AtGrade,
        "embankment" => StructureKind::Embankment,
        "cut" => StructureKind::Cut,
        "viaduct" => StructureKind::Viaduct,
        "tunnel" => StructureKind::Tunnel,
        "bridge" => StructureKind::Bridge,
        "slope" => StructureKind::Slope,
        _ => return None,
    })
}

/// 線路網の読み込みの残り（分岐器の番数、手動の構造物・速度制限、路線の色）。
pub fn load_extras(conn: &Connection, net: &mut Network) -> ApiResult<()> {
    {
        let mut st = conn
            .prepare("SELECT node_id, number, speed_kmh FROM switch")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, Option<f64>>(2)?,
                ))
            })
            .map_err(db)?;
        for x in rows {
            let (n, num, v) = x.map_err(db)?;
            let n = rail_track::NodeId::new(n);
            if let Some(num) = num {
                net.switch_numbers.insert(n, u8::try_from(num).unwrap_or(u8::MAX));
            }
            if let Some(v) = v {
                net.switch_speeds.insert(n, v);
            }
        }
    }
    {
        let mut st = conn
            .prepare("SELECT id, segment_id, from_m, to_m, kind, manual FROM structure_span ORDER BY segment_id, id")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, f64>(2)?,
                    r.get::<_, f64>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                ))
            })
            .map_err(db)?;
        for x in rows {
            let (id, sid, f, t, kind, manual) = x.map_err(db)?;
            let kind = structure_from_id(&kind).ok_or_else(|| bad(format!("構造物の種類：{kind}")))?;
            net.structures.entry(SegmentId::new(sid)).or_default().push((
                id,
                StructureSpan {
                    kind,
                    from_m: f,
                    to_m: t,
                    manual: manual != 0,
                },
            ));
        }
    }
    {
        let mut st = conn
            .prepare(
                "SELECT id, segment_id, from_m, to_m, v_kmh FROM speed_restriction ORDER BY segment_id, id",
            )
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, f64>(2)?,
                    r.get::<_, f64>(3)?,
                    r.get::<_, f64>(4)?,
                ))
            })
            .map_err(db)?;
        for x in rows {
            let (id, sid, f, t, v) = x.map_err(db)?;
            net.speeds.entry(SegmentId::new(sid)).or_default().push((
                id,
                ManualLimit {
                    from_m: f,
                    to_m: t,
                    v_kmh: v,
                },
            ));
        }
    }
    load_stations(conn, net)?;
    load_signalling(conn, net)?;
    load_blocks(conn, net)?;
    load_facilities(conn, net)?;
    {
        let mut st = conn.prepare("SELECT id, color FROM line").map_err(db)?;
        let rows = st
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?)))
            .map_err(db)?;
        for x in rows {
            let (id, c) = x.map_err(db)?;
            net.line_colors.insert(id, c);
        }
    }
    Ok(())
}

/// 貨物駅の荷役区間・コンテナホームを読み込む（貨物拡張スキーマ v7）。
fn load_facilities(conn: &Connection, net: &mut Network) -> ApiResult<()> {
    use crate::facility::{ContainerPlatform, LoadingSpot, TrackSpan};
    let mut st = conn
        .prepare("SELECT id, station_id, name, segment_id, from_m, to_m, site_id FROM f_loading_spot")
        .map_err(db)?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                LoadingSpot {
                    station: r.get(1)?,
                    name: r.get(2)?,
                    span: TrackSpan {
                        segment: r.get(3)?,
                        from_m: r.get(4)?,
                        to_m: r.get(5)?,
                    },
                    site: r.get(6)?,
                },
            ))
        })
        .map_err(db)?;
    for x in rows {
        let (id, s) = x.map_err(db)?;
        net.facilities.spots.insert(id, s);
    }
    let mut st = conn
        .prepare("SELECT id, station_id, name FROM f_container_platform")
        .map_err(db)?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                ContainerPlatform {
                    station: r.get(1)?,
                    name: r.get(2)?,
                    tracks: Vec::new(),
                },
            ))
        })
        .map_err(db)?;
    for x in rows {
        let (id, d) = x.map_err(db)?;
        net.facilities.docks.insert(id, d);
    }
    let mut st = conn
        .prepare(
            "SELECT platform_id, segment_id, from_m, to_m FROM f_platform_track ORDER BY platform_id, seq",
        )
        .map_err(db)?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                TrackSpan {
                    segment: r.get(1)?,
                    from_m: r.get(2)?,
                    to_m: r.get(3)?,
                },
            ))
        })
        .map_err(db)?;
    for x in rows {
        let (id, t) = x.map_err(db)?;
        if let Some(d) = net.facilities.docks.get_mut(&id) {
            d.tracks.push(t);
        }
    }
    Ok(())
}

/// 駅間区間の閉塞方式を読み込む（共通スキーマ v7）。
fn load_blocks(conn: &Connection, net: &mut Network) -> ApiResult<()> {
    let mut st = conn
        .prepare("SELECT segment_id, method, exchange_s FROM block_section_cfg")
        .map_err(db)?;
    let rows = st
        .query_map([], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, f64>(2)?))
        })
        .map_err(db)?;
    for x in rows {
        let (sid, m, ex) = x.map_err(db)?;
        let method =
            rail_interlock::BlockMethod::from_code(&m).ok_or_else(|| bad(format!("閉塞方式：{m}")))?;
        net.block_cfg.insert(
            SegmentId::new(sid),
            crate::network::BlockCfg {
                method,
                exchange_s: ex,
            },
        );
    }
    Ok(())
}

/// 軌道回路の継目・信号機を読み込む（共通スキーマ v6）。
fn load_signalling(conn: &Connection, net: &mut Network) -> ApiResult<()> {
    use rail_interlock::{AspectSystem, Joint, Loc, Origin, Signal, SignalKind};
    let origin = |s: &str| Origin::from_code(s).ok_or_else(|| bad(format!("信号設備の出どころ：{s}")));
    {
        let mut st = conn
            .prepare("SELECT id, segment_id, at_m, origin FROM tvd_joint")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, f64>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .map_err(db)?;
        for x in rows {
            let (id, sid, at_m, o) = x.map_err(db)?;
            net.joints.insert(
                id,
                Joint {
                    loc: Loc {
                        seg: SegmentId::new(sid),
                        at_m,
                    },
                    origin: origin(&o)?,
                },
            );
        }
    }
    let mut st = conn
        .prepare("SELECT id, name, kind, segment_id, at_m, dir, aspect_set, sight_m, origin FROM signal")
        .map_err(db)?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, f64>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, Option<f64>>(7)?,
                r.get::<_, String>(8)?,
            ))
        })
        .map_err(db)?;
    for x in rows {
        let (id, name, kind, sid, at_m, dir, aspects, sight_m, o) = x.map_err(db)?;
        net.signals.insert(
            id,
            Signal {
                name,
                kind: SignalKind::from_code(&kind).ok_or_else(|| bad(format!("信号機の種別：{kind}")))?,
                loc: Loc {
                    seg: SegmentId::new(sid),
                    at_m,
                },
                dir: if dir == "ba" { Dir::BtoA } else { Dir::AtoB },
                aspects: AspectSystem::from_code(&aspects)
                    .ok_or_else(|| bad(format!("現示体系：{aspects}")))?,
                sight_m,
                origin: origin(&o)?,
            },
        );
    }
    Ok(())
}

/// 駅・線路の役割・ホームを読み込む（共通スキーマ v5）。
fn load_stations(conn: &Connection, net: &mut Network) -> ApiResult<()> {
    use rail_station::{PlatformFace, Side, Station, StationKind, TrackRole, TrackUse};
    {
        let mut st = conn
            .prepare("SELECT id, name, kind, area_json FROM station")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .map_err(db)?;
        for x in rows {
            let (id, name, kind, area) = x.map_err(db)?;
            let kind = StationKind::from_code(&kind).ok_or_else(|| bad(format!("駅の種別：{kind}")))?;
            let area: Vec<(f64, f64)> =
                serde_json::from_str(&area).map_err(|e| bad(format!("駅 {id} のエリア：{e}")))?;
            net.stations.insert(id, Station { name, kind, area });
        }
    }
    {
        let mut st = conn
            .prepare("SELECT segment_id, number, uses FROM track_role")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(db)?;
        for x in rows {
            let (sid, number, uses) = x.map_err(db)?;
            let uses = uses
                .split(',')
                .filter(|u| !u.is_empty())
                .map(|u| TrackUse::from_code(u).ok_or_else(|| bad(format!("線路の用途：{u}"))))
                .collect::<ApiResult<Vec<_>>>()?;
            net.roles.insert(SegmentId::new(sid), TrackRole { number, uses });
        }
    }
    {
        let mut st = conn
            .prepare(
                "SELECT id, station_id, segment_id, from_m, to_m, side, platform_group, effective_len_m
                 FROM platform_face ORDER BY id",
            )
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, f64>(3)?,
                    r.get::<_, f64>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, f64>(7)?,
                ))
            })
            .map_err(db)?;
        for x in rows {
            let (id, station, sid, from_m, to_m, side, group, eff) = x.map_err(db)?;
            let side = match side.as_str() {
                "left" => Side::Left,
                "right" => Side::Right,
                _ => return Err(bad(format!("ホームの側：{side}"))),
            };
            net.platforms.insert(
                id,
                PlatformFace {
                    station,
                    segment: SegmentId::new(sid),
                    from_m,
                    to_m,
                    side,
                    group,
                    effective_len_m: eff,
                },
            );
        }
    }
    Ok(())
}

/// 線路網をすべての行に直す。
pub fn to_rows(net: &Network) -> Rows {
    let mut out = Rows::new();
    for n in net.graph.nodes() {
        let id = n.id.raw();
        let kind = match &n.kind {
            NodeKind::BufferStop => "buffer",
            NodeKind::Plain => "joint",
            NodeKind::Switch(_) => "switch",
            NodeKind::Crossing(_) => "crossing",
        };
        out.insert(
            ("node", vec![id]),
            obj(json!({"id": id, "kind": kind, "lon": n.pos.lon, "lat": n.pos.lat, "z_rail": null})),
        );
        match &n.kind {
            NodeKind::Switch(legs) => {
                out.insert(
                    ("switch", vec![id]),
                    obj(json!({
                        "node_id": id,
                        "number": net.switch_numbers.get(&n.id).map(|x| i64::from(*x)),
                        "speed_kmh": net.switch_speeds.get(&n.id),
                        "leg_toe": legs.toe.raw(),
                        "leg_normal": legs.branches.first().map(|s| s.raw()),
                        "leg_reverse": legs.branches.get(1).map(|s| s.raw()),
                    })),
                );
            }
            NodeKind::Crossing(legs) => {
                let [(a1, b1), (a2, b2)] = legs.pairs;
                out.insert(
                    ("crossing", vec![id]),
                    obj(json!({"node_id": id, "pair1_a": a1.raw(), "pair1_b": b1.raw(), "pair2_a": a2.raw(), "pair2_b": b2.raw()})),
                );
            }
            _ => {}
        }
    }
    for s in net.graph.segments() {
        let id = s.id.raw();
        let g = net.geom.get(&s.id);
        out.insert(
            ("segment", vec![id]),
            obj(json!({
                "id": id, "node_a": s.a.raw(), "node_b": s.b.raw(), "length_m": s.length_m,
                "track_class": class_to_str(s.attrs.track_class),
                "gauges": gauges_to_str(s.attrs.gauges),
                "electrification": elec_to_str(s.attrs.electrification),
                "max_speed_kmh": s.attrs.max_speed_kmh.map(i64::from),
                "dead_section": dead_to_str(s.attrs.dead_section),
                "clearance": s.attrs.clearance.map(rail_track::Clearance::code),
                "max_axle_load_t": s.attrs.max_axle_load_t,
                "parent_segment": g.and_then(|g| g.parent).map(|p| p.raw()),
                "offset_m": g.and_then(|g| g.parent.map(|_| g.offset_m)),
            })),
        );
        if let Some(g) = g {
            for (i, ip) in g.ips.iter().enumerate() {
                out.insert(
                    ("h_ip", vec![id, i as i64]),
                    obj(json!({
                        "segment_id": id, "seq": i, "lon": ip.p.lon, "lat": ip.p.lat, "radius_m": ip.radius_m,
                        "radius_mode": if ip.mode == RadiusMode::Manual { "manual" } else { "auto" },
                        "transition": if ip.transition == Transition::None { "none" } else { "auto" },
                    })),
                );
            }
            for (i, v) in g.vips.iter().enumerate() {
                out.insert(
                    ("v_ip", vec![id, i as i64]),
                    obj(json!({"segment_id": id, "seq": i, "s_m": v.s_m, "z_m": v.z_m, "rv_m": v.rv_m, "locked": 0})),
                );
            }
        }
        for (sid, st) in net.structures.get(&s.id).into_iter().flatten() {
            out.insert(
                ("structure_span", vec![*sid]),
                obj(
                    json!({"id": sid, "segment_id": id, "from_m": st.from_m, "to_m": st.to_m,
                    "kind": structure_id(st.kind), "manual": i64::from(st.manual)}),
                ),
            );
        }
        for (rid, r) in net.speeds.get(&s.id).into_iter().flatten() {
            out.insert(
                ("speed_restriction", vec![*rid]),
                obj(json!({"id": rid, "segment_id": id, "from_m": r.from_m, "to_m": r.to_m, "v_kmh": r.v_kmh})),
            );
        }
    }
    for (lid, r) in &net.lines {
        out.insert(
            ("line", vec![*lid]),
            obj(json!({
                "id": lid, "name": r.name, "color": net.line_colors.get(lid).cloned().flatten(),
                "km_origin_m": r.start_km_m,
                "km_breaks": serde_json::to_string(&r.breaks).unwrap_or_else(|_| "[]".into()),
            })),
        );
        for (i, t) in r.steps.iter().enumerate() {
            out.insert(
                ("line_segment", vec![*lid, i as i64]),
                obj(json!({"line_id": lid, "seq": i, "segment_id": t.seg.raw(),
                    "dir": if t.dir == Dir::AtoB { "ab" } else { "ba" }})),
            );
        }
    }
    for (id, st) in &net.stations {
        out.insert(
            ("station", vec![*id]),
            obj(json!({
                "id": id, "name": st.name, "kind": st.kind.code(),
                "area_json": serde_json::to_string(&st.area).unwrap_or_else(|_| "[]".into()),
            })),
        );
    }
    for (sid, r) in &net.roles {
        let uses: Vec<&str> = r.uses.iter().map(|u| u.code()).collect();
        out.insert(
            ("track_role", vec![sid.raw()]),
            obj(json!({"segment_id": sid.raw(), "number": r.number, "uses": uses.join(",")})),
        );
    }
    // 信号設備：線路が消えたものは出さない。線路が短くなったら位置を線路の中に収める
    // （線路を分けたときの付け替えは netedit::split_with_geometry）
    let seg_len = |s: SegmentId| net.graph.segment(s).map(|x| x.length_m);
    for (id, j) in &net.joints {
        let Some(len) = seg_len(j.loc.seg) else { continue };
        out.insert(
            ("tvd_joint", vec![*id]),
            obj(
                json!({"id": id, "segment_id": j.loc.seg.raw(), "at_m": j.loc.at_m.clamp(0.0, len),
                "origin": j.origin.code()}),
            ),
        );
    }
    for (id, s) in &net.signals {
        let Some(len) = seg_len(s.loc.seg) else { continue };
        out.insert(
            ("signal", vec![*id]),
            obj(json!({
                "id": id, "name": s.name, "kind": s.kind.code(), "segment_id": s.loc.seg.raw(),
                "at_m": s.loc.at_m.clamp(0.0, len), "dir": if s.dir == Dir::AtoB { "ab" } else { "ba" },
                "aspect_set": s.aspects.code(), "sight_m": s.sight_m, "origin": s.origin.code(),
            })),
        );
    }
    for (sid, c) in &net.block_cfg {
        if seg_len(*sid).is_none() {
            continue;
        }
        out.insert(
            ("block_section_cfg", vec![sid.raw()]),
            obj(json!({"segment_id": sid.raw(), "method": c.method.code(), "exchange_s": c.exchange_s})),
        );
    }
    for (id, f) in &net.platforms {
        out.insert(
            ("platform_face", vec![*id]),
            obj(json!({
                "id": id, "station_id": f.station, "segment_id": f.segment.raw(),
                "from_m": f.from_m, "to_m": f.to_m,
                "side": if f.side == rail_station::Side::Left { "left" } else { "right" },
                "platform_group": f.group, "effective_len_m": f.effective_len_m,
            })),
        );
    }
    for (id, s) in &net.facilities.spots {
        out.insert(
            ("f_loading_spot", vec![*id]),
            obj(json!({
                "id": id, "station_id": s.station, "name": s.name, "segment_id": s.span.segment,
                "from_m": s.span.from_m, "to_m": s.span.to_m, "site_id": s.site,
            })),
        );
    }
    for (id, d) in &net.facilities.docks {
        out.insert(
            ("f_container_platform", vec![*id]),
            obj(json!({"id": id, "station_id": d.station, "name": d.name})),
        );
        for (k, t) in d.tracks.iter().enumerate() {
            out.insert(
                ("f_platform_track", vec![*id, k as i64]),
                obj(json!({
                    "platform_id": id, "seq": k as i64, "segment_id": t.segment,
                    "from_m": t.from_m, "to_m": t.to_m,
                })),
            );
        }
    }
    out
}

/// 表の並び（親から子）と主キーの列。
pub(crate) type TableList = [(&'static str, &'static [&'static str])];

fn key_cols(tables: &TableList, table: &str) -> &'static [&'static str] {
    tables
        .iter()
        .find(|(t, _)| *t == table)
        .map(|(_, k)| *k)
        .unwrap_or(&[])
}

fn change(tables: &TableList, table: &'static str, key: &[i64], row: Option<Map<String, Json>>) -> RowChange {
    let cols = key_cols(tables, table);
    RowChange {
        table,
        key: cols.iter().copied().zip(key.iter().copied()).collect(),
        row,
    }
}

/// 前後の行の差分。削除は子の表から、追加・変更は親の表から。
pub fn diff(old: &Rows, new: &Rows) -> Vec<RowChange> {
    diff_tables(&TABLES, old, new)
}

/// [`diff`] を任意の表の並びで行う（車両の保存などでも使う）。
pub(crate) fn diff_tables(tables: &TableList, old: &Rows, new: &Rows) -> Vec<RowChange> {
    let mut out = Vec::new();
    for (t, _) in tables.iter().rev() {
        for ((table, key), _) in old.range((*t, Vec::new())..).take_while(|((x, _), _)| x == t) {
            if !new.contains_key(&(*table, key.clone())) {
                out.push(change(tables, table, key, None));
            }
        }
    }
    for (t, _) in tables.iter() {
        for ((table, key), row) in new.range((*t, Vec::new())..).take_while(|((x, _), _)| x == t) {
            if old.get(&(*table, key.clone())) != Some(row) {
                out.push(change(tables, table, key, Some(row.clone())));
            }
        }
    }
    out
}

/// 書き込みスレッドで、線路網を読み込んで `f` で変え、差分を1つの元に戻せる操作として記録する。
/// `f` は（操作の名前、返す値）を返す。変更がなければ何も記録しない。
pub fn edit<R: Send + 'static>(
    w: &crate::Writer,
    f: impl FnOnce(&mut Network) -> ApiResult<(String, R)> + Send + 'static,
) -> ApiResult<R> {
    w.call(move |st| {
        let s = st.store.as_mut().ok_or_else(crate::writer::no_project)?;
        let old = crate::network::load(s.conn())?;
        let mut new = old.clone();
        let (label, r) = f(&mut new)?;
        let changes = diff(&to_rows(&old), &to_rows(&new));
        if !changes.is_empty() {
            st.history.execute(s, Box::new(RowEdit::new(label, changes)))?;
        }
        Ok(r)
    })?
}

/// 変更の差分だけを作る（テスト・確定の前の確認用）。
pub fn changes_for(
    conn: &Connection,
    f: impl FnOnce(&mut Network) -> ApiResult<String>,
) -> ApiResult<RowEdit> {
    let old = crate::network::load(conn)?;
    let mut new = old.clone();
    let label = f(&mut new)?;
    Ok(RowEdit::new(label, diff(&to_rows(&old), &to_rows(&new))))
}

/// 新しい ID（表の中の最大値の次）。
pub(crate) fn next_key<T>(m: &BTreeMap<i64, T>) -> i64 {
    m.keys().next_back().copied().unwrap_or(0) + 1
}

pub(crate) fn not_found(what: &str, id: i64) -> ApiError {
    ApiError::new(ErrorCode::new("TRK", 216), format!("{what} {id} がありません"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::network::{commit_changes, load, CommitInput};
    use rail_core::command::History;
    use rail_store::Store;

    pub(crate) fn store(dir: &tempfile::TempDir) -> Store {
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

    #[test]
    fn rows_roundtrip_through_database() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let mut s = store(&dir);
        let mut h: History<Store> = History::default();
        let ip = |lon: f64, lat: f64| crate::align::IpInput {
            lon,
            lat,
            radius_m: None,
            transition: true,
        };
        let input = CommitInput {
            profile: crate::profile::ProfileInput {
                ips: vec![ip(139.70, 35.60), ip(139.73, 35.60), ip(139.75, 35.62)],
                vips: Some(vec![
                    crate::profile::VipInput {
                        s_m: 0.0,
                        z_m: 10.0,
                        rv_m: None,
                    },
                    crate::profile::VipInput {
                        s_m: 5000.0,
                        z_m: 20.0,
                        rv_m: None,
                    },
                ]),
                manual_structures: vec![],
                class: "main".into(),
                relaxed: false,
                track_count: 2,
                cost_mode: false,
                ..Default::default()
            },
            track_count: 2,
            ..Default::default()
        };
        let (edit, _) = commit_changes(s.conn(), &input).unwrap_or_else(|e| panic!("{e:?}"));
        h.execute(&mut s, Box::new(edit))
            .unwrap_or_else(|e| panic!("{e}"));
        let net = load(s.conn()).unwrap_or_else(|e| panic!("{e:?}"));
        // 読み込んで行に直したものと、もう一度読み込んで行に直したものは同じ（差分なし）
        let again = load(s.conn()).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(diff(&to_rows(&net), &to_rows(&again)).is_empty());
        // 手動の構造物と速度制限を足して保存 → 読み直して同じ
        let e = changes_for(s.conn(), |n| {
            let seg = n
                .graph
                .segments()
                .next()
                .map(|x| x.id)
                .unwrap_or_else(|| panic!());
            n.structures.entry(seg).or_default().push((
                1,
                StructureSpan {
                    kind: StructureKind::Viaduct,
                    from_m: 100.0,
                    to_m: 300.0,
                    manual: true,
                },
            ));
            n.speeds.entry(seg).or_default().push((
                1,
                ManualLimit {
                    from_m: 0.0,
                    to_m: 500.0,
                    v_kmh: 45.0,
                },
            ));
            Ok("足す".into())
        })
        .unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(e.changes.len(), 2);
        h.execute(&mut s, Box::new(e)).unwrap_or_else(|e| panic!("{e}"));
        let net2 = load(s.conn()).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(net2.structures.values().flatten().count(), 1);
        assert_eq!(
            net2.speeds
                .values()
                .flatten()
                .map(|x| x.1.v_kmh)
                .collect::<Vec<_>>(),
            vec![45.0]
        );
        // 線路を消す差分は、子の表から並ぶ（h_ip・structure_span → segment → node）
        let del = changes_for(s.conn(), |n| {
            let seg = n
                .graph
                .segments()
                .next()
                .map(|x| x.id)
                .unwrap_or_else(|| panic!());
            n.lines.clear();
            let kids: Vec<SegmentId> = n
                .geom
                .iter()
                .filter(|(_, g)| g.parent == Some(seg))
                .map(|(k, _)| *k)
                .collect();
            for k in kids.iter().chain([&seg]) {
                n.geom.remove(k);
                n.structures.remove(k);
                n.speeds.remove(k);
            }
            n.graph
                .remove_segments(&[kids, vec![seg]].concat())
                .map_err(|e| bad(e.to_string()))?;
            Ok("消す".into())
        })
        .unwrap_or_else(|e| panic!("{e:?}"));
        let order: Vec<&str> = del.changes.iter().map(|c| c.table).collect();
        let pos = |t: &str| order.iter().position(|x| *x == t).unwrap_or(usize::MAX);
        assert!(
            pos("line_segment") < pos("h_ip") && pos("h_ip") < pos("segment") && pos("segment") < pos("node")
        );
        assert!(pos("structure_span") < pos("segment"));
        h.execute(&mut s, Box::new(del)).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(load(s.conn()).map(|n| n.graph.segments().count()).unwrap_or(9), 0);
        // 元に戻すと、子の行（h_ip・構造物・速度制限）まで戻る
        h.undo(&mut s).unwrap_or_else(|e| panic!("{e}"));
        let back = load(s.conn()).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(diff(&to_rows(&net2), &to_rows(&back)).is_empty());
    }
}
