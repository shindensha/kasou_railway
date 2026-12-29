//! ダイヤ：列車の作成・編集と、時刻の計算、運行図表の表示データ（T-401・T-402・T-405・T-502、共通スキーマ v9）。
//!
//! - 列車は「路線（向き）・始発駅・終着駅・編成・種別・発車時刻」から作る。途中駅は路線の順に並べ、
//!   種別の既定（全駅停車・始終着だけ）で停車・通過を決め、駅ごとに切り替え・番線を指定できる。
//! - 時刻は走行計算（T-304）の基準運転時分に余裕時分（既定 5%、15 秒単位で切り上げ）と停車時間を
//!   足して決める（[`rail_timetable::Train::plan_times`]）。経路は路線の線路を、指定した番線を経由してたどる。
//! - 運行図表は路線の駅をキロ程に並べ、その駅を通る列車のスジ・交換（○）・追越し（◁）・競合を返す。
//! - 競合は列車の経路の線路ごとの占有時間（[`rail_timetable::blocking_times`]）から検出する。駅の中の線路は
//!   番線、駅間の線路は閉塞区間とみなす（駅間1閉塞。自動閉塞の区間分けは後で）。
//!
//! エラーコード（ダイヤ）：
//! - E-TT-501 列車の入力が正しくない（列車番号の重複・駅の順序など）
//! - E-TT-502 列車・種別・路線・駅がない
//! - E-TT-503 時刻を計算できない（編成がない・走行計算の誤り）
//! - E-TT-504 経路に駅が見つからない（番線の指定・路線の向きを確かめる）
//! - E-TT-506 編成が上限を超える（牽引定数・換算両数・停車駅の有効長、FT-304）
//! - E-TT-507 編成が連結の規則に反する（危険物の隔離・大物車の控車、FT-305）
//! - E-TT-508 自動調整の計算の間にダイヤ・線路が変わった（T-506、[`crate::adjust`]）
//! - E-TT-505 編成が入れない区間がある（非電化区間・交直の境界など。付け替える駅と、全区間を走れる
//!   機関車の形式を案内する、FT-306）
//!
//! trace: T-401, T-402, T-405, T-502, T-503, FT-304, FT-306

use crate::api::{ApiError, ApiResult};
use crate::netmodel::{diff_tables, Rows, TableList};
use crate::network::Network;
use crate::runpath::{line_steps, steps_path, via_steps, via_steps_any};
use crate::stock::StockData;
use rail_core::ErrorCode;
use rail_store::edit::RowEdit;
use rail_timetable::{
    blocking_times, detect_conflicts, BlockingParams, ConflictKind, MarginSpec, Motion, Occupation, Resource,
    ResourceUse, Setup, StopKind, TimeMs, Train, TrainStop,
};
use rail_track::{Dir, SegmentId, Travel};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value as Json};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn err(n: u16, msg: impl Into<String>) -> ApiError {
    ApiError::new(ErrorCode::new("TT", n), msg)
}

fn db(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(ErrorCode::new("DB", 22), "ダイヤのデータを読み込めません").with_detail(e.to_string())
}

/// 既定の停車時間 [s]
pub const DEFAULT_DWELL_S: u32 = 30;
/// 信号の見通し距離 [m]（占有時間の確認点）
const SIGHT_M: f64 = 200.0;
/// 過走余裕 [m]
const OVERLAP_M: f64 = 50.0;

/// 列車種別。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Kind {
    pub id: i64,
    pub name: String,
    pub color: String,
    pub line_style: String,
    pub priority: f64,
    /// 'all'（全駅停車）か 'ends'（始終着だけ）
    pub default_stop_rule: String,
    pub is_freight: bool,
}

/// 保存する列車。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrainRec {
    pub id: i64,
    pub number: String,
    pub kind_id: i64,
    pub name: Option<String>,
    pub consist_id: Option<i64>,
    pub line_id: i64,
    pub reverse: bool,
    pub margin: MarginSpec,
    pub stops: Vec<TrainStop>,
    /// 自動調整で変えない（T-505）
    #[serde(default)]
    pub no_auto: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TimetableData {
    pub kinds: BTreeMap<i64, Kind>,
    pub trains: BTreeMap<i64, TrainRec>,
}

const TABLES: [(&str, &[&str]); 2] = [("train", &["id"]), ("train_stop", &["train_id", "seq"])];

fn kind_code(k: StopKind) -> &'static str {
    match k {
        StopKind::Origin => "origin",
        StopKind::Stop => "stop",
        StopKind::Pass => "pass",
        StopKind::OperationalStop => "opstop",
        StopKind::Terminus => "terminus",
    }
}

fn kind_from(s: &str) -> StopKind {
    match s {
        "origin" => StopKind::Origin,
        "pass" => StopKind::Pass,
        "opstop" => StopKind::OperationalStop,
        "terminus" => StopKind::Terminus,
        _ => StopKind::Stop,
    }
}

fn obj(v: Json) -> Map<String, Json> {
    match v {
        Json::Object(m) => m,
        _ => Map::new(),
    }
}

impl TimetableData {
    pub fn to_rows(&self) -> Rows {
        let mut out = Rows::new();
        for (&id, t) in &self.trains {
            out.insert(
                ("train", vec![id]),
                obj(json!({
                    "id": id, "version_id": 1, "number": t.number, "kind_id": t.kind_id, "name": t.name,
                    "day_mask": 1, "consist_id": t.consist_id,
                    "via_json": json!({"line_id": t.line_id, "reverse": t.reverse}).to_string(),
                    "margin_json": serde_json::to_string(&t.margin).unwrap_or_default(),
                    "priority": Json::Null, "no_auto": i64::from(t.no_auto), "is_deadhead": 0,
                })),
            );
            for (i, s) in t.stops.iter().enumerate() {
                out.insert(
                    ("train_stop", vec![id, i as i64]),
                    obj(json!({
                        "train_id": id, "seq": i as i64, "station_id": s.station, "kind": kind_code(s.kind),
                        "arr_ms": s.arr, "dep_ms": s.dep, "track_segment": s.track,
                        "track_pinned": i64::from(s.track_pinned), "time_pinned": i64::from(s.time_pinned),
                        "min_dwell_s": s.min_dwell_s,
                    })),
                );
            }
        }
        out
    }
}

pub fn load(conn: &Connection) -> ApiResult<TimetableData> {
    let mut d = TimetableData::default();
    let mut st = conn
        .prepare("SELECT id, name, color, line_style, priority, default_stop_rule, is_freight FROM service_kind ORDER BY id")
        .map_err(db)?;
    let rows = st
        .query_map([], |r| {
            Ok(Kind {
                id: r.get(0)?,
                name: r.get(1)?,
                color: r.get(2)?,
                line_style: r.get(3)?,
                priority: r.get(4)?,
                default_stop_rule: r.get(5)?,
                is_freight: r.get::<_, i64>(6)? != 0,
            })
        })
        .map_err(db)?;
    for k in rows {
        let k = k.map_err(db)?;
        d.kinds.insert(k.id, k);
    }
    let mut st = conn
        .prepare("SELECT id, number, kind_id, name, consist_id, via_json, margin_json, no_auto FROM train WHERE version_id = 1 ORDER BY id")
        .map_err(db)?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<i64>>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, i64>(7)? != 0,
            ))
        })
        .map_err(db)?;
    for x in rows {
        let (id, number, kind_id, name, consist_id, via, margin, no_auto) = x.map_err(db)?;
        let v: Json = serde_json::from_str(&via).map_err(db)?;
        d.trains.insert(
            id,
            TrainRec {
                id,
                number,
                kind_id,
                name,
                consist_id,
                line_id: v["line_id"].as_i64().unwrap_or(0),
                reverse: v["reverse"].as_bool().unwrap_or(false),
                margin: serde_json::from_str(&margin).map_err(db)?,
                stops: Vec::new(),
                no_auto,
            },
        );
    }
    let mut st = conn
        .prepare(
            "SELECT train_id, station_id, kind, arr_ms, dep_ms, track_segment, track_pinned, time_pinned, min_dwell_s
             FROM train_stop ORDER BY train_id, seq",
        )
        .map_err(db)?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                TrainStop {
                    station: r.get(1)?,
                    kind: kind_from(&r.get::<_, String>(2)?),
                    arr: r.get(3)?,
                    dep: r.get(4)?,
                    track: r.get(5)?,
                    track_pinned: r.get::<_, i64>(6)? != 0,
                    time_pinned: r.get::<_, i64>(7)? != 0,
                    min_dwell_s: r.get::<_, Option<i64>>(8)?.map(|x| x.max(0) as u32),
                },
            ))
        })
        .map_err(db)?;
    for x in rows {
        let (tid, s) = x.map_err(db)?;
        if let Some(t) = d.trains.get_mut(&tid) {
            t.stops.push(s);
        }
    }
    Ok(d)
}

pub fn changes(label: impl Into<String>, old: &TimetableData, new: &TimetableData) -> RowEdit {
    let tables: &TableList = &TABLES;
    // 変わった列車だけを行に直して比べる（列車が多いとき、1本の編集を速くする。T-407）
    let only = |a: &TimetableData, b: &TimetableData| TimetableData {
        kinds: a.kinds.clone(),
        trains: a
            .trains
            .iter()
            .filter(|(id, t)| b.trains.get(id) != Some(t))
            .map(|(id, t)| (*id, t.clone()))
            .collect(),
    };
    let (o, n) = (only(old, new), only(new, old));
    RowEdit::new(label, diff_tables(tables, &o.to_rows(), &n.to_rows()))
}

// ---- 路線と駅 ----

/// 路線上の駅：路線の始点からの範囲 [m]（駅の線路を最初に通る所から出る所まで）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LineStation {
    pub id: i64,
    pub name: String,
    pub from_m: f64,
    pub to_m: f64,
    /// 図表の位置（範囲の中央）[km]
    pub km: f64,
    /// 駅の線路（線路 ID・名前）。路線の線路が先
    pub tracks: Vec<(i64, String)>,
}

fn station_sets(net: &Network) -> BTreeMap<i64, BTreeSet<SegmentId>> {
    net.stations
        .iter()
        .map(|(id, st)| {
            (
                *id,
                crate::station::station_segments(net, st).into_iter().collect(),
            )
        })
        .collect()
}

fn seg_len(net: &Network, s: SegmentId) -> f64 {
    net.graph.segment(s).map_or(0.0, |x| x.length_m)
}

/// 路線の駅をキロ程の順に。
pub fn line_stations(net: &Network, line_id: i64) -> ApiResult<Vec<LineStation>> {
    let steps =
        line_steps(net, line_id, false).map_err(|_| err(502, format!("路線 {line_id} がありません")))?;
    let sets = station_sets(net);
    let mut out = Vec::new();
    for (id, set) in &sets {
        let mut off = 0.0;
        let mut range: Option<(f64, f64)> = None;
        for t in &steps {
            let len = seg_len(net, t.seg);
            if set.contains(&t.seg) {
                range = Some(range.map_or((off, off + len), |(a, _)| (a, off + len)));
            }
            off += len;
        }
        if let Some((a, b)) = range {
            let name = net.stations.get(id).map(|s| s.name.clone()).unwrap_or_default();
            let on_line: BTreeSet<i64> = steps.iter().map(|t| t.seg.raw()).collect();
            let mut tracks: Vec<(i64, String)> = set
                .iter()
                .map(|sid| {
                    let label = net
                        .roles
                        .get(sid)
                        .map(|r| r.number.clone())
                        .filter(|x| !x.is_empty())
                        .unwrap_or_else(|| format!("線路 {}", sid.raw()));
                    (sid.raw(), label)
                })
                .collect();
            tracks.sort_by_key(|(sid, _)| (!on_line.contains(sid), *sid));
            out.push(LineStation {
                id: *id,
                name,
                from_m: a,
                to_m: b,
                km: (a + b) / 2000.0,
                tracks,
            });
        }
    }
    out.sort_by(|a, b| a.from_m.total_cmp(&b.from_m).then(a.id.cmp(&b.id)));
    Ok(out)
}

/// 列車の経路（線路の並び）と、各駅の位置（経路の始点からの距離 [m]）。
#[derive(Debug, Clone)]
pub struct TrainPath {
    pub steps: Vec<Travel>,
    pub station_s: Vec<f64>,
    pub length_m: f64,
}

/// 列車の経路を求める（番線の指定を経由する）。走行計算はしない。
pub fn train_path(
    net: &Network,
    sets: &BTreeMap<i64, BTreeSet<SegmentId>>,
    t: &TrainRec,
    compat: &rail_track::VehicleCompat,
) -> ApiResult<TrainPath> {
    let line = line_steps(net, t.line_id, t.reverse)
        .map_err(|_| err(502, format!("路線 {} がありません", t.line_id)))?;
    let via: Vec<i64> = t.stops.iter().filter_map(|s| s.track).collect();
    // まず車両が入れる経路を探し、終着駅の先の制約などで通れないときは線路のつながりだけでたどる。
    // 実際の始発〜終着の間の適合は schedule・occupations_and_limits で区間ごとに照査する。
    let all = match via_steps(net, &line, &via, compat) {
        Ok(v) => v,
        Err(_) => via_steps_any(net, &line, &via)?,
    };
    let set_of = |sid: i64| {
        sets.get(&sid)
            .ok_or_else(|| err(502, format!("駅 {sid} がありません")))
    };
    if t.stops.len() < 2 {
        return Err(err(501, "駅が2つ以上必要です"));
    }
    let (Some(first), Some(last)) = (t.stops.first(), t.stops.last()) else {
        return Err(err(501, "駅が2つ以上必要です"));
    };
    let fs = set_of(first.station)?;
    let ls = set_of(last.station)?;
    let i0 = all.iter().position(|x| fs.contains(&x.seg)).ok_or_else(|| {
        err(
            504,
            format!("始発駅「{}」を通りません", station_name(net, first.station)),
        )
    })?;
    let i1 = all
        .iter()
        .rposition(|x| ls.contains(&x.seg))
        .filter(|i| *i >= i0)
        .ok_or_else(|| {
            err(
                504,
                format!("終着駅「{}」を通りません", station_name(net, last.station)),
            )
        })?;
    let steps: Vec<Travel> = all[i0..=i1].to_vec();
    let length_m: f64 = steps.iter().map(|x| seg_len(net, x.seg)).sum();
    let n = t.stops.len();
    let mut station_s = Vec::with_capacity(n);
    let mut cursor = 0usize;
    for (k, st) in t.stops.iter().enumerate() {
        if k == 0 {
            station_s.push(0.0);
            continue;
        }
        if k + 1 == n {
            station_s.push(length_m);
            continue;
        }
        let set = set_of(st.station)?;
        // cursor から先で最初に駅の線路に入る所から、続けて駅の中にいる間
        let mut off: f64 = steps[..cursor].iter().map(|x| seg_len(net, x.seg)).sum();
        let mut range: Option<(f64, f64)> = None;
        let mut j = cursor;
        while j < steps.len() {
            let len = seg_len(net, steps[j].seg);
            if set.contains(&steps[j].seg) {
                range = Some(range.map_or((off, off + len), |(a, _)| (a, off + len)));
            } else if range.is_some() {
                break;
            }
            off += len;
            j += 1;
        }
        let (a, b) = range.ok_or_else(|| {
            err(
                504,
                format!(
                    "途中駅「{}」を通りません（番線の指定を確かめてください）",
                    station_name(net, st.station)
                ),
            )
        })?;
        station_s.push((a + b) / 2.0);
        cursor = j.saturating_sub(1);
    }
    Ok(TrainPath {
        steps,
        station_s,
        length_m,
    })
}

fn station_name(net: &Network, id: i64) -> String {
    net.stations
        .get(&id)
        .map(|s| s.name.clone())
        .unwrap_or_else(|| format!("駅 {id}"))
}

/// 走行計算の結果の運転曲線で、先頭が `x` に初めて達する時刻 [ms]。
fn t_at(profile: &[rail_runcalc::ProfilePoint], x: f64) -> Option<TimeMs> {
    let first = profile.first()?;
    if x <= first.s_m {
        return Some((first.t_s * 1000.0).round() as TimeMs);
    }
    for w in profile.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if x <= b.s_m && b.s_m > a.s_m {
            let f = (x - a.s_m) / (b.s_m - a.s_m);
            return Some(((a.t_s + (b.t_s - a.t_s) * f) * 1000.0).round() as TimeMs);
        }
    }
    None
}

/// 列車の時刻を計算し直す（始発の発車時刻はそのまま）。
pub fn schedule(net: &Network, stock: &StockData, t: &mut TrainRec) -> ApiResult<()> {
    let cid = t
        .consist_id
        .ok_or_else(|| err(503, format!("列車 {} の編成を選んでください", t.number)))?;
    let c = stock
        .consists
        .get(&cid)
        .ok_or_else(|| err(502, format!("編成 {cid} がありません")))?;
    let vt = stock.vehicle_types();
    let dynm = rail_runcalc::TrainDyn::new(
        &c.consist,
        &rail_runcalc::Stock {
            types: &vt,
            units: &stock.units,
        },
    )
    .map_err(|is| {
        err(
            503,
            is.iter().map(ToString::to_string).collect::<Vec<_>>().join("。"),
        )
    })?;
    let sets = station_sets(net);
    let compat = crate::containers::consist_compat(stock, &c.consist, &dynm);
    let p = train_path(net, &sets, t, &compat)?;
    // 車両限界・軸重（FT-305）：走行計算は電化・軌間だけを見るので、経路の区間ごとに確かめる
    let mut off = 0.0;
    for x in &p.steps {
        if let Some((a, Err(reason))) = net.effective_attrs(x.seg).map(|a| (a.clone(), a.check(&compat))) {
            let mut e = loco_change_error(net, stock, t, &p, off, reason);
            if reason == rail_track::Incompat::Height {
                // 積んだコンテナが高いときは、どの貨車のどのコンテナか（FT-307）
                let at = a.clearance_or_standard();
                if let Some(m) = crate::containers::height_detail(stock, &c.consist, at) {
                    e.message_ja.push_str(&m);
                }
            }
            return Err(e);
        }
        off += seg_len(net, x.seg);
    }
    let path = steps_path(net, &p.steps)?;
    let n = t.stops.len();
    let stops: Vec<rail_runcalc::StopSpec> = (1..n.saturating_sub(1))
        .filter(|&i| t.stops[i].kind.stops())
        .map(|i| rail_runcalc::StopSpec {
            at_m: p.station_s[i],
            dwell_s: 0.0,
        })
        .collect();
    let req = rail_runcalc::RunRequest {
        path,
        stops,
        options: rail_runcalc::RunOptions::default(),
    };
    let r = rail_runcalc::compute_run(&dynm, &req).map_err(|e| match e {
        rail_runcalc::RunError::Incompatible { at_m, reason } => {
            loco_change_error(net, stock, t, &p, at_m, reason)
        }
        e => err(503, format!("列車 {}：{e}", t.number)),
    })?;
    if r.total_ms.is_none() {
        return Err(err(
            503,
            format!(
                "列車 {} は終着駅まで走れません（勾配・牽引力を確かめてください）",
                t.number
            ),
        ));
    }
    check_order(stock, t)?;
    check_limits(net, stock, t, &p, &dynm, &r)?;
    let times: Vec<TimeMs> = p
        .station_s
        .iter()
        .map(|&x| t_at(&r.profile, x).or(r.total_ms).unwrap_or(0))
        .collect();
    let base: Vec<TimeMs> = times.windows(2).map(|w| (w[1] - w[0]).max(0)).collect();
    let mut tr = Train {
        id: t.id,
        number: t.number.clone(),
        kind: String::new(),
        name: None,
        consist: t.consist_id,
        via: Vec::new(),
        stops: t.stops.clone(),
        margins: t.margin.clone(),
        priority: None,
    };
    tr.plan_times(&base, DEFAULT_DWELL_S).map_err(|e| match e {
        rail_timetable::train::TrainError::Pinned(i) => {
            let st = &t.stops[i];
            let (what, at) = if st.kind == StopKind::Terminus {
                ("着", st.arr)
            } else {
                ("発", st.dep)
            };
            err(
                501,
                format!(
                    "列車 {}：{}の{what}を {} にはできません（走行と停車に要る時刻より早い）",
                    t.number,
                    station_name(net, st.station),
                    at.map_or_else(String::new, rail_timetable::time::format_hms)
                ),
            )
        }
        e => err(501, format!("列車 {}：{e}", t.number)),
    })?;
    t.stops = tr.stops;
    Ok(())
}

// ---- 編成の上限（FT-304） ----

/// 換算両数（F06 §4.2）：貨車ごとの空車・積車の換算値の和。機関車は数えない。区分が未設定の貨車は
/// （自重＋積荷）÷ 10 t。
pub fn conversion_of(stock: &StockData, consist_id: i64) -> f64 {
    let Some(c) = stock.consists.get(&consist_id) else {
        return 0.0;
    };
    c.consist
        .slots
        .iter()
        .filter_map(|s| {
            let u = stock.units.get(&s.unit)?;
            let ty = stock.types.get(&u.type_id)?;
            if ty.category != "wagon" {
                return None;
            }
            let containers_loaded = stock.containers.values().any(|x| {
                matches!(x.state.location, freight_world::container::ContainerLocation::OnWagon { wagon, .. } if wagon == u.id)
            });
            let loaded = s.load_t > 0.0
                || containers_loaded
                || stock.wagons.get(&u.id).is_some_and(|w| w.load.is_some());
            Some(match stock.wagon_specs.get(&u.type_id) {
                Some(w) => if loaded { w.conv_loaded } else { w.conv_empty },
                None => (ty.empty_mass_t + s.load_t.max(0.0)) / 10.0,
            })
        })
        .sum()
}

/// 編成の連結順序の規則を調べる（E-TT-507、FT-305）：危険物の隔離・大物車の控車。
/// 重量配分の警告は保存を止めない（編成エディタに出す）。
pub(crate) fn check_order(stock: &StockData, t: &TrainRec) -> ApiResult<()> {
    use freight_world::consist_rules::{check, RuleParams, Severity};
    let Some(c) = t.consist_id.and_then(|id| stock.consists.get(&id)) else {
        return Ok(());
    };
    let errs: Vec<String> = check(&crate::stock::cars_of(stock, &c.consist), &RuleParams::default())
        .into_iter()
        .filter(|x| x.severity == Severity::Error)
        .map(|x| x.message)
        .collect();
    if errs.is_empty() {
        return Ok(());
    }
    let mut e = err(
        507,
        format!(
            "列車 {} の編成「{}」が連結の規則に反しています：{}",
            t.number,
            c.name,
            errs.join("。")
        ),
    );
    e.entity_ids = vec![c.name.clone()];
    Err(e)
}

/// 列車の編成の上限を調べる（E-TT-506）：
/// - 被牽引重量 ≤ 牽引定数（機関車の表を経路の最急勾配で補間、重連は和×0.95）
/// - 換算両数 ≤ 牽引定数 ÷ 10 t（換算1両＝10 t）
/// - 停車する駅ごとに、編成長＋停止余裕 ≤ その番線の有効長
fn check_limits(
    net: &Network,
    stock: &StockData,
    t: &TrainRec,
    p: &TrainPath,
    dynm: &rail_runcalc::TrainDyn,
    r: &rail_runcalc::RunResult,
) -> ApiResult<()> {
    let mut issues: Vec<String> = Vec::new();
    let mut where_: Vec<String> = Vec::new();
    if let Some(limit_t) = dynm.tonnage_limit(r.max_grade_permil) {
        if dynm.hauled_t > limit_t + 1e-6 {
            issues.push(format!(
                "被牽引重量 {:.0} t が牽引定数 {limit_t:.0} t（最急勾配 {:.1}‰）を超えています",
                dynm.hauled_t, r.max_grade_permil
            ));
        }
        let conv = t.consist_id.map_or(0.0, |c| conversion_of(stock, c));
        if conv > limit_t / 10.0 + 1e-6 {
            issues.push(format!(
                "換算両数 {conv:.1} 両が上限 {:.1} 両（牽引定数 {limit_t:.0} t）を超えています",
                limit_t / 10.0
            ));
        }
    }
    // 有効長：停車する駅で、経路が通る駅の線路のうち最も長いもの（番線の指定があればその線路）
    let sets = station_sets(net);
    for s in &t.stops {
        if s.kind == StopKind::Pass {
            continue;
        }
        let cands: Vec<SegmentId> = match s.track {
            Some(x) => vec![SegmentId::new(x)],
            None => {
                let set = sets.get(&s.station);
                p.steps
                    .iter()
                    .map(|x| x.seg)
                    .filter(|g| set.is_some_and(|z| z.contains(g)))
                    .collect()
            }
        };
        if cands.is_empty() {
            continue;
        }
        let eff = crate::station::effective_map(net, &cands)
            .values()
            .copied()
            .fold(0.0, f64::max);
        if let Err(e) = rail_station::check_stop(dynm.length_m, eff) {
            issues.push(format!("{}：{e}", station_name(net, s.station)));
            where_.push(station_name(net, s.station));
        }
    }
    if issues.is_empty() {
        return Ok(());
    }
    let mut e = err(
        506,
        format!(
            "列車 {} の編成が上限を超えています：{}",
            t.number,
            issues.join("。")
        ),
    );
    e.entity_ids = where_;
    Err(e)
}

// ---- 機関車の付替え（FT-306） ----

/// 経路の全区間を走れる機関車の形式（名前）。
pub fn locos_for_path(net: &Network, stock: &StockData, steps: &[Travel]) -> Vec<String> {
    let vt = stock.vehicle_types();
    stock
        .types
        .iter()
        .filter(|(_, d)| d.category == "loco")
        .filter_map(|(id, d)| {
            let c = vt.get(id)?.compat();
            steps
                .iter()
                .all(|x| net.effective_attrs(x.seg).is_some_and(|a| a.check(&c).is_ok()))
                .then(|| d.name.clone())
        })
        .collect()
}

/// 編成が入れない区間に当たったときのエラー：手前の駅で機関車を付け替える案内（E-TT-505）。
fn loco_change_error(
    net: &Network,
    stock: &StockData,
    t: &TrainRec,
    p: &TrainPath,
    at_m: f64,
    reason: rail_track::Incompat,
) -> ApiError {
    let before = t
        .stops
        .iter()
        .zip(&p.station_s)
        .rfind(|(_, s)| **s <= at_m)
        .map(|(st, _)| station_name(net, st.station));
    let mut msg = format!(
        "列車 {}：始発から {:.1} km の所に入れません（{}）。",
        t.number,
        at_m / 1000.0,
        reason.message_ja()
    );
    if matches!(
        reason,
        rail_track::Incompat::Power | rail_track::Incompat::DeadSection
    ) {
        if let Some(b) = &before {
            msg.push_str(&format!("手前の{b}で機関車を付け替えてください。"));
        }
        let ok = locos_for_path(net, stock, &p.steps);
        if ok.is_empty() {
            msg.push_str("全区間を走れる機関車の形式はありません。");
        } else {
            msg.push_str(&format!("全区間を走れる機関車：{}", ok.join("・")));
        }
    }
    let mut e = err(505, msg);
    e.entity_ids = before.into_iter().collect();
    e
}

// ---- 列車の作成・編集 ----

/// 駅ごとの指定（作成・変更のとき）。
#[derive(Debug, Clone, Deserialize)]
pub struct StopEdit {
    pub station: i64,
    /// 'stop'・'pass'・'opstop'（始発・終着は無視）
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub track: Option<i64>,
    #[serde(default)]
    pub min_dwell_s: Option<u32>,
    /// 時刻を固定する（途中駅は発車、終着駅は到着）[ms]。時刻表グリッドで打ち込んだ時刻（T-404）
    #[serde(default)]
    pub pinned_ms: Option<TimeMs>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TrainInput {
    #[serde(default)]
    pub id: Option<i64>,
    pub number: String,
    pub kind_id: i64,
    #[serde(default)]
    pub name: Option<String>,
    pub consist_id: Option<i64>,
    pub line_id: i64,
    #[serde(default)]
    pub reverse: bool,
    pub from_station: i64,
    pub to_station: i64,
    /// 始発駅の発車時刻 [ms]
    pub dep_ms: TimeMs,
    /// 余裕率（None は 5%）
    #[serde(default)]
    pub margin_rate: Option<f64>,
    /// 自動調整で変えない（T-505）
    #[serde(default)]
    pub no_auto: bool,
    /// 途中駅の指定（なければ種別の既定）
    #[serde(default)]
    pub stops: Vec<StopEdit>,
}

/// 列車を作る・直す。時刻は計算し直す。
pub fn save_train(
    d: &mut TimetableData,
    net: &Network,
    stock: &StockData,
    i: &TrainInput,
) -> ApiResult<(String, i64)> {
    let number = i.number.trim().to_string();
    if number.is_empty() || number.chars().count() > 16 {
        return Err(err(501, "列車番号は 1〜16 文字にしてください"));
    }
    if d.trains
        .values()
        .any(|t| t.number == number && Some(t.id) != i.id)
    {
        return Err(err(501, format!("列車番号 {number} はもうあります")));
    }
    let kind = d
        .kinds
        .get(&i.kind_id)
        .ok_or_else(|| err(502, format!("種別 {} がありません", i.kind_id)))?;
    if !(0..48 * rail_timetable::time::HOUR).contains(&i.dep_ms) {
        return Err(err(501, "発車時刻は 0:00〜47:59 にしてください"));
    }
    if let Some(r) = i.margin_rate {
        if !(0.0..=1.0).contains(&r) {
            return Err(err(501, "余裕率は 0〜100% にしてください"));
        }
    }
    let ls = line_stations(net, i.line_id)?;
    let pos = |sid: i64| ls.iter().position(|s| s.id == sid);
    let (a, b) = match (pos(i.from_station), pos(i.to_station)) {
        (Some(a), Some(b)) => (a, b),
        _ => return Err(err(502, "始発駅・終着駅が路線の上にありません")),
    };
    let ok = if i.reverse { a > b } else { a < b };
    if !ok {
        return Err(err(501, "始発駅と終着駅の順が、路線の向きと合いません"));
    }
    let order: Vec<&LineStation> = if i.reverse {
        ls[b..=a].iter().rev().collect()
    } else {
        ls[a..=b].iter().collect()
    };
    let station_ids: Vec<i64> = order.iter().map(|s| s.id).collect();
    let mut tr = Train::new(0, number.clone(), kind.name.clone(), &station_ids);
    tr.apply_pattern(&if kind.default_stop_rule == "ends" {
        rail_timetable::StopPattern::EndsOnly
    } else {
        rail_timetable::StopPattern::All
    });
    for e in &i.stops {
        let Some(s) = tr.stops.iter_mut().find(|s| s.station == e.station) else {
            return Err(err(501, format!("駅 {} はこの列車の駅ではありません", e.station)));
        };
        if let Some(seg) = e.track {
            let valid = order
                .iter()
                .find(|ls| ls.id == e.station)
                .is_some_and(|ls| ls.tracks.iter().any(|(tid, _)| *tid == seg));
            if !valid {
                return Err(err(
                    501,
                    format!(
                        "線路 {seg} は駅「{}」の番線ではありません",
                        station_name(net, e.station)
                    ),
                ));
            }
        }
        if !matches!(s.kind, StopKind::Origin | StopKind::Terminus) {
            if let Some(k) = &e.kind {
                s.kind = match k.as_str() {
                    "stop" => StopKind::Stop,
                    "pass" => StopKind::Pass,
                    "opstop" => StopKind::OperationalStop,
                    _ => return Err(err(501, format!("駅の扱い {k} は正しくありません"))),
                };
            }
        }
        s.track = e.track;
        s.track_pinned = e.track.is_some();
        s.min_dwell_s = e.min_dwell_s;
        if let Some(ms) = e.pinned_ms {
            if !(0..48 * rail_timetable::time::HOUR).contains(&ms) {
                return Err(err(501, "時刻は 0:00〜47:59 にしてください"));
            }
            match s.kind {
                StopKind::Pass => {
                    return Err(err(
                        501,
                        format!("通過駅「{}」の時刻は固定できません", station_name(net, e.station)),
                    ))
                }
                StopKind::Origin => {}
                StopKind::Terminus => {
                    s.time_pinned = true;
                    s.arr = Some(ms);
                }
                _ => {
                    s.time_pinned = true;
                    s.dep = Some(ms);
                }
            }
        }
    }
    tr.stops[0].dep = Some(i.dep_ms);
    let id =
        i.id.unwrap_or_else(|| d.trains.keys().next_back().copied().unwrap_or(0) + 1);
    if i.id.is_some() && !d.trains.contains_key(&id) {
        return Err(err(502, format!("列車 {id} がありません")));
    }
    let mut rec = TrainRec {
        id,
        number: number.clone(),
        kind_id: i.kind_id,
        name: i
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from),
        consist_id: i.consist_id,
        line_id: i.line_id,
        reverse: i.reverse,
        margin: MarginSpec {
            rate: i.margin_rate.unwrap_or(0.05),
            ..MarginSpec::default()
        },
        stops: tr.stops,
        no_auto: i.no_auto,
    };
    schedule(net, stock, &mut rec)?;
    let label = if i.id.is_some() {
        format!("列車 {number} の変更")
    } else {
        format!("列車 {number} の作成")
    };
    d.trains.insert(id, rec);
    Ok((label, id))
}

// ---- 時刻表グリッド（T-404） ----

/// 保存してある列車を、作成・変更の入力に戻す（固定した時刻・番線を保つ）。
pub fn input_of(t: &TrainRec) -> TrainInput {
    let n = t.stops.len();
    TrainInput {
        id: Some(t.id),
        number: t.number.clone(),
        kind_id: t.kind_id,
        name: t.name.clone(),
        consist_id: t.consist_id,
        line_id: t.line_id,
        reverse: t.reverse,
        from_station: t.stops.first().map_or(0, |s| s.station),
        to_station: t.stops.last().map_or(0, |s| s.station),
        dep_ms: t.stops.first().and_then(|s| s.dep).unwrap_or(0),
        margin_rate: Some(t.margin.rate),
        no_auto: t.no_auto,
        stops: t
            .stops
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                let track = s.track.filter(|_| s.track_pinned);
                if i == 0 {
                    return track.map(|seg| StopEdit {
                        station: s.station,
                        kind: None,
                        track: Some(seg),
                        min_dwell_s: None,
                        pinned_ms: None,
                    });
                }
                Some(StopEdit {
                    station: s.station,
                    kind: (i + 1 < n).then(|| kind_code(s.kind).to_string()),
                    track,
                    min_dwell_s: s.min_dwell_s,
                    pinned_ms: if !s.time_pinned {
                        None
                    } else if s.kind == StopKind::Terminus {
                        s.arr
                    } else {
                        s.dep
                    },
                })
            })
            .collect(),
    }
}

/// 時刻表のセルに打ち込んだ値。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellValue {
    /// 時刻（`10:05`・`10:05:30`・`1005`・`100530`・`10.05`）
    Time(TimeMs),
    /// いまの時刻から分でずらす（`+2`・`-1`）
    Shift(TimeMs),
    /// 通過（`ﾚ`・`レ`・`-`・`|`）
    Pass,
    /// 運転停車（`‖`・`=`）
    OpStop,
    /// 停車（`○`・`o`・`停`）。時刻の固定は外す
    Stop,
    /// 空：時刻の固定を外す（計算に戻す）
    Clear,
}

/// セルの文字を読む。読めなければ None。
pub fn parse_cell(text: &str) -> Option<CellValue> {
    use rail_timetable::time::{HOUR, MINUTE, SECOND};
    let t: String = text
        .trim()
        .chars()
        .map(|c| match c {
            '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32).unwrap_or(c),
            '：' => ':',
            '．' => '.',
            '＋' => '+',
            '－' | 'ー' => '-',
            _ => c,
        })
        .collect();
    match t.as_str() {
        "" => return Some(CellValue::Clear),
        "ﾚ" | "レ" | "-" | "|" | "｜" => return Some(CellValue::Pass),
        "‖" | "=" | "＝" | "||" => return Some(CellValue::OpStop),
        "○" | "o" | "O" | "停" => return Some(CellValue::Stop),
        _ => {}
    }
    if let Some(rest) = t.strip_prefix('+').or_else(|| t.strip_prefix('-')) {
        if rest.is_empty() || !rest.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let m: i64 = rest.parse().ok().filter(|m| (1..=600).contains(m))?;
        return Some(CellValue::Shift(if t.starts_with('-') { -m } else { m } * MINUTE));
    }
    let t = t.replace('.', ":");
    if t.contains(':') {
        return rail_timetable::time::parse_hms(&t).map(CellValue::Time);
    }
    if !t.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let (hm, sec) = match t.len() {
        3 | 4 => (t.as_str(), 0),
        5 | 6 => (&t[..t.len() - 2], t[t.len() - 2..].parse::<i64>().ok()?),
        _ => return None,
    };
    let (h, m) = hm.split_at(hm.len() - 2);
    let (h, m): (i64, i64) = (h.parse().ok()?, m.parse().ok()?);
    if !(0..=47).contains(&h) || !(0..60).contains(&m) || !(0..60).contains(&sec) {
        return None;
    }
    Some(CellValue::Time(h * HOUR + m * MINUTE + sec * SECOND))
}

/// 時刻表のセルの編集。
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "field", rename_all = "snake_case")]
pub enum CellEdit {
    Number {
        train: i64,
        value: String,
    },
    Name {
        train: i64,
        value: String,
    },
    /// 種別の名前
    Kind {
        train: i64,
        value: String,
    },
    /// 駅の時刻・扱い
    Stop {
        train: i64,
        station: i64,
        value: String,
    },
}

/// 時刻表のセルを1つ直す（T-404）。時刻は計算し直す。
///
/// - 始発駅の時刻：発車時刻を変える（ほかの駅は計算でついてくる）
/// - 途中駅の時刻：その駅の発車を固定する（停車を延ばす。通過なら停車にする）。早すぎればエラー
/// - 終着駅の時刻：到着を固定する
/// - `ﾚ`・`‖`・`○`：通過・運転停車・停車に変え、固定を外す。空：固定を外す
pub fn edit_cell(
    d: &mut TimetableData,
    net: &Network,
    stock: &StockData,
    e: &CellEdit,
) -> ApiResult<(String, i64)> {
    let tid = match e {
        CellEdit::Number { train, .. }
        | CellEdit::Name { train, .. }
        | CellEdit::Kind { train, .. }
        | CellEdit::Stop { train, .. } => *train,
    };
    let t = d
        .trains
        .get(&tid)
        .ok_or_else(|| err(502, format!("列車 {tid} がありません")))?;
    let mut i = input_of(t);
    let label = match e {
        CellEdit::Number { value, .. } => {
            i.number = value.clone();
            format!("列車 {} の列車番号を {}", t.number, value.trim())
        }
        CellEdit::Name { value, .. } => {
            i.name = Some(value.clone());
            format!("列車 {} の列車名", t.number)
        }
        CellEdit::Kind { value, .. } => {
            let v = value.trim();
            let k = d.kinds.values().find(|k| k.name == v).ok_or_else(|| {
                let names: Vec<&str> = d.kinds.values().map(|k| k.name.as_str()).collect();
                err(501, format!("種別「{v}」はありません（{}）", names.join("・")))
            })?;
            i.kind_id = k.id;
            format!("列車 {} の種別を {}", t.number, k.name)
        }
        CellEdit::Stop { station, value, .. } => {
            let pos = t
                .stops
                .iter()
                .position(|s| s.station == *station)
                .ok_or_else(|| {
                    err(
                        501,
                        format!(
                            "列車 {} は「{}」を通りません",
                            t.number,
                            station_name(net, *station)
                        ),
                    )
                })?;
            let st = &t.stops[pos];
            let name = station_name(net, *station);
            let v = parse_cell(value).ok_or_else(|| {
                err(
                    501,
                    format!(
                        "「{}」は読めません（時刻は 10:05・1005・100530、+2 で2分後、ﾚ は通過、‖ は運転停車）",
                        value.trim()
                    ),
                )
            })?;
            let now = if st.kind == StopKind::Terminus {
                st.arr
            } else {
                st.dep.or(st.arr)
            }
            .unwrap_or(0);
            let v = match v {
                CellValue::Shift(dt) => CellValue::Time(now + dt),
                v => v,
            };
            if pos == 0 {
                match v {
                    CellValue::Time(ms) => i.dep_ms = ms,
                    _ => return Err(err(501, format!("始発駅「{name}」には発車時刻を入れてください"))),
                }
            } else {
                let terminus = pos + 1 == t.stops.len();
                let se = i
                    .stops
                    .iter_mut()
                    .find(|x| x.station == *station)
                    .ok_or_else(|| err(501, format!("駅 {station} はこの列車の駅ではありません")))?;
                match v {
                    CellValue::Time(ms) => {
                        if !terminus && se.kind.as_deref() == Some("pass") {
                            se.kind = Some("stop".into());
                        }
                        se.pinned_ms = Some(ms);
                    }
                    CellValue::Clear => se.pinned_ms = None,
                    CellValue::Pass | CellValue::OpStop | CellValue::Stop if terminus => {
                        return Err(err(501, format!("終着駅「{name}」は通過・運転停車にできません")))
                    }
                    CellValue::Pass => {
                        se.kind = Some("pass".into());
                        se.pinned_ms = None;
                    }
                    CellValue::OpStop => {
                        se.kind = Some("opstop".into());
                        se.pinned_ms = None;
                    }
                    CellValue::Stop => {
                        se.kind = Some("stop".into());
                        se.pinned_ms = None;
                    }
                    CellValue::Shift(_) => {}
                }
            }
            format!("列車 {} の{name}の時刻", t.number)
        }
    };
    save_train(d, net, stock, &i).map(|(_, id)| (label, id))
}

/// 図表で駅の発車をドラッグする（T-406）：その駅の発車を `dep_ms` に固定して停車時間を変え、
/// 後の駅は連動して動く（後の駅に固定した時刻があれば同じだけずらす）。始発駅なら列車全体をずらす。
pub fn drag_stop(
    d: &mut TimetableData,
    net: &Network,
    stock: &StockData,
    train: i64,
    station: i64,
    dep_ms: TimeMs,
) -> ApiResult<(String, i64)> {
    let t = d
        .trains
        .get(&train)
        .ok_or_else(|| err(502, format!("列車 {train} がありません")))?;
    let pos = t
        .stops
        .iter()
        .position(|s| s.station == station)
        .filter(|&i| i + 1 < t.stops.len())
        .ok_or_else(|| {
            err(
                501,
                format!(
                    "列車 {} は「{}」を発車しません",
                    t.number,
                    station_name(net, station)
                ),
            )
        })?;
    let st = &t.stops[pos];
    let now = st.dep.or(st.arr).unwrap_or(0);
    let delta = dep_ms
        .checked_sub(now)
        .ok_or_else(|| err(501, "時刻は 0:00〜47:59 にしてください"))?;
    let name = station_name(net, station);
    let number = t.number.clone();
    if pos == 0 {
        shift_trains(d, &[train], delta)?;
        return Ok((format!("列車 {number} を{}", fmt_delta(delta)), train));
    }
    let pos_of: BTreeMap<i64, usize> = t
        .stops
        .iter()
        .enumerate()
        .map(|(idx, s)| (s.station, idx))
        .collect();
    let mut i = input_of(t);
    for se in &mut i.stops {
        let Some(&at) = pos_of.get(&se.station) else {
            continue;
        };
        if at == pos {
            if se.kind.as_deref() == Some("pass") {
                se.kind = Some("stop".into());
            }
            se.pinned_ms = Some(dep_ms);
        } else if at > pos {
            if let Some(p) = se.pinned_ms.as_mut() {
                *p = p
                    .checked_add(delta)
                    .ok_or_else(|| err(501, "時刻は 0:00〜47:59 にしてください"))?;
            }
        }
    }
    save_train(d, net, stock, &i)?;
    Ok((
        format!("列車 {number} の{name}の発車を{}", fmt_delta(delta)),
        train,
    ))
}

fn fmt_delta(ms: TimeMs) -> String {
    let s = ms.unsigned_abs() / 1000;
    let body = if s % 60 == 0 {
        format!("{} 分", s / 60)
    } else if s >= 60 {
        format!("{} 分 {} 秒", s / 60, s % 60)
    } else {
        format!("{s} 秒")
    };
    format!("{body}{}", if ms < 0 { "早める" } else { "遅らせる" })
}

/// 列車を消す。
pub fn delete_trains(d: &mut TimetableData, ids: &[i64]) -> ApiResult<(String, ())> {
    let unique: BTreeSet<i64> = ids.iter().copied().collect();
    for id in &unique {
        if !d.trains.contains_key(id) {
            return Err(err(502, format!("列車 {id} がありません")));
        }
    }
    for id in &unique {
        d.trains.remove(id);
    }
    Ok((format!("列車 {} 本の削除", unique.len()), ()))
}

/// 列車の時刻をまとめてずらす（平行移動、TT-022 の一部）。
pub fn shift_trains(d: &mut TimetableData, ids: &[i64], delta_ms: TimeMs) -> ApiResult<(String, ())> {
    let unique: BTreeSet<i64> = ids.iter().copied().collect();
    let max_t = 48 * rail_timetable::time::HOUR;
    for id in &unique {
        let t = d
            .trains
            .get(id)
            .ok_or_else(|| err(502, format!("列車 {id} がありません")))?;
        let dep = t.stops.first().and_then(|s| s.dep).unwrap_or(0);
        let shifted = dep.checked_add(delta_ms);
        if !shifted.is_some_and(|x| (0..max_t).contains(&x)) {
            return Err(err(
                501,
                format!("列車 {} の発車時刻が 0:00〜47:59 を外れます", t.number),
            ));
        }
        for s in &t.stops {
            if s.arr.is_some_and(|x| x.checked_add(delta_ms).is_none())
                || s.dep.is_some_and(|x| x.checked_add(delta_ms).is_none())
            {
                return Err(err(501, format!("列車 {} の時刻が範囲を外れます", t.number)));
            }
        }
    }
    for id in &unique {
        if let Some(t) = d.trains.get_mut(id) {
            for s in &mut t.stops {
                s.arr = s.arr.and_then(|x| x.checked_add(delta_ms));
                s.dep = s.dep.and_then(|x| x.checked_add(delta_ms));
            }
        }
    }
    let sign = if delta_ms >= 0 {
        "繰り下げ"
    } else {
        "繰り上げ"
    };
    Ok((
        format!(
            "列車 {} 本を {} 秒{sign}",
            unique.len(),
            delta_ms.unsigned_abs() / 1000
        ),
        (),
    ))
}

// ---- 競合 ----

pub(crate) fn train_dyn(stock: &StockData, t: &TrainRec) -> (rail_track::VehicleCompat, f64) {
    let vt = stock.vehicle_types();
    t.consist_id
        .and_then(|c| stock.consists.get(&c))
        .and_then(|c| {
            rail_runcalc::TrainDyn::new(
                &c.consist,
                &rail_runcalc::Stock {
                    types: &vt,
                    units: &stock.units,
                },
            )
            .ok()
            .map(|x| {
                (
                    crate::containers::consist_compat(stock, &c.consist, &x),
                    x.length_m,
                )
            })
        })
        .unwrap_or_else(|| (rail_track::VehicleCompat::diesel_narrow(), 0.0))
}

/// 列車の占有時間（経路の線路ごと。駅の中は番線、駅間は閉塞区間）。
pub fn occupations(
    net: &Network,
    sets: &BTreeMap<i64, BTreeSet<SegmentId>>,
    stock: &StockData,
    t: &TrainRec,
) -> ApiResult<Vec<Occupation>> {
    occupations_and_limits(net, sets, stock, t, &mut BTreeMap::new()).map(|x| x.0)
}

/// 編成が入れない線路の理由と、その線路の建築限界
#[derive(Clone, Copy)]
struct IncompatAt {
    reason: rail_track::Incompat,
    clearance: rail_track::Clearance,
}

/// 編成と線路ごとの、入れない理由（同じ編成の列車で使い回す）
type LimitCache = BTreeMap<(Option<i64>, SegmentId), Option<IncompatAt>>;

/// はじめに入れなくなる位置（始発からの距離 [m]）と理由・建築限界
type Limit = Option<(f64, IncompatAt)>;

/// 占有時間と、編成が入れない線路があればその理由。列車を作った後に編成・積荷・線路が変わることがある（FT-307）
fn occupations_and_limits(
    net: &Network,
    sets: &BTreeMap<i64, BTreeSet<SegmentId>>,
    stock: &StockData,
    t: &TrainRec,
    cache: &mut LimitCache,
) -> ApiResult<(Vec<Occupation>, Limit)> {
    let (compat, length_m) = train_dyn(stock, t);
    let p = train_path(net, sets, t, &compat)?;
    let mut limit = None;
    let mut at = 0.0;
    for x in &p.steps {
        let bad = cache.entry((t.consist_id, x.seg)).or_insert_with(|| {
            net.effective_attrs(x.seg).and_then(|a| {
                a.check(&compat).err().map(|reason| IncompatAt {
                    reason,
                    clearance: a.clearance_or_standard(),
                })
            })
        });
        if let (None, Some(info)) = (limit, *bad) {
            limit = Some((at, info));
        }
        at += seg_len(net, x.seg);
    }
    let mut pts = Vec::new();
    for (s, st) in p.station_s.iter().zip(&t.stops) {
        let (Some(a), Some(d)) = (st.arr.or(st.dep), st.dep.or(st.arr)) else {
            continue;
        };
        pts.push((*s, a));
        if d > a {
            pts.push((*s, d));
        }
    }
    let in_station: BTreeSet<SegmentId> = sets.values().flatten().copied().collect();
    let mut off = 0.0;
    let mut uses = Vec::new();
    for st in &p.steps {
        let len = seg_len(net, st.seg);
        let station = in_station.contains(&st.seg);
        uses.push(ResourceUse {
            res: if station {
                Resource::Platform(st.seg.raw())
            } else {
                Resource::Block(st.seg.raw())
            },
            enter_m: off,
            exit_m: off + len,
            sight_m: if station { off } else { off - SIGHT_M },
            overlap_m: if station { 0.0 } else { OVERLAP_M },
            setup: if station { Setup::None } else { Setup::Plain },
            down: if station { None } else { Some(st.dir == Dir::AtoB) },
        });
        off += len;
    }
    let occ = blocking_times(
        t.id,
        &Motion { points: pts },
        length_m,
        &uses,
        &BlockingParams::default(),
    );
    Ok((occ, limit))
}

// ---- 画面に返す形 ----

#[derive(Debug, Clone, Serialize)]
pub struct StopView {
    pub station: i64,
    pub station_name: String,
    pub kind: &'static str,
    pub arr: Option<TimeMs>,
    pub dep: Option<TimeMs>,
    pub track: Option<i64>,
    pub min_dwell_s: Option<u32>,
    /// 時刻を固定している（T-404）
    pub pinned: bool,
    /// 番線を指定している
    pub track_pinned: bool,
    /// 図表の位置 [km]（この路線の駅でなければ None）
    pub km: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TrainView {
    pub id: i64,
    pub number: String,
    pub kind_id: i64,
    pub kind_name: String,
    pub color: String,
    pub line_style: String,
    pub name: Option<String>,
    pub consist_id: Option<i64>,
    pub line_id: i64,
    pub reverse: bool,
    pub margin_rate: f64,
    /// 自動調整で変えない
    pub no_auto: bool,
    /// 図表で下り（キロ程が増える向き）
    pub down: bool,
    pub stops: Vec<StopView>,
    /// この路線の図表に描ける
    pub on_line: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Mark {
    /// 'cross'（交換）か 'overtake'（追越し）
    pub kind: &'static str,
    pub station: i64,
    pub km: f64,
    pub t: TimeMs,
    pub trains: [i64; 2],
}

#[derive(Debug, Clone, Serialize)]
pub struct ConflictView {
    pub kind: ConflictKind,
    pub label: &'static str,
    pub trains: [i64; 2],
    pub numbers: [String; 2],
    pub start: TimeMs,
    pub end: TimeMs,
    pub overlap_ms: TimeMs,
    /// 場所（駅名か「駅A–駅B」）
    pub place: String,
    /// 図表の位置 [km]（この路線にあれば）
    pub km_from: Option<f64>,
    pub km_to: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LineView {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiagramView {
    /// 図表を作った順の番号。画面は、表示中より古い番号の結果が遅れて届いても使わない（T-407）
    pub seq: u64,
    pub lines: Vec<LineView>,
    pub line_id: Option<i64>,
    pub stations: Vec<LineStation>,
    pub kinds: Vec<Kind>,
    pub consists: Vec<(i64, String)>,
    pub trains: Vec<TrainView>,
    pub marks: Vec<Mark>,
    pub conflicts: Vec<ConflictView>,
    /// 時刻を計算できなかった列車など
    pub warnings: Vec<String>,
}

fn stay(s: &StopView) -> Option<(TimeMs, TimeMs)> {
    Some((s.arr.or(s.dep)?, s.dep.or(s.arr)?))
}

/// 交換（上下が同じ駅に同時にいる）と追越し（同じ向きで、停車中に後の列車が先に出る）。
fn marks_of(trains: &[TrainView]) -> Vec<Mark> {
    let mut out = Vec::new();
    // 時間帯が重なる2列車だけを比べる（早い順に並べ、相手が後に始まるようになったら打ち切る。T-407）
    let mut spans: Vec<(TimeMs, TimeMs, usize)> = trains
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let from = t.stops.iter().filter_map(|s| stay(s).map(|x| x.0)).min()?;
            let to = t.stops.iter().filter_map(|s| stay(s).map(|x| x.1)).max()?;
            Some((from, to, i))
        })
        .collect();
    spans.sort_unstable();
    for (k, &(_, end, i)) in spans.iter().enumerate() {
        for &(from, _, j) in &spans[k + 1..] {
            if from > end {
                break;
            }
            // 2列車の順は一覧の順（印の列車の並びを変えない）
            let (a, b) = (&trains[i.min(j)], &trains[i.max(j)]);
            for sa in &a.stops {
                let Some(sb) = b.stops.iter().find(|x| x.station == sa.station) else {
                    continue;
                };
                let (Some(km), Some((aa, ad)), Some((ba, bd))) = (sa.km, stay(sa), stay(sb)) else {
                    continue;
                };
                if a.down != b.down {
                    let (s, e) = (aa.max(ba), ad.min(bd));
                    if s <= e {
                        out.push(Mark {
                            kind: "cross",
                            station: sa.station,
                            km,
                            t: s,
                            trains: [a.id, b.id],
                        });
                    }
                } else {
                    // 先に着いた列車が停車中に、後の列車が着いて先に出る
                    let (w, f, wid, fid) = if aa <= ba {
                        ((aa, ad), (ba, bd), a.id, b.id)
                    } else {
                        ((ba, bd), (aa, ad), b.id, a.id)
                    };
                    if w.0 < f.0 && f.1 < w.1 {
                        out.push(Mark {
                            kind: "overtake",
                            station: sa.station,
                            km,
                            t: f.1,
                            trains: [wid, fid],
                        });
                    }
                }
            }
        }
    }
    out.sort_by_key(|m| (m.t, m.station, m.trains));
    out
}

/// 図表を作った回数。書き込みスレッドで作るので、編集と読み直しの順に増える。
static VIEW_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// 運行図表の表示データ。`line_id` が None なら最初の路線。
pub fn diagram(net: &Network, stock: &StockData, d: &TimetableData, line_id: Option<i64>) -> DiagramView {
    let lines: Vec<LineView> = net
        .lines
        .iter()
        .map(|(id, r)| LineView {
            id: *id,
            name: r.name.clone(),
        })
        .collect();
    let line_id = line_id
        .filter(|l| net.lines.contains_key(l))
        .or_else(|| lines.first().map(|l| l.id));
    let stations = line_id
        .and_then(|l| line_stations(net, l).ok())
        .unwrap_or_default();
    let km_of: BTreeMap<i64, f64> = stations.iter().map(|s| (s.id, s.km)).collect();
    let trains: Vec<TrainView> = d
        .trains
        .values()
        .map(|t| {
            let k = d.kinds.get(&t.kind_id);
            let stops: Vec<StopView> = t
                .stops
                .iter()
                .map(|s| StopView {
                    station: s.station,
                    station_name: station_name(net, s.station),
                    kind: kind_code(s.kind),
                    arr: s.arr,
                    dep: s.dep,
                    track: s.track,
                    min_dwell_s: s.min_dwell_s,
                    pinned: s.time_pinned,
                    track_pinned: s.track_pinned,
                    km: km_of.get(&s.station).copied(),
                })
                .collect();
            let on = stops.iter().filter(|s| s.km.is_some()).count() >= 2;
            let kms: Vec<f64> = stops.iter().filter_map(|s| s.km).collect();
            let down = kms.len() < 2 || kms[kms.len() - 1] >= kms[0];
            TrainView {
                id: t.id,
                number: t.number.clone(),
                kind_id: t.kind_id,
                kind_name: k.map(|k| k.name.clone()).unwrap_or_default(),
                color: k.map(|k| k.color.clone()).unwrap_or_else(|| "#444444".into()),
                line_style: k.map(|k| k.line_style.clone()).unwrap_or_else(|| "solid".into()),
                name: t.name.clone(),
                consist_id: t.consist_id,
                line_id: t.line_id,
                reverse: t.reverse,
                margin_rate: t.margin.rate,
                no_auto: t.no_auto,
                down,
                stops,
                on_line: on,
            }
        })
        .collect();
    let on_line: Vec<TrainView> = trains.iter().filter(|t| t.on_line).cloned().collect();
    let marks = marks_of(&on_line);
    // 競合
    let sets = station_sets(net);
    let mut occ = Vec::new();
    let mut warnings = Vec::new();
    let mut cache = LimitCache::new();
    for t in d.trains.values() {
        match occupations_and_limits(net, &sets, stock, t, &mut cache) {
            Ok((o, limit)) => {
                occ.extend(o);
                if let Some((at, info)) = limit {
                    let mut msg = format!(
                        "列車 {}：始発から {:.1} km の所に入れなくなっています（{}）。",
                        t.number,
                        at / 1000.0,
                        info.reason.message_ja()
                    );
                    if info.reason == rail_track::Incompat::Height {
                        if let Some(c) = t.consist_id.and_then(|id| stock.consists.get(&id)) {
                            let h = crate::containers::height_detail(stock, &c.consist, info.clearance);
                            if let Some(m) = h {
                                msg.push_str(&m);
                            }
                        }
                    }
                    msg.push_str("編成・積荷か経路を直してください");
                    warnings.push(msg);
                }
            }
            Err(e) => warnings.push(format!("列車 {}：{}", t.number, e.message_ja)),
        }
    }
    let seg_station: BTreeMap<i64, i64> = sets
        .iter()
        .flat_map(|(st, segs)| segs.iter().map(move |s| (s.raw(), *st)))
        .collect();
    let line_seg_range: BTreeMap<i64, (f64, f64)> = line_id
        .and_then(|l| line_steps(net, l, false).ok())
        .map(|steps| {
            let mut off = 0.0;
            steps
                .iter()
                .map(|t| {
                    let len = seg_len(net, t.seg);
                    let r = (t.seg.raw(), (off / 1000.0, (off + len) / 1000.0));
                    off += len;
                    r
                })
                .collect()
        })
        .unwrap_or_default();
    let station_km_range: BTreeMap<i64, (f64, f64)> = stations
        .iter()
        .map(|s| (s.id, (s.from_m / 1000.0, s.to_m / 1000.0)))
        .collect();
    let number = |id: i64| d.trains.get(&id).map(|t| t.number.clone()).unwrap_or_default();
    let conflicts = detect_conflicts(&occ)
        .into_iter()
        .map(|c| {
            let segs: Vec<i64> = c
                .resources
                .iter()
                .map(|r| match r {
                    Resource::Block(x)
                    | Resource::Platform(x)
                    | Resource::RouteElement(x)
                    | Resource::SingleTrackDir(x)
                    | Resource::Token(x) => *x,
                })
                .collect();
            let ranges: Vec<(f64, f64)> = segs
                .iter()
                .filter_map(|s| {
                    line_seg_range.get(s).copied().or_else(|| {
                        seg_station
                            .get(s)
                            .and_then(|st| station_km_range.get(st).copied())
                    })
                })
                .collect();
            let km_from = ranges.iter().map(|r| r.0).reduce(f64::min);
            let km_to = ranges.iter().map(|r| r.1).reduce(f64::max);
            let place = match segs.iter().find_map(|s| seg_station.get(s)) {
                Some(_) if segs.iter().all(|s| seg_station.contains_key(s)) => {
                    // 駅の中だけ（同じ2列車の番線の競合をまとめると複数の駅になることがある）
                    let mut names: Vec<String> = Vec::new();
                    for st in segs.iter().filter_map(|s| seg_station.get(s)) {
                        let n = station_name(net, *st);
                        if !names.contains(&n) {
                            names.push(n);
                        }
                    }
                    names.join("・")
                }
                _ => {
                    // 駅間：前後の駅
                    let mid = km_from.zip(km_to).map(|(a, b)| (a + b) / 2.0);
                    match mid {
                        Some(m) => {
                            let before = stations.iter().rev().find(|s| s.km <= m).map(|s| s.name.clone());
                            let after = stations.iter().find(|s| s.km >= m).map(|s| s.name.clone());
                            match (before, after) {
                                (Some(a), Some(b)) if a == b => a,
                                (Some(a), Some(b)) => format!("{a}–{b}"),
                                (Some(a), None) | (None, Some(a)) => a,
                                _ => "駅間".into(),
                            }
                        }
                        None => "ほかの路線".into(),
                    }
                }
            };
            ConflictView {
                kind: c.kind,
                label: c.kind.label_ja(),
                trains: [c.first, c.second],
                numbers: [number(c.first), number(c.second)],
                start: c.start,
                end: c.end,
                overlap_ms: c.overlap_ms,
                place,
                km_from,
                km_to,
            }
        })
        .collect();
    DiagramView {
        seq: VIEW_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        lines,
        line_id,
        stations,
        kinds: d.kinds.values().cloned().collect(),
        consists: stock
            .consists
            .iter()
            .map(|(id, c)| (*id, c.name.clone()))
            .collect(),
        trains,
        marks,
        conflicts,
        warnings,
    }
}

// ---- 書き込みスレッド ----

/// 書き込みスレッドで読み込み、`f` で変えて1つの元に戻せる操作にし、図表を返す。
pub fn edit(
    w: &crate::Writer,
    line_id: Option<i64>,
    f: impl FnOnce(&mut TimetableData, &Network, &StockData) -> ApiResult<String> + Send + 'static,
) -> ApiResult<DiagramView> {
    w.call(move |st| {
        let t0 = std::time::Instant::now();
        let s = st.store.as_mut().ok_or_else(crate::writer::no_project)?;
        let net = crate::network::load(s.conn())?;
        let stock = crate::stock::load(s.conn())?;
        let old = load(s.conn())?;
        let mut new = old.clone();
        let label = f(&mut new, &net, &stock)?;
        let e = changes(label, &old, &new);
        if !e.changes.is_empty() {
            st.history.execute(s, Box::new(e))?;
        }
        let v = diagram(&net, &stock, &new, line_id);
        let ms = t0.elapsed().as_millis();
        if ms > SYNC_TARGET_MS {
            tracing::warn!(
                ms,
                trains = new.trains.len(),
                "ダイヤの編集が目標の時間を超えました"
            );
        }
        Ok(v)
    })?
}

/// 編集から図表・時刻表の表示の更新までの目標 [ms]（DES-06 §10.3、T-407）
pub const SYNC_TARGET_MS: u128 = 100;

pub fn view(w: &crate::Writer, line_id: Option<i64>) -> ApiResult<DiagramView> {
    w.call(move |st| {
        let s = st.store.as_ref().ok_or_else(crate::writer::no_project)?;
        let net = crate::network::load(s.conn())?;
        let stock = crate::stock::load(s.conn())?;
        Ok(diagram(&net, &stock, &load(s.conn())?, line_id))
    })?
}

#[derive(Debug, Clone, Deserialize)]
pub struct SaveInput {
    #[serde(default)]
    pub view_line: Option<i64>,
    pub train: TrainInput,
}

#[derive(Debug, Clone, Deserialize)]
pub struct IdsInput {
    #[serde(default)]
    pub view_line: Option<i64>,
    pub ids: Vec<i64>,
    #[serde(default)]
    pub delta_ms: TimeMs,
}

pub fn run_save(w: &crate::Writer, i: SaveInput) -> ApiResult<DiagramView> {
    edit(w, i.view_line, move |d, n, s| {
        save_train(d, n, s, &i.train).map(|x| x.0)
    })
}

#[derive(Debug, Clone, Deserialize)]
pub struct CellInput {
    #[serde(default)]
    pub view_line: Option<i64>,
    pub edit: CellEdit,
}

pub fn run_cell(w: &crate::Writer, i: CellInput) -> ApiResult<DiagramView> {
    edit(w, i.view_line, move |d, n, s| {
        edit_cell(d, n, s, &i.edit).map(|x| x.0)
    })
}

#[derive(Debug, Clone, Deserialize)]
pub struct DragInput {
    #[serde(default)]
    pub view_line: Option<i64>,
    pub train: i64,
    pub station: i64,
    pub dep_ms: TimeMs,
}

pub fn run_drag(w: &crate::Writer, i: DragInput) -> ApiResult<DiagramView> {
    edit(w, i.view_line, move |d, n, s| {
        drag_stop(d, n, s, i.train, i.station, i.dep_ms).map(|x| x.0)
    })
}

pub fn run_delete(w: &crate::Writer, i: IdsInput) -> ApiResult<DiagramView> {
    edit(w, i.view_line, move |d, _, _| {
        delete_trains(d, &i.ids).map(|x| x.0)
    })
}

pub fn run_shift(w: &crate::Writer, i: IdsInput) -> ApiResult<DiagramView> {
    edit(w, i.view_line, move |d, _, _| {
        shift_trains(d, &i.ids, i.delta_ms).map(|x| x.0)
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(crate) mod tests {
    use super::*;
    use crate::adjust::AdjustSettings;
    use crate::stock_presets::add_samples;
    use crate::template::tests::{add_station, line_with_station};
    use crate::template::{apply, ApplyTemplateInput};
    use rail_core::command::History;
    use rail_timetable::parse_hms;

    /// 単線 9 km：A（0〜600 m）・B（3.7〜5.3 km、単線行違い）・C（8.4〜9 km）
    pub(crate) fn single_line() -> (Network, [i64; 3]) {
        let (mut n, b) = line_with_station(9000.0, 1, 3700.0, 5300.0);
        apply(
            &mut n,
            &ApplyTemplateInput {
                station: b,
                template: "passing".into(),
            },
        )
        .unwrap();
        let a = add_station(&mut n, "A駅", -50.0, 600.0);
        let c = add_station(&mut n, "C駅", 8400.0, 9050.0);
        n.stations.get_mut(&b).unwrap().name = "B駅".into();
        (n, [a, b, c])
    }

    fn setup() -> (Network, [i64; 3], StockData, TimetableData, i64, i64) {
        let (n, st) = single_line();
        let mut s = StockData::default();
        add_samples(&mut s).unwrap();
        let cid = *s.consists.keys().next().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let store = crate::netmodel::tests::store(&dir);
        let d = load(store.conn()).unwrap();
        let line = *n.lines.keys().next().unwrap();
        (n, st, s, d, cid, line)
    }

    fn input(number: &str, line: i64, reverse: bool, from: i64, to: i64, dep: &str, cid: i64) -> TrainInput {
        TrainInput {
            id: None,
            number: number.into(),
            kind_id: 3,
            name: None,
            consist_id: Some(cid),
            line_id: line,
            reverse,
            from_station: from,
            to_station: to,
            dep_ms: parse_hms(dep).unwrap(),
            margin_rate: None,
            no_auto: false,
            stops: vec![],
        }
    }

    /// 図表で駅の発車をドラッグする（T-406）：停車を延ばし、後の固定も連動する
    #[test]
    fn drag_stop_extends_dwell_and_moves_later() {
        let (n, [a, b, c], s, mut d, cid, line) = setup();
        let mut i = input("8091", line, false, a, c, "10:00:00", cid);
        i.kind_id = 5;
        let (_, id) = save_train(&mut d, &n, &s, &i).unwrap();
        let at = |d: &TimetableData, st: i64| {
            d.trains[&id]
                .stops
                .iter()
                .find(|x| x.station == st)
                .unwrap()
                .clone()
        };
        let (b_dep, c_arr) = (at(&d, b).dep.unwrap(), at(&d, c).arr.unwrap());
        // 終着の到着を固定しておく
        edit_cell(
            &mut d,
            &n,
            &s,
            &CellEdit::Stop {
                train: id,
                station: c,
                value: rail_timetable::format_hms(c_arr + 60_000),
            },
        )
        .unwrap();
        // B駅の発車を 90 秒遅らせる → 停車が延び、終着の固定も 90 秒ずれる
        let (label, _) = drag_stop(&mut d, &n, &s, id, b, b_dep + 90_000).unwrap();
        assert_eq!(label, "列車 8091 のB駅の発車を1 分 30 秒遅らせる");
        assert_eq!(
            (at(&d, b).dep, at(&d, b).time_pinned),
            (Some(b_dep + 90_000), true)
        );
        assert_eq!(at(&d, c).arr, Some(c_arr + 150_000));
        // 着より前には縮められない
        let b_arr = at(&d, b).arr.unwrap();
        let e = drag_stop(&mut d, &n, &s, id, b, b_arr - 15_000).unwrap_err();
        assert_eq!(e.code, "E-TT-501");
        // 始発駅は列車全体をずらす
        let (label, _) = drag_stop(&mut d, &n, &s, id, a, parse_hms("09:59:00").unwrap()).unwrap();
        assert_eq!(label, "列車 8091 を1 分早める");
        assert_eq!(at(&d, b).dep, Some(b_dep + 30_000));
        // 終着駅は発車しない
        assert!(drag_stop(&mut d, &n, &s, id, c, c_arr).is_err());
        // 極端な値でもオーバーフローでパニックせず E-TT-501
        assert_eq!(
            drag_stop(&mut d, &n, &s, id, b, i64::MIN).unwrap_err().code,
            "E-TT-501"
        );
        assert_eq!(
            drag_stop(&mut d, &n, &s, id, b, i64::MAX).unwrap_err().code,
            "E-TT-501"
        );
        // 始発駅に番線固定があっても、途中駅のドラッグ先がズレず番線固定も保つ
        let a_track = line_stations(&n, line).unwrap()[0].tracks[0].0;
        let mut with_origin_track = input_of(&d.trains[&id]);
        with_origin_track.stops.insert(
            0,
            StopEdit {
                station: a,
                kind: None,
                track: Some(a_track),
                min_dwell_s: None,
                pinned_ms: None,
            },
        );
        save_train(&mut d, &n, &s, &with_origin_track).unwrap();
        let b_before = at(&d, b).dep.unwrap();
        let c_before = at(&d, c).arr.unwrap();
        drag_stop(&mut d, &n, &s, id, b, b_before + 60_000).unwrap();
        assert_eq!(at(&d, b).dep, Some(b_before + 60_000));
        assert_eq!(at(&d, c).arr, Some(c_before + 60_000));
        assert_eq!((at(&d, a).track, at(&d, a).track_pinned), (Some(a_track), true));
    }

    #[test]
    fn parse_cell_formats() {
        use CellValue::*;
        let hm = |h: i64, m: i64, sec: i64| Time(h * 3_600_000 + m * 60_000 + sec * 1000);
        assert_eq!(parse_cell("10:05"), Some(hm(10, 5, 0)));
        assert_eq!(parse_cell(" 10:05:30 "), Some(hm(10, 5, 30)));
        assert_eq!(parse_cell("1005"), Some(hm(10, 5, 0)));
        assert_eq!(parse_cell("905"), Some(hm(9, 5, 0)));
        assert_eq!(parse_cell("100530"), Some(hm(10, 5, 30)));
        assert_eq!(parse_cell("10.05"), Some(hm(10, 5, 0)));
        assert_eq!(parse_cell("１０：０５"), Some(hm(10, 5, 0)));
        assert_eq!(parse_cell("2530"), Some(hm(25, 30, 0)));
        assert_eq!(parse_cell("+2"), Some(Shift(120_000)));
        assert_eq!(parse_cell("-1"), Some(Shift(-60_000)));
        for (t, v) in [
            ("ﾚ", Pass),
            ("レ", Pass),
            ("-", Pass),
            ("‖", OpStop),
            ("=", OpStop),
            ("○", Stop),
            ("", Clear),
        ] {
            assert_eq!(parse_cell(t), Some(v), "{t}");
        }
        for bad in [
            "1060", "4800", "12", "10:5x", "abc", "+0", "++2", "-+2", "+10:05", "10:+05", "1234567",
        ] {
            assert_eq!(parse_cell(bad), None, "{bad}");
        }
    }

    /// 時刻表グリッドのセルの編集（T-404）：キーボードで打ち込んだ値で時刻・扱いを直す
    #[test]
    fn grid_cell_edits() {
        let (n, [a, b, c], s, mut d, cid, line) = setup();
        let mut i = input("8091", line, false, a, c, "10:00:00", cid);
        i.kind_id = 5; // 普通（全駅停車）
        let (_, id) = save_train(&mut d, &n, &s, &i).unwrap();
        // 保存した列車を入力に戻して保存し直すと同じ
        let before = d.trains[&id].clone();
        save_train(&mut d, &n, &s, &input_of(&before)).unwrap();
        assert_eq!(d.trains[&id], before);
        let at = |d: &TimetableData, st: i64| {
            d.trains[&id]
                .stops
                .iter()
                .find(|x| x.station == st)
                .unwrap()
                .clone()
        };
        let cell = |d: &mut TimetableData, st: i64, v: &str| {
            edit_cell(
                d,
                &n,
                &s,
                &CellEdit::Stop {
                    train: id,
                    station: st,
                    value: v.into(),
                },
            )
        };
        // 始発の発車
        cell(&mut d, a, "1010").unwrap();
        assert_eq!(at(&d, a).dep, parse_hms("10:10:00"));
        let (b_dep, c_arr) = (at(&d, b).dep.unwrap(), at(&d, c).arr.unwrap());
        // 途中駅を2分遅らせると固定になり、終着も2分遅れる
        cell(&mut d, b, "+2").unwrap();
        assert!(at(&d, b).time_pinned);
        assert_eq!(at(&d, b).dep, Some(b_dep + 120_000));
        assert_eq!(at(&d, c).arr, Some(c_arr + 120_000));
        // 着より早い発車はエラー
        let e = cell(&mut d, b, "10:05").unwrap_err();
        assert_eq!(e.code, "E-TT-501");
        assert!(
            e.message_ja.contains("の発を 10:05:00 にはできません"),
            "{}",
            e.message_ja
        );
        // 空で固定を外すと計算に戻る
        cell(&mut d, b, "").unwrap();
        assert_eq!((at(&d, b).time_pinned, at(&d, b).dep), (false, Some(b_dep)));
        // 通過にすると時刻は通過時刻だけ、時刻を入れると停車に戻って固定
        cell(&mut d, b, "ﾚ").unwrap();
        assert_eq!((at(&d, b).kind, at(&d, b).arr), (StopKind::Pass, None));
        let t = rail_timetable::format_hms(b_dep + 300_000);
        cell(&mut d, b, &t).unwrap();
        assert_eq!(
            (at(&d, b).kind, at(&d, b).dep),
            (StopKind::Stop, Some(b_dep + 300_000))
        );
        cell(&mut d, b, "‖").unwrap();
        assert_eq!(at(&d, b).kind, StopKind::OperationalStop);
        // 終着の到着の固定、終着・始発の扱いは変えられない
        let late = at(&d, c).arr.unwrap() + 180_000;
        cell(&mut d, c, &rail_timetable::format_hms(late)).unwrap();
        assert_eq!(at(&d, c).arr, Some(late));
        assert!(cell(&mut d, c, "ﾚ").unwrap_err().message_ja.contains("終着駅"));
        assert!(cell(&mut d, a, "ﾚ").unwrap_err().message_ja.contains("始発駅"));
        assert!(cell(&mut d, a, "x1")
            .unwrap_err()
            .message_ja
            .contains("読めません"));
        // 始発の発車を変えても、固定した到着は保つ
        cell(&mut d, a, "+1").unwrap();
        assert_eq!(at(&d, c).arr, Some(late));
        // 列車番号・列車名・種別
        save_train(&mut d, &n, &s, &input("8093", line, false, a, b, "12:00:00", cid)).unwrap();
        let e = edit_cell(
            &mut d,
            &n,
            &s,
            &CellEdit::Number {
                train: id,
                value: "8093".into(),
            },
        )
        .unwrap_err();
        assert!(e.message_ja.contains("もうあります"));
        edit_cell(
            &mut d,
            &n,
            &s,
            &CellEdit::Number {
                train: id,
                value: "9091".into(),
            },
        )
        .unwrap();
        edit_cell(
            &mut d,
            &n,
            &s,
            &CellEdit::Name {
                train: id,
                value: "石油".into(),
            },
        )
        .unwrap();
        let kname = d.kinds[&3].name.clone();
        edit_cell(
            &mut d,
            &n,
            &s,
            &CellEdit::Kind {
                train: id,
                value: kname,
            },
        )
        .unwrap();
        let t = &d.trains[&id];
        assert_eq!(
            (t.number.as_str(), t.name.as_deref(), t.kind_id),
            ("9091", Some("石油"), 3)
        );
        let e = edit_cell(
            &mut d,
            &n,
            &s,
            &CellEdit::Kind {
                train: id,
                value: "特急".into(),
            },
        )
        .unwrap_err();
        assert!(e.message_ja.contains("種別「特急」はありません"));
        // 始発駅の番線固定があっても、セル編集で消えない
        let a_track = line_stations(&n, line).unwrap()[0].tracks[0].0;
        let mut with_origin_track = input_of(&d.trains[&id]);
        with_origin_track.stops.insert(
            0,
            StopEdit {
                station: a,
                kind: None,
                track: Some(a_track),
                min_dwell_s: None,
                pinned_ms: None,
            },
        );
        save_train(&mut d, &n, &s, &with_origin_track).unwrap();
        assert_eq!((at(&d, a).track, at(&d, a).track_pinned), (Some(a_track), true));
        cell(&mut d, b, "‖").unwrap();
        assert_eq!((at(&d, a).track, at(&d, a).track_pinned), (Some(a_track), true));
    }

    #[test]
    fn stations_on_line_and_schedule() {
        let (n, [a, b, c], s, mut d, cid, line) = setup();
        let ls = line_stations(&n, line).unwrap();
        assert_eq!(ls.iter().map(|x| x.id).collect::<Vec<_>>(), vec![a, b, c]);
        assert!((ls[1].km - 4.5).abs() < 0.2, "{:?}", ls[1]);
        // 種別「専用貨物」は始終着だけ停車：B は通過
        let (_, id) = save_train(&mut d, &n, &s, &input("8091", line, false, a, c, "10:00:00", cid)).unwrap();
        let t = &d.trains[&id];
        assert_eq!(
            t.stops.iter().map(|x| x.kind).collect::<Vec<_>>(),
            vec![StopKind::Origin, StopKind::Pass, StopKind::Terminus]
        );
        let arr = t.stops[2].arr.unwrap();
        assert!(
            arr > parse_hms("10:05:00").unwrap() && arr < parse_hms("10:20:00").unwrap(),
            "{arr}"
        );
        // 15 秒単位
        assert_eq!(arr % 15_000, 0);
        assert_eq!(t.stops[1].arr, None);
        // B に停車させると到着が遅くなる（停車 30 秒＋加減速）
        let mut i = input("8091", line, false, a, c, "10:00:00", cid);
        i.id = Some(id);
        i.stops = vec![StopEdit {
            station: b,
            kind: Some("stop".into()),
            track: None,
            min_dwell_s: None,
            pinned_ms: None,
        }];
        save_train(&mut d, &n, &s, &i).unwrap();
        let t = d.trains[&id].clone();
        assert_eq!(t.stops[1].dep.unwrap() - t.stops[1].arr.unwrap(), 30_000);
        assert!(t.stops[2].arr.unwrap() > arr + 30_000);
        // 余裕率 0 なら早く着く
        i.margin_rate = Some(0.0);
        save_train(&mut d, &n, &s, &i).unwrap();
        assert!(d.trains[&id].stops[2].arr.unwrap() < t.stops[2].arr.unwrap());
    }

    #[test]
    fn input_errors() {
        let (n, [a, _b, c], s, mut d, cid, line) = setup();
        save_train(&mut d, &n, &s, &input("1", line, false, a, c, "10:00", cid)).unwrap();
        let dup = save_train(&mut d, &n, &s, &input("1", line, false, a, c, "11:00", cid)).unwrap_err();
        assert_eq!(dup.code, "E-TT-501");
        // 向きと駅の順が合わない
        assert_eq!(
            save_train(&mut d, &n, &s, &input("2", line, true, a, c, "10:00", cid))
                .unwrap_err()
                .code,
            "E-TT-501"
        );
        // 編成がない
        let mut i = input("3", line, false, a, c, "10:00", cid);
        i.consist_id = None;
        assert_eq!(save_train(&mut d, &n, &s, &i).unwrap_err().code, "E-TT-503");
        assert_eq!(
            save_train(&mut d, &n, &s, &input(" ", line, false, a, c, "10:00", cid))
                .unwrap_err()
                .code,
            "E-TT-501"
        );
        assert_eq!(delete_trains(&mut d, &[99]).unwrap_err().code, "E-TT-502");
        let id = *d.trains.keys().next().unwrap();
        assert_eq!(
            shift_trains(&mut d, &[id], -11 * 3_600_000).unwrap_err().code,
            "E-TT-501"
        );
        // 極端なシフト量でもパニックせず E-TT-501
        assert_eq!(
            shift_trains(&mut d, &[id], i64::MIN).unwrap_err().code,
            "E-TT-501"
        );
        // 他駅の線路を番線に指定すると E-TT-501
        let ls = line_stations(&n, line).unwrap();
        let c_track = ls[2].tracks[0].0;
        let mut bad_track = input("4", line, false, a, c, "12:00", cid);
        bad_track.stops = vec![StopEdit {
            station: _b,
            kind: Some("stop".into()),
            track: Some(c_track),
            min_dwell_s: None,
            pinned_ms: None,
        }];
        assert_eq!(
            save_train(&mut d, &n, &s, &bad_track).unwrap_err().code,
            "E-TT-501"
        );
        // 重複 ID でも 1 回だけシフト・削除される
        let before = d.trains[&id].stops[0].dep.unwrap();
        let (lbl, ()) = shift_trains(&mut d, &[id, id], 60_000).unwrap();
        assert!(lbl.contains("1 本"), "{lbl}");
        assert_eq!(d.trains[&id].stops[0].dep.unwrap(), before + 60_000);
        let (dlbl, ()) = delete_trains(&mut d, &[id, id]).unwrap();
        assert!(dlbl.contains("1 本"), "{dlbl}");
        assert!(d.trains.is_empty());
    }

    #[test]
    fn crossing_conflict_and_resolution() {
        let (n, [a, b, c], s, mut d, cid, line) = setup();
        // 下り A→C と上り C→A：どちらも B を通過すると駅間で対向競合
        save_train(&mut d, &n, &s, &input("8091", line, false, a, c, "10:00:00", cid)).unwrap();
        let (_, up) = save_train(&mut d, &n, &s, &input("8092", line, true, c, a, "10:02:00", cid)).unwrap();
        let v = diagram(&n, &s, &d, Some(line));
        assert!(v.warnings.is_empty(), "{:?}", v.warnings);
        assert!(!v.conflicts.is_empty());
        assert!(
            v.conflicts.iter().any(|c| c.kind == ConflictKind::Opposing),
            "{:?}",
            v.conflicts
        );
        assert_eq!(v.trains.iter().filter(|t| t.on_line).count(), 2);
        assert!(v.trains.iter().find(|t| t.id == up).map(|t| !t.down).unwrap());
        // 上りを早めて B の副本線に運転停車させ、下りを待ってから出す → 交換の印、競合なし
        let loop_track = {
            let set: BTreeSet<SegmentId> = crate::station::station_segments(&n, &n.stations[&b])
                .into_iter()
                .collect();
            let main: BTreeSet<SegmentId> = line_steps(&n, line, false)
                .unwrap()
                .iter()
                .map(|t| t.seg)
                .collect();
            set.iter().find(|x| !main.contains(x)).unwrap().raw()
        };
        let mut i = input("8092", line, true, c, a, "09:55:00", cid);
        i.id = Some(up);
        i.stops = vec![StopEdit {
            station: b,
            kind: Some("opstop".into()),
            track: Some(loop_track),
            min_dwell_s: Some(600),
            pinned_ms: None,
        }];
        save_train(&mut d, &n, &s, &i).unwrap();
        let v = diagram(&n, &s, &d, Some(line));
        assert!(
            v.conflicts.is_empty(),
            "{:?}\n{:?}",
            v.conflicts,
            d.trains.values().map(|t| &t.stops).collect::<Vec<_>>()
        );
        assert!(
            v.marks.iter().any(|m| m.kind == "cross" && m.station == b),
            "{:?}",
            v.marks
        );
        // 下りも同時に B の副本線へ入れると、副本線の番線競合にキロ程の範囲が付く
        let down_id = d.trains.values().find(|t| t.number == "8091").unwrap().id;
        let mut j = input("8091", line, false, a, c, "10:00:00", cid);
        j.id = Some(down_id);
        j.stops = vec![StopEdit {
            station: b,
            kind: Some("opstop".into()),
            track: Some(loop_track),
            min_dwell_s: Some(60),
            pinned_ms: None,
        }];
        save_train(&mut d, &n, &s, &j).unwrap();
        let v2 = diagram(&n, &s, &d, Some(line));
        let pc = v2
            .conflicts
            .iter()
            .find(|c| c.kind == ConflictKind::Platform)
            .unwrap();
        assert_eq!(pc.place, "B駅");
        assert!(pc.km_from.is_some() && pc.km_to.is_some(), "{pc:?}");
    }

    #[test]
    fn overtaking_mark_and_following_conflict() {
        let (n, [a, b, c], s, mut d, cid, line) = setup();
        // 同じ向きに 1 分間隔：駅間1閉塞なので続行競合
        save_train(&mut d, &n, &s, &input("1", line, false, a, c, "10:00:00", cid)).unwrap();
        let (_, second) =
            save_train(&mut d, &n, &s, &input("2", line, false, a, c, "10:01:00", cid)).unwrap();
        let v = diagram(&n, &s, &d, Some(line));
        assert!(
            v.conflicts.iter().any(|c| c.kind == ConflictKind::Following),
            "{:?}",
            v.conflicts
        );
        // 30 分ずらすと競合なし
        shift_trains(&mut d, &[second], 30 * 60_000).unwrap();
        assert!(diagram(&n, &s, &d, Some(line)).conflicts.is_empty());
        // 追越しの印（表示用の判定）
        let mk = |id, down, arr, dep, kind| TrainView {
            id,
            number: id.to_string(),
            kind_id: 1,
            kind_name: String::new(),
            color: String::new(),
            line_style: String::new(),
            name: None,
            consist_id: None,
            line_id: line,
            reverse: false,
            margin_rate: 0.05,
            no_auto: false,
            down,
            stops: vec![StopView {
                station: b,
                station_name: String::new(),
                kind,
                arr,
                dep,
                track: None,
                min_dwell_s: None,
                pinned: false,
                track_pinned: false,
                km: Some(4.5),
            }],
            on_line: true,
        };
        let m = marks_of(&[
            mk(1, true, Some(100), Some(500), "stop"),
            mk(2, true, None, Some(300), "pass"),
        ]);
        assert_eq!(m.len(), 1);
        assert_eq!((m[0].kind, m[0].trains), ("overtake", [1, 2]));
        let m = marks_of(&[
            mk(1, true, Some(100), Some(500), "stop"),
            mk(2, false, Some(200), Some(300), "stop"),
        ]);
        assert_eq!(m[0].kind, "cross");
    }

    /// 自動調整（T-503）：上下の列車が B 駅を通過して対向競合 → 下りが B 駅の副本線で待って解消
    #[test]
    fn auto_adjust_resolves_crossing() {
        let (n, [a, b, c], s, mut d, cid, line) = setup();
        save_train(&mut d, &n, &s, &input("8091", line, false, a, c, "10:00:00", cid)).unwrap();
        save_train(&mut d, &n, &s, &input("8092", line, true, c, a, "10:02:00", cid)).unwrap();
        assert!(!diagram(&n, &s, &d, Some(line)).conflicts.is_empty());
        let before = d.clone();
        let (label, r) = adjust(&mut d, &n, None, line, &AdjustSettings::default()).unwrap();
        assert!(r.solved, "{r:?}");
        assert!(r.changed >= 1, "{label}");
        assert!(
            r.steps[0].contains("B駅–C駅") || r.steps[0].contains("A駅–B駅"),
            "{:?}",
            r.steps
        );
        let v = diagram(&n, &s, &d, Some(line));
        let between: Vec<_> = v
            .conflicts
            .iter()
            .filter(|c| c.kind != ConflictKind::Platform)
            .collect();
        assert!(
            between.is_empty(),
            "{between:?}\n{:?}",
            d.trains.values().map(|t| &t.stops).collect::<Vec<_>>()
        );
        // 待った列車は B 駅で運転停車し、本線でない番線に入る
        let waited = d
            .trains
            .values()
            .find(|t| t.stops[1].kind == StopKind::OperationalStop)
            .unwrap();
        let main: BTreeSet<SegmentId> = line_steps(&n, line, false)
            .unwrap()
            .iter()
            .map(|x| x.seg)
            .collect();
        assert!(!main.contains(&SegmentId::new(waited.stops[1].track.unwrap())));
        assert!(
            v.marks.iter().any(|m| m.kind == "cross" && m.station == b),
            "{:?}",
            v.marks
        );
        // 競合がなければ何も変えない
        let mut d2 = d.clone();
        let (_, r2) = adjust(&mut d2, &n, None, line, &AdjustSettings::default()).unwrap();
        assert_eq!(r2.changed, 0);
        assert_eq!(d2, d);
        assert_ne!(before, d);
        // 途中駅がもともと停車（Stop）の列車でも交換延長時に副本線へ入る
        let mut d3 = TimetableData {
            kinds: d.kinds.clone(),
            trains: BTreeMap::new(),
        };
        let mut stop_down = input("8091", line, false, a, c, "10:00:00", cid);
        stop_down.stops = vec![StopEdit {
            station: b,
            kind: Some("stop".into()),
            track: None,
            min_dwell_s: Some(30),
            pinned_ms: None,
        }];
        save_train(&mut d3, &n, &s, &stop_down).unwrap();
        save_train(&mut d3, &n, &s, &input("8092", line, true, c, a, "10:02:00", cid)).unwrap();
        let (_, r3) = adjust(&mut d3, &n, None, line, &AdjustSettings::default()).unwrap();
        assert!(r3.solved, "{r3:?}");
        let v3 = diagram(&n, &s, &d3, Some(line));
        assert!(v3.conflicts.is_empty(), "{:?}", v3.conflicts);
        // 両列車を時刻固定して解けない場合、原因に内部 ID でなく列車番号が出る
        let mut d4 = before.clone();
        for t in d4.trains.values_mut() {
            t.stops[0].time_pinned = true;
        }
        let (_, r4) = adjust(&mut d4, &n, None, line, &AdjustSettings::default()).unwrap();
        assert!(!r4.solved);
        let text = format!(
            "{}{:?}",
            r4.reason.unwrap(),
            r4.diagnosis.unwrap().conflicts[0].causes
        );
        assert!(
            text.contains("8091") && text.contains("8092") && !text.contains('#'),
            "{text}"
        );
    }

    /// 編成の上限（FT-304）：牽引定数・換算両数・有効長を超える編成の列車はエラー
    #[test]
    fn consist_limits_are_errors() {
        use crate::stock::{add_units, save_consist, AddUnitsInput, ConsistInput};
        let (n, [a, _b, c], mut s, mut d, _, line) = setup();
        let ty = |s: &StockData, p: &str| *s.types.iter().find(|(_, t)| t.name.starts_with(p)).unwrap().0;
        let (dd, koki, ef) = (ty(&s, "DD-A"), ty(&s, "コキA"), ty(&s, "EF-A"));
        let make = |s: &mut StockData, name: &str, loco: i64, wagons: u32, load: f64, start: u32| {
            let l = add_units(
                s,
                AddUnitsInput {
                    type_id: loco,
                    prefix: format!("{name}L"),
                    start,
                    count: 1,
                },
            )
            .unwrap()
            .1;
            let w = add_units(
                s,
                AddUnitsInput {
                    type_id: koki,
                    prefix: format!("{name}W"),
                    start,
                    count: wagons,
                },
            )
            .unwrap()
            .1;
            let mut slots = vec![rail_runcalc::Slot::new(l[0])];
            slots.extend(w.iter().map(|u| rail_runcalc::Slot {
                load_t: load,
                ..rail_runcalc::Slot::new(*u)
            }));
            save_consist(
                s,
                ConsistInput {
                    id: None,
                    name: name.into(),
                    slots,
                },
            )
            .unwrap()
            .1
        };
        // DD-A（0‰ で 1,100 t）に 20 t 積みのコキ 23 両：被牽引 約 900 t は収まるが、換算 5.0 × 23 ＝ 115 両 ＞ 110 両
        let c1 = make(&mut s, "換算", dd, 23, 20.0, 1);
        assert!((conversion_of(&s, c1) - 115.0).abs() < 1e-9);
        let e = save_train(&mut d, &n, &s, &input("1", line, false, a, c, "10:00", c1)).unwrap_err();
        assert_eq!(e.code, "E-TT-506");
        assert!(
            e.message_ja.contains("換算両数 115.0 両") && !e.message_ja.contains("被牽引重量"),
            "{}",
            e.message_ja
        );
        // 40 t 積みの 20 両は被牽引重量が牽引定数を超える
        let c2 = make(&mut s, "重量", dd, 20, 40.0, 1);
        let e = save_train(&mut d, &n, &s, &input("2", line, false, a, c, "10:00", c2)).unwrap_err();
        assert!(e.message_ja.contains("牽引定数 1100 t"), "{}", e.message_ja);
        // EF-A ＋ 空のコキ 35 両は約 730 m：A駅（600 m）の有効長を超える
        let c3 = make(&mut s, "長大", ef, 35, 0.0, 1);
        let e = save_train(&mut d, &n, &s, &input("3", line, false, a, c, "10:00", c3)).unwrap_err();
        assert!(e.message_ja.contains("A駅：編成長"), "{}", e.message_ja);
        assert!(e.entity_ids.contains(&"A駅".to_string()));
        // 10 両なら収まる
        let c4 = make(&mut s, "普通", ef, 10, 20.0, 1);
        save_train(&mut d, &n, &s, &input("4", line, false, a, c, "10:00", c4)).unwrap();
    }

    /// 連結順序の規則（FT-305）：機関車の隣の引火性液体・控車のない大物車の編成はエラー
    #[test]
    fn consist_order_rules_are_errors() {
        use crate::stock::{add_units, save_consist, AddUnitsInput, ConsistInput};
        let (n, [a, _b, c], mut s, mut d, _, line) = setup();
        let ty = |s: &StockData, p: &str| *s.types.iter().find(|(_, t)| t.name.starts_with(p)).unwrap().0;
        let (ef, koki, taki, shiki) = (ty(&s, "EF-A"), ty(&s, "コキA"), ty(&s, "タキA"), ty(&s, "シキA"));
        let one = |s: &mut StockData, t: i64, p: &str| {
            add_units(
                s,
                AddUnitsInput {
                    type_id: t,
                    prefix: format!("規則{p}"),
                    start: 1,
                    count: 1,
                },
            )
            .unwrap()
            .1[0]
        };
        let (l, k1, k2, tk, sk) = (
            one(&mut s, ef, "L"),
            one(&mut s, koki, "K1"),
            one(&mut s, koki, "K2"),
            one(&mut s, taki, "T"),
            one(&mut s, shiki, "S"),
        );
        s.wagons.entry(tk).or_default().load = Some(freight_world::wagon::CargoLoad {
            product: "crude_oil".into(),
            tonnes: 30.0,
        });
        let consist = |s: &mut StockData, id: Option<i64>, name: &str, units: &[i64]| {
            save_consist(
                s,
                ConsistInput {
                    id,
                    name: name.into(),
                    slots: units.iter().map(|&u| rail_runcalc::Slot::new(u)).collect(),
                },
            )
            .unwrap()
            .1
        };
        let bad = consist(&mut s, None, "隔離なし", &[l, tk, k1]);
        let e = save_train(&mut d, &n, &s, &input("1", line, false, a, c, "10:00", bad)).unwrap_err();
        assert_eq!(e.code, "E-TT-507");
        assert!(
            e.message_ja.contains("2 両目の危険物（区分 3）"),
            "{}",
            e.message_ja
        );
        assert_eq!(e.entity_ids, vec!["隔離なし"]);
        // 編成エディタにも違反の両が出る
        let v = crate::stock::view_of(&s);
        let cv = v.consists.iter().find(|x| x.id == bad).unwrap();
        assert!(cv.slots[1].violation && !cv.slots[2].violation);
        assert_eq!(cv.slots[1].hazmat.as_deref(), Some("3"));
        // 1両はさめば走れる
        let ok = consist(&mut s, Some(bad), "隔離あり", &[l, k1, tk]);
        save_train(&mut d, &n, &s, &input("2", line, false, a, c, "10:00", ok)).unwrap();
        // 大物車は前後に控車がいる
        let bad = consist(&mut s, Some(ok), "控車なし", &[l, k2, sk]);
        let e = save_train(&mut d, &n, &s, &input("3", line, false, a, c, "11:00", bad)).unwrap_err();
        assert!(e.message_ja.contains("控車"), "{}", e.message_ja);
        // 既存列車の編成を後から規則違反へ変えた場合、自動調整（stock 付き）でも E-TT-507 になる
        let e = adjust(&mut d, &n, Some(&s), line, &AdjustSettings::default()).unwrap_err();
        assert_eq!(e.code, "E-TT-507");
        // コンテナ車に区分 3 と他区分（8）の危険物コンテナが混載されても区分 3 を優先して隔離違反を検出
        let tank_ct = s.container_types.values().find(|t| t.spec.hazmat_ok).unwrap().id;
        let c_ids = crate::containers::add_containers(&mut s, tank_ct, "HZ-", 1, 2)
            .unwrap()
            .1;
        s.containers.get_mut(&c_ids[0]).unwrap().state.load = Some(freight_world::wagon::CargoLoad {
            product: "chem_liquid".into(),
            tonnes: 5.0,
        });
        s.containers.get_mut(&c_ids[1]).unwrap().state.load = Some(freight_world::wagon::CargoLoad {
            product: "crude_oil".into(),
            tonnes: 5.0,
        });
        for (slot, &cid) in c_ids.iter().enumerate() {
            s.containers.get_mut(&cid).unwrap().state.location =
                freight_world::container::ContainerLocation::OnWagon {
                    wagon: k1,
                    slot,
                    start_m: slot as f64 * 6.5,
                };
        }
        let mixed = consist(&mut s, Some(bad), "危険物混載コキ", &[l, k1, k2]);
        let cars = crate::stock::cars_of(&s, &s.consists[&mixed].consist);
        assert_eq!(cars[1].hazmat.as_deref(), Some("3"));
    }

    /// 許容軸重の低い区間に入れない編成はエラー（付替えの案内はしない、FT-305）
    #[test]
    fn axle_load_route_is_error() {
        let (mut n, [a, b, c], s, mut d, cid, line) = setup();
        let steps = line_steps(&n, line, false).unwrap();
        let mut off = 0.0;
        for st in &steps {
            let len = seg_len(&n, st.seg);
            if off > 6000.0 {
                let mut at = n.graph.segment(st.seg).unwrap().attrs.clone();
                at.max_axle_load_t = Some(5.0);
                n.graph.set_attrs(st.seg, at).unwrap();
            }
            off += len;
        }
        save_train(&mut d, &n, &s, &input("1", line, false, a, b, "10:00:00", cid)).unwrap();
        let e = save_train(&mut d, &n, &s, &input("2", line, false, a, c, "11:00:00", cid)).unwrap_err();
        assert_eq!(e.code, "E-TT-505");
        assert!(
            e.message_ja.contains("軸重が許容軸重を超えます"),
            "{}",
            e.message_ja
        );
        assert!(!e.message_ja.contains("付け替え"), "{}", e.message_ja);
    }

    /// 背高 40ft を積んだ編成は、限界の低い（狭小の）区間を通る経路を作れない（FT-307、TC-FPRT-011・AC-F18-5）
    #[test]
    fn high_cube_cannot_pass_low_clearance() {
        use crate::containers::{act, add_containers, ContainerAction};
        use crate::stock::{add_units, save_consist, AddUnitsInput, ConsistInput};
        let (n0, [a, b, c], mut s, mut d, _, line) = setup();
        let cat = freight_world::catalog::Catalog::builtin().unwrap();
        let ty = |s: &StockData, p: &str| *s.types.iter().find(|(_, t)| t.name.starts_with(p)).unwrap().0;
        let (ef, low) = (ty(&s, "EF-A"), ty(&s, "コキB"));
        let unit = |s: &mut StockData, type_id: i64, prefix: &str| {
            let i = AddUnitsInput {
                type_id,
                prefix: prefix.into(),
                start: 9,
                count: 1,
            };
            add_units(s, i).unwrap().1[0]
        };
        let (l, w) = (unit(&mut s, ef, "EF-A "), unit(&mut s, low, "コキB "));
        let cid = save_consist(
            &mut s,
            ConsistInput {
                id: None,
                name: "海上".into(),
                slots: vec![rail_runcalc::Slot::new(l), rail_runcalc::Slot::new(w)],
            },
        )
        .unwrap()
        .1;
        let add = |s: &mut StockData, name: &str| {
            let t = s
                .container_types
                .values()
                .find(|t| t.name.starts_with(name))
                .unwrap()
                .id;
            add_containers(s, t, &format!("{name}-"), 1, 1).unwrap().1
        };
        let (m40, hc) = (add(&mut s, "MB"), add(&mut s, "MC"));
        // 6 km より先を狭小（高さ 3.90 m）にする
        let mut n = n0.clone();
        let mut off = 0.0;
        for st in line_steps(&n, line, false).unwrap() {
            let len = seg_len(&n, st.seg);
            if off > 6000.0 {
                let mut at = n.graph.segment(st.seg).unwrap().attrs.clone();
                at.clearance = Some(rail_track::Clearance::Reduced);
                n.graph.set_attrs(st.seg, at).unwrap();
            }
            off += len;
        }
        // 空の低床車・普通の 40ft は通れる
        save_train(&mut d, &n, &s, &input("1", line, false, a, c, "10:00:00", cid)).unwrap();
        let empty = s.clone();
        act(&mut s, &cat, &m40, &ContainerAction::Stow { wagon: w }).unwrap();
        save_train(&mut d, &n, &s, &input("2", line, false, a, c, "11:00:00", cid)).unwrap();
        // 背高は、手前の駅までは行けるが、狭小の区間を通る列車は作れない
        s = empty;
        act(&mut s, &cat, &hc, &ContainerAction::Stow { wagon: w }).unwrap();
        save_train(&mut d, &n, &s, &input("3", line, false, a, b, "12:00:00", cid)).unwrap();
        let e = save_train(&mut d, &n, &s, &input("4", line, false, a, c, "13:00:00", cid)).unwrap_err();
        assert_eq!(e.code, "E-TT-505");
        for x in [
            "高さが建築限界を超えます",
            "コキB 9 に積んだ 40ft 背高 コンテナ MC-0001",
            "3.94 m",
            "狭小",
        ] {
            assert!(e.message_ja.contains(x), "{x}：{}", e.message_ja);
        }
        assert!(!e.message_ja.contains("付け替え"));
        // 標準の限界の線路なら通れる
        save_train(&mut d, &n0, &s, &input("4", line, false, a, c, "13:00:00", cid)).unwrap();
        // 作った後に背高を積んだ・線路の限界が変わった列車は、図表の注意に出る
        let warn = |n: &Network| {
            let mut v = diagram(n, &s, &d, Some(line)).warnings;
            v.retain(|x| x.contains("高さが建築限界を超えます"));
            v.iter()
                .map(|x| x.split('：').next().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(warn(&n), ["列車 1", "列車 2", "列車 4"]);
        assert!(warn(&n0).is_empty());
        // 走行計算も、入れない線路として出す
        let run = |n: &Network| {
            let i = serde_json::from_value(serde_json::json!({"consist_id": cid, "line_id": line})).unwrap();
            crate::runpath::compute(&s, n, &i).unwrap().restrictions
        };
        assert!(run(&n).iter().any(|r| r.message.contains("高さ")));
        assert!(run(&n0).is_empty());
        let v = crate::stock::view_of(&s);
        let cv = v.consists.iter().find(|x| x.id == cid).unwrap();
        assert_eq!(cv.clearance, Some("標準以上だけ"));
    }

    /// 番線指定のある列車でも、終着駅の先の狭小区間で弾かれず、狭小通過時は E-TT-505・図表警告と競合検出を保つ
    #[test]
    fn high_cube_with_track_assignment_reports_height_and_keeps_before_tunnel() {
        use crate::containers::{act, add_containers, ContainerAction};
        use crate::stock::{add_units, save_consist, AddUnitsInput, ConsistInput};
        let (n0, [a, b, c], mut s, mut d, base_cid, line) = setup();
        let cat = freight_world::catalog::Catalog::builtin().unwrap();
        let ty = |s: &StockData, p: &str| *s.types.iter().find(|(_, t)| t.name.starts_with(p)).unwrap().0;
        let (ef, low) = (ty(&s, "EF-A"), ty(&s, "コキB"));
        let unit = |s: &mut StockData, type_id: i64, prefix: &str| {
            let i = AddUnitsInput {
                type_id,
                prefix: prefix.into(),
                start: 9,
                count: 1,
            };
            add_units(s, i).unwrap().1[0]
        };
        let (l, w) = (unit(&mut s, ef, "EF-A "), unit(&mut s, low, "コキB "));
        let cid = save_consist(
            &mut s,
            ConsistInput {
                id: None,
                name: "海上番線".into(),
                slots: vec![rail_runcalc::Slot::new(l), rail_runcalc::Slot::new(w)],
            },
        )
        .unwrap()
        .1;
        let hc_type = s
            .container_types
            .values()
            .find(|t| t.name.starts_with("MC"))
            .unwrap()
            .id;
        let hc = add_containers(&mut s, hc_type, "MC-", 1, 1).unwrap().1;
        act(&mut s, &cat, &hc, &ContainerAction::Stow { wagon: w }).unwrap();
        // B駅の副本線を特定する
        let main_segs: BTreeSet<i64> = line_steps(&n0, line, false)
            .unwrap()
            .iter()
            .map(|t| t.seg.raw())
            .collect();
        let b_siding = line_stations(&n0, line)
            .unwrap()
            .into_iter()
            .find(|st| st.id == b)
            .unwrap()
            .tracks
            .into_iter()
            .find(|(seg, _)| !main_segs.contains(seg))
            .unwrap()
            .0;
        // 6 km より先（B〜C の間から先）を狭小にする
        let mut n = n0.clone();
        let mut off = 0.0;
        for st in line_steps(&n, line, false).unwrap() {
            let len = seg_len(&n, st.seg);
            if off > 6000.0 {
                let mut at = n.graph.segment(st.seg).unwrap().attrs.clone();
                at.clearance = Some(rail_track::Clearance::Reduced);
                n.graph.set_attrs(st.seg, at).unwrap();
            }
            off += len;
        }
        let b_stop = StopEdit {
            station: b,
            kind: Some("stop".into()),
            track: Some(b_siding),
            min_dwell_s: None,
            pinned_ms: None,
        };
        // 1. 終着駅 B に副本線を指定した A→B の列車は、B より先の狭小区間に影響されず作れる
        let mut to_b = input("101", line, false, a, b, "10:00:00", cid);
        to_b.stops = vec![b_stop.clone()];
        save_train(&mut d, &n, &s, &to_b).unwrap();
        // 2. B に副本線を指定した A→C の列車は E-STN-407 ではなく E-TT-505 と詳細理由で拒否される
        let mut to_c = input("102", line, false, a, c, "11:00:00", cid);
        to_c.stops = vec![b_stop];
        let e = save_train(&mut d, &n, &s, &to_c).unwrap_err();
        assert_eq!(e.code, "E-TT-505");
        assert!(
            e.message_ja.contains("高さが建築限界を超えます"),
            "{}",
            e.message_ja
        );
        assert!(
            e.message_ja
                .contains("コキB 9 に積んだ 40ft 背高 コンテナ MC-0001"),
            "{}",
            e.message_ja
        );
        // 3. 標準路線で B 副本線指定の A→C 列車と同時刻の列車を作った後に狭小化しても、
        //    図表の警告に高さ詳細が出て、競合検出（占有時間）も欠落しない
        save_train(&mut d, &n0, &s, &to_c).unwrap();
        let same_time = input("103", line, false, a, c, "11:00:00", base_cid);
        save_train(&mut d, &n0, &s, &same_time).unwrap();
        let v = diagram(&n, &s, &d, Some(line));
        let has_height_warn = v.warnings.iter().any(|w| {
            let is_102 = w.starts_with("列車 102：");
            is_102 && w.contains("高さが建築限界を超えます") && w.contains("MC-0001")
        });
        assert!(has_height_warn, "{:?}", v.warnings);
        let has_conflict = v
            .conflicts
            .iter()
            .any(|c| c.numbers.iter().any(|num| num == "102"));
        assert!(has_conflict, "{:?}", v.conflicts);
    }

    /// 非電化区間に直流電気機関車の列車は入れない。手前の駅での付替えと、走れる形式を案内する（FT-306）
    #[test]
    fn electric_loco_cannot_enter_non_electrified() {
        let (mut n, [a, b, c], s, mut d, cid, line) = setup();
        let steps = line_steps(&n, line, false).unwrap();
        let mut off = 0.0;
        for st in &steps {
            let len = seg_len(&n, st.seg);
            if off > 6000.0 {
                let mut at = n.graph.segment(st.seg).unwrap().attrs.clone();
                at.electrification = rail_track::Electrification::None;
                n.graph.set_attrs(st.seg, at).unwrap();
            }
            off += len;
        }
        // A→B は走れる
        save_train(&mut d, &n, &s, &input("1", line, false, a, b, "10:00:00", cid)).unwrap();
        // A→C は非電化区間で止まる
        let e = save_train(&mut d, &n, &s, &input("2", line, false, a, c, "11:00:00", cid)).unwrap_err();
        assert_eq!(e.code, "E-TT-505");
        assert!(
            e.message_ja.contains("B駅で機関車を付け替えて"),
            "{}",
            e.message_ja
        );
        assert!(e.message_ja.contains("DD-A形"), "{}", e.message_ja);
        assert!(!e.message_ja.contains("EF-A形"), "{}", e.message_ja);
        assert_eq!(e.entity_ids, vec!["B駅"]);
        // 狭小トンネル（実効建築限界）に入れない背高機関車は全区間候補から外れる
        let mut s2 = s.clone();
        s2.types
            .values_mut()
            .find(|t| t.name.starts_with("DD-A"))
            .unwrap()
            .height_m = 4.0;
        let first_seg = steps[0].seg;
        n.structures.insert(
            first_seg,
            vec![(
                1,
                rail_geo::structure::StructureSpan {
                    kind: rail_geo::structure::StructureKind::Tunnel,
                    from_m: 0.0,
                    to_m: 50.0,
                    manual: true,
                },
            )],
        );
        assert!(!locos_for_path(&n, &s2, &steps)
            .iter()
            .any(|x| x.starts_with("DD-A")));
    }

    #[test]
    fn persists_and_undoes() {
        let (n, [a, _b, c], s, _, cid, line) = setup();
        let dir = tempfile::tempdir().unwrap();
        let mut store = crate::netmodel::tests::store(&dir);
        let mut h: History<rail_store::Store> = History::default();
        let old = load(store.conn()).unwrap();
        assert_eq!(old.kinds.len(), 7);
        let mut d = old.clone();
        let (_, id) = save_train(&mut d, &n, &s, &input("8091", line, false, a, c, "10:00:00", cid)).unwrap();
        h.execute(&mut store, Box::new(changes("x", &old, &d))).unwrap();
        let back = load(store.conn()).unwrap();
        assert_eq!(back, d);
        let mut d2 = back.clone();
        delete_trains(&mut d2, &[id]).unwrap();
        h.execute(&mut store, Box::new(changes("y", &back, &d2))).unwrap();
        assert!(load(store.conn()).unwrap().trains.is_empty());
        h.undo(&mut store).unwrap();
        assert_eq!(load(store.conn()).unwrap(), d);
    }

    /// 書き込みスレッドに、単線 9 km と `count` 本の列車のプロジェクトを用意する（T-407 の計測用）
    fn big_writer(dir: &tempfile::TempDir, count: i64) -> (crate::Writer, Vec<i64>, [i64; 3], i64) {
        let (n, st, s, mut d, cid, line) = setup();
        let [a, _, c] = st;
        let mut i = input("1", line, false, a, c, "00:10:00", cid);
        i.kind_id = 5;
        let (_, down) = save_train(&mut d, &n, &s, &i).unwrap();
        let mut i = input("2", line, true, c, a, "00:12:00", cid);
        i.kind_id = 5;
        let (_, up) = save_train(&mut d, &n, &s, &i).unwrap();
        let base = [d.trains[&down].clone(), d.trains[&up].clone()];
        let step = 23 * rail_timetable::time::HOUR / count.max(1);
        for k in 2..count {
            let mut t = base[(k % 2) as usize].clone();
            t.id = k + 100;
            t.number = format!("{}", k + 1);
            let dt = step * k / 1000 * 1000;
            for x in &mut t.stops {
                x.arr = x.arr.map(|v| v + dt);
                x.dep = x.dep.map(|v| v + dt);
            }
            d.trains.insert(t.id, t);
        }
        let ids: Vec<i64> = d.trains.keys().copied().collect();
        let w = crate::Writer::spawn().unwrap();
        w.new_project(dir.path().join("big.krf"), "同期".into(), Some(1))
            .unwrap();
        w.call(move |ws| {
            let store = ws.store.as_mut().unwrap();
            let e = rail_store::edit::RowEdit::new(
                "線路",
                crate::netmodel::diff(
                    &crate::netmodel::to_rows(&Network::default()),
                    &crate::netmodel::to_rows(&n),
                ),
            );
            ws.history.execute(store, Box::new(e)).unwrap();
            let e = crate::stock::changes("車両", &StockData::default(), &s);
            ws.history.execute(store, Box::new(e)).unwrap();
            let old = load(store.conn()).unwrap();
            ws.history
                .execute(store, Box::new(changes("列車", &old, &d)))
                .unwrap();
        })
        .unwrap();
        (w, ids, st, line)
    }

    /// 1本の編集の結果に、図表と時刻表のもと（着発・交換の印・競合）がそろって入り、元に戻しても
    /// 同じ道で読み直せる。番号は新しいほど大きい（T-407）
    #[test]
    fn one_edit_updates_the_shared_view() {
        let dir = tempfile::tempdir().unwrap();
        let (w, ids, [a, ..], line) = big_writer(&dir, 40);
        let id = ids[20];
        let v0 = view(&w, Some(line)).unwrap();
        let dep = |v: &DiagramView| {
            v.trains.iter().find(|t| t.id == id).unwrap().stops[0]
                .dep
                .unwrap()
        };
        // 図表の側の編集（平行移動）
        let v1 = run_shift(
            &w,
            IdsInput {
                view_line: Some(line),
                ids: vec![id],
                delta_ms: 15_000,
            },
        )
        .unwrap();
        assert_eq!(dep(&v1), dep(&v0) + 15_000);
        // 時刻表の側の編集
        let v2 = run_cell(
            &w,
            CellInput {
                view_line: Some(line),
                edit: CellEdit::Stop {
                    train: id,
                    station: a,
                    value: "+1".into(),
                },
            },
        )
        .unwrap();
        assert_eq!(dep(&v2), dep(&v1) + 60_000);
        assert!(v0.seq < v1.seq && v1.seq < v2.seq);
        // ほかの列車は変わらず、読み直した図表は編集の結果と同じ
        let same = |x: &DiagramView, y: &DiagramView| {
            let j = |v: &DiagramView| {
                let mut j = serde_json::to_value(v).unwrap();
                j["seq"] = 0.into();
                j
            };
            assert_eq!(j(x), j(y));
        };
        same(&view(&w, Some(line)).unwrap(), &v2);
        w.undo().unwrap();
        same(&view(&w, Some(line)).unwrap(), &v1);
        w.undo().unwrap();
        same(&view(&w, Some(line)).unwrap(), &v0);
    }

    /// 印の探し方（時間帯で絞る）は、すべての組を比べたときと同じ結果（T-407）
    #[test]
    fn marks_match_exhaustive_search() {
        let dir = tempfile::tempdir().unwrap();
        let (w, _, _, line) = big_writer(&dir, 300);
        let mut v = view(&w, Some(line)).unwrap();
        // 中間駅で長く止まる列車をまぜて、交換・追越しを増やす
        for (k, t) in v.trains.iter_mut().enumerate() {
            if k % 3 == 0 {
                let add = 60_000 * (k as i64 % 20);
                t.stops[1].dep = t.stops[1].dep.map(|x| x + add);
                t.stops[2].arr = t.stops[2].arr.map(|x| x + add);
            }
        }
        let mut all: Vec<Mark> = Vec::new();
        for i in 0..v.trains.len() {
            for j in i + 1..v.trains.len() {
                all.extend(marks_of(&[v.trains[i].clone(), v.trains[j].clone()]));
            }
        }
        all.sort_by_key(|m| (m.t, m.station, m.trains));
        let got = marks_of(&v.trains);
        let key = |m: &Mark| (m.kind, m.station, m.t, m.trains);
        assert!(got.iter().any(|m| m.kind == "cross") && got.iter().any(|m| m.kind == "overtake"));
        assert_eq!(
            got.iter().map(key).collect::<Vec<_>>(),
            all.iter().map(key).collect::<Vec<_>>()
        );
    }

    /// 1本の編集にかかる時間を測る（T-407 の目標 100 ms の、画面を除いた分）。
    /// `cargo test --release -p app-service-freight --lib sync_time -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn sync_time() {
        for count in [100, 300, 1000] {
            let dir = tempfile::tempdir().unwrap();
            let (w, ids, _, line) = big_writer(&dir, count);
            let id = ids[ids.len() / 2];
            let mut ms: Vec<f64> = (0..15)
                .map(|k| {
                    let t0 = std::time::Instant::now();
                    let v = run_shift(
                        &w,
                        IdsInput {
                            view_line: Some(line),
                            ids: vec![id],
                            delta_ms: if k % 2 == 0 { 15_000 } else { -15_000 },
                        },
                    )
                    .unwrap();
                    serde_json::to_string(&v).unwrap();
                    t0.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            ms.sort_by(f64::total_cmp);
            println!("{count} 本：中央値 {:.1} ms、最大 {:.1} ms", ms[7], ms[14]);
            assert!(ms[7] < SYNC_TARGET_MS as f64);
        }
    }

    /// 時刻表と図表の同期の E2E（`e2e/sync.mjs`）で開くプロジェクト（列車 300 本）を作る。
    /// `E2E_SYNC_OUT=apps/freight/e2e/fixtures/e2e-sync.krf cargo test -p app-service-freight make_sync_fixture -- --ignored`
    #[test]
    #[ignore]
    fn make_sync_fixture() {
        let Some(out) = std::env::var_os("E2E_SYNC_OUT") else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let (w, ids, ..) = big_writer(&dir, 300);
        assert_eq!(ids.len(), 300);
        w.save().unwrap();
        w.close_project().unwrap();
        std::fs::copy(dir.path().join("big.krf"), out).unwrap();
    }

    fn adjust(
        d: &mut TimetableData,
        n: &Network,
        s: Option<&StockData>,
        line: i64,
        set: &AdjustSettings,
    ) -> ApiResult<(String, crate::adjust::AdjustReport)> {
        crate::adjust::adjust_line(d, n, s, line, set, &rail_opt::HighsSolver)
    }

    /// 全体最適化でも画面の競合がなくなり、設定（T-505）で結果が変わる
    #[test]
    fn global_adjust_and_settings() {
        use crate::adjust::Method;
        let (n, [a, b, c], s, mut d, cid, line) = setup();
        let (_, down) =
            save_train(&mut d, &n, &s, &input("8091", line, false, a, c, "10:00:00", cid)).unwrap();
        let (_, up) = save_train(&mut d, &n, &s, &input("8092", line, true, c, a, "10:02:00", cid)).unwrap();
        let set = AdjustSettings {
            method: Method::Global,
            ..AdjustSettings::default()
        };
        let run = |d: &TimetableData, set: &AdjustSettings| {
            let mut x = d.clone();
            let r = adjust(&mut x, &n, Some(&s), line, set).unwrap().1;
            (x, r)
        };
        let end = |d: &TimetableData, id: i64| d.trains[&id].stops.last().unwrap().arr.unwrap();
        let (x, r) = run(&d, &set);
        assert!(r.solved && r.global && r.optimal, "{r:?}");
        assert!(r.steps[0].contains("遅れる"), "{:?}", r.steps);
        assert!(diagram(&n, &s, &x, Some(line)).conflicts.is_empty());
        let (y, rl) = run(&d, &AdjustSettings::default());
        assert!(rl.solved && !rl.global);
        assert!(r.j.unwrap() <= rl.j.unwrap());
        // 自動調整で変えない列車（no_auto）は動かず、もう片方が待つ
        for keep in [down, up] {
            let mut z = d.clone();
            z.trains.get_mut(&keep).unwrap().no_auto = true;
            let (q, r) = run(&z, &set);
            assert!(r.solved);
            assert_eq!(q.trains[&keep], z.trains[&keep]);
            assert!(end(&q, down + up - keep) > end(&d, down + up - keep));
        }
        // 運転停車の禁止：始発の繰下げだけ。それも禁止なら解けず、何も変えない
        let mut no_stop = AdjustSettings {
            allow_new_stops: false,
            ..set.clone()
        };
        let (q, r) = run(&d, &no_stop);
        assert!(r.solved);
        assert!(q.trains.values().all(|t| t.stops[1].kind == StopKind::Pass));
        no_stop.allow_origin_delay = false;
        let (q, r) = run(&d, &no_stop);
        assert!(!r.solved && q == d);
        assert!(r.reason.unwrap().contains("作れません"));
        // 番線の変更の禁止・番線の固定：B 駅で本線どうしになるので交換できない
        let keep_track = AdjustSettings {
            allow_track_change: false,
            ..AdjustSettings::default()
        };
        let (q, r) = run(&d, &keep_track);
        assert!(r.solved && r.global, "{r:?}");
        assert!(q.trains.values().all(|t| t.stops[1].track.is_none()));
        assert!(diagram(&n, &s, &q, Some(line)).conflicts.is_empty());
        assert!(r.j.unwrap() > rl.j.unwrap());
        // 待機の上限が短すぎれば解けない
        let short = AdjustSettings {
            max_wait_s: 30,
            ..AdjustSettings::default()
        };
        assert!(!run(&d, &short).1.solved);
        for bad in [
            AdjustSettings {
                time_limit_s: 1.0,
                ..AdjustSettings::default()
            },
            AdjustSettings {
                max_wait_s: -1,
                ..AdjustSettings::default()
            },
        ] {
            assert_eq!(
                adjust(&mut d.clone(), &n, None, line, &bad).unwrap_err().code,
                "E-TT-501"
            );
        }
        let _ = (b, y);
    }

    /// 解けない競合の原因と対策（T-507、DES-06 §8 例題5）
    #[test]
    fn unsolvable_adjust_explains_causes_and_fixes() {
        use crate::adjust::Method;
        let (n, [a, b, c], s, mut d, cid, line) = setup();
        let (_, down) =
            save_train(&mut d, &n, &s, &input("401", line, false, a, b, "10:00:00", cid)).unwrap();
        let (_, up) = save_train(&mut d, &n, &s, &input("402", line, true, b, a, "10:02:00", cid)).unwrap();
        for id in [down, up] {
            d.trains.get_mut(&id).unwrap().stops[0].time_pinned = true;
        }
        for method in [Method::Auto, Method::Local, Method::Global] {
            let set = AdjustSettings {
                method,
                ..AdjustSettings::default()
            };
            let mut x = d.clone();
            let r = adjust(&mut x, &n, Some(&s), line, &set).unwrap().1;
            assert!(!r.solved && x == d);
            let g = r.diagnosis.unwrap();
            assert!(g.note.is_none(), "{:?}", g.note);
            assert_eq!(g.conflicts.len(), 1);
            let q = &g.conflicts[0];
            assert_eq!(q.place, "A駅–B駅 間（単線）");
            assert_eq!(
                q.trains.iter().map(|t| t.number.as_str()).collect::<Vec<_>>(),
                ["401", "402"]
            );
            assert!(q.minimal);
            assert_eq!(
                q.causes,
                [
                    "列車 401 の時刻の固定（A駅 10:00:00 発）",
                    "列車 402 の時刻の固定（B駅 10:02:00 発）",
                    "A駅–B駅 間は単線で、途中に交換できる所がない"
                ]
            );
            let f = &q.fixes[0];
            assert_eq!(f.text, "列車 402 の時刻の固定を外す");
            assert!(
                f.effect.starts_with("列車 402 がB駅を 10:0") && f.effect.contains("遅れ"),
                "{}",
                f.effect
            );
            assert!(!f.builds && f.solves_all == Some(true));
            assert_eq!(q.fixes[1].text, "列車 401 の時刻の固定を外す");
            assert!(q.fixes[1].j > f.j);
            let double = q
                .fixes
                .iter()
                .find(|f| f.text == "A駅–B駅 間を複線にする")
                .unwrap();
            assert!(double.builds && double.j == 0.0 && double.effect == "遅れる列車はありません");
            assert!(q
                .fixes
                .iter()
                .any(|f| f.text.contains("km 付近に信号場（交換設備）を作り、列車 40")));
            // 出した対策を実際に行うと、そのとおりに解ける
            let mut y = d.clone();
            y.trains.get_mut(&up).unwrap().stops[0].time_pinned = false;
            let r = adjust(&mut y, &n, Some(&s), line, &set).unwrap().1;
            assert!(r.solved && r.diagnosis.is_none());
            assert!((r.j.unwrap() - f.j).abs() < 1e-6, "{:?} {}", r.j, f.j);
        }
        // 「自動調整で変えない」が原因なら、そう書く
        d.trains.get_mut(&down).unwrap().no_auto = true;
        let r = adjust(&mut d.clone(), &n, Some(&s), line, &AdjustSettings::default())
            .unwrap()
            .1;
        let q = &r.diagnosis.unwrap().conflicts[0];
        assert_eq!(q.causes[0], "列車 401 は「自動調整で変えない」");
        assert!(q
            .fixes
            .iter()
            .any(|f| f.text == "列車 401 の「自動調整で変えない」と時刻の固定を外す"));

        // 局所修復だけでは解けないが、全体最適化なら解ける
        let mut d = TimetableData {
            kinds: d.kinds.clone(),
            ..TimetableData::default()
        };
        save_train(&mut d, &n, &s, &input("8091", line, false, a, c, "10:00:00", cid)).unwrap();
        save_train(&mut d, &n, &s, &input("8092", line, true, c, a, "10:02:00", cid)).unwrap();
        let set = AdjustSettings {
            method: Method::Local,
            max_wait_s: 90,
            ..AdjustSettings::default()
        };
        let r = adjust(&mut d.clone(), &n, Some(&s), line, &set).unwrap().1;
        assert!(!r.solved);
        let g = r.diagnosis.unwrap();
        assert!(g.conflicts.is_empty() && g.note.unwrap().contains("全体最適化なら解けます"));
        // 変更の許可を全部切る：設定が原因として出て、許せば解ける
        let set = AdjustSettings {
            allow_new_stops: false,
            allow_origin_delay: false,
            ..AdjustSettings::default()
        };
        let r = adjust(&mut d.clone(), &n, Some(&s), line, &set).unwrap().1;
        let g = r.diagnosis.unwrap();
        let q = &g.conflicts[0];
        assert!(q.causes.iter().any(|c| c == "運転停車を足さない設定"));
        assert!(q
            .fixes
            .iter()
            .any(|f| f.text == "始発の発車を遅らせてよいことにする"));

        // 2線駅で同じ番線に固定された2列車は、場所が駅名になり時刻も付く
        let mut d = TimetableData {
            kinds: d.kinds.clone(),
            ..TimetableData::default()
        };
        let b_track = line_stations(&n, line).unwrap()[1].tracks[0].0;
        let (_, t1) = save_train(&mut d, &n, &s, &input("501", line, false, a, c, "10:00:00", cid)).unwrap();
        let (_, t2) = save_train(&mut d, &n, &s, &input("502", line, true, c, a, "10:00:00", cid)).unwrap();
        let b_arr = d.trains[&t1].stops[1].dep.unwrap();
        for id in [t1, t2] {
            let tr = d.trains.get_mut(&id).unwrap();
            tr.no_auto = true;
            tr.stops[1].kind = StopKind::Stop;
            tr.stops[1].arr = Some(b_arr);
            tr.stops[1].dep = Some(b_arr + 120_000);
            tr.stops[1].track = Some(b_track);
            tr.stops[1].track_pinned = true;
            if let Some(last) = tr.stops.get_mut(2) {
                if let Some(a) = last.arr {
                    last.arr = Some(a + 120_000);
                }
            }
        }
        let r = adjust(&mut d.clone(), &n, Some(&s), line, &AdjustSettings::default())
            .unwrap()
            .1;
        let q = &r.diagnosis.unwrap().conflicts[0];
        assert_eq!(q.place, "B駅");
        assert_eq!(q.at_ms, Some(b_arr));
    }

    fn hash(w: &crate::Writer) -> String {
        w.call(|st| st.store.as_ref().unwrap().content_hash().unwrap())
            .unwrap()
    }

    fn adjust_input(line_id: i64) -> crate::adjust::AdjustInput {
        crate::adjust::AdjustInput {
            line_id,
            settings: AdjustSettings::default(),
            relax: Vec::new(),
        }
    }

    /// 解く間に割り込むソルバ
    struct Hook<'a>(&'a (dyn Fn() + Sync));
    impl rail_opt::MilpSolver for Hook<'_> {
        fn name(&self) -> &'static str {
            "hook"
        }
        fn solve(
            &self,
            m: &rail_opt::MilpModel,
            l: rail_opt::SolveLimits,
            c: &rail_core::CancelToken,
        ) -> Result<rail_opt::SolveOutcome, rail_opt::SolverError> {
            (self.0)();
            rail_opt::HighsSolver.solve(m, l, c)
        }
    }

    /// 自動調整は変更案を作るだけで書き込まない。却下するとDBハッシュは同じ、採用は1つの操作で戻せる
    /// （T-508、AC-06-8・TC-OPT-012・TC-OPT-013）
    #[test]
    fn proposals_are_compared_accepted_and_rejected() {
        use crate::adjust::{run_adjust, AdjustControl};
        use crate::proposal::{run_accept, run_reject, AcceptInput};
        let dir = tempfile::tempdir().unwrap();
        let (w, ids, _, line) = big_writer(&dir, 12);
        squeeze(&w, 400_000);
        let ctl = AdjustControl::default();
        // no_auto は保存される
        w.call({
            let id = ids[0];
            move |st| {
                let s = st.store.as_mut().unwrap();
                let old = load(s.conn()).unwrap();
                let mut new = old.clone();
                new.trains.get_mut(&id).unwrap().no_auto = true;
                st.history.execute(s, Box::new(changes("x", &old, &new))).unwrap();
                assert!(load(s.conn()).unwrap().trains[&id].no_auto);
            }
        })
        .unwrap();
        let before = view(&w, Some(line)).unwrap();
        let h0 = hash(&w);
        assert!(!before.conflicts.is_empty());
        let r = run_adjust(&w, &ctl, &rail_opt::HighsSolver, adjust_input(line)).unwrap();
        assert!(r.report.solved && r.report.changed > 0, "{:?}", r.report);
        assert!(!ctl.progress().running);
        // 計算しただけでは何も変わらない
        assert_eq!(hash(&w), h0);
        // 案：良い順に並び、はじめが推奨。どれも中身が違い、変わる列車だけを持つ
        let list = &r.proposals;
        assert!(!list.is_empty() && list.len() <= crate::proposal::MAX);
        assert!(list.windows(2).all(|p| p[0].metrics.j <= p[1].metrics.j));
        assert_eq!(
            list.iter().map(|p| p.recommended).collect::<Vec<_>>(),
            (0..list.len()).map(|i| i == 0).collect::<Vec<_>>()
        );
        let mine = list.iter().find(|p| Some(p.id) == r.pick).unwrap();
        assert_eq!(mine.title, "急行列車優先・局所修復");
        assert!(mine.conflicts.is_empty());
        assert_eq!(mine.trains.len(), mine.metrics.changed);
        assert_eq!(mine.metrics.j, r.report.j.unwrap());
        assert!(
            mine.trains.iter().all(|t| t.id != ids[0]),
            "変えない列車は案に入らない"
        );
        assert_eq!(
            mine.late.values().sum::<i64>() as f64 / 1000.0,
            mine.metrics.delay_s
        );
        // もう一度実行しても、同じ案は増えない。別の方針の結果も同じ重みの J で並ぶ
        let mut other = adjust_input(line);
        other.settings.policy = rail_timetable::repair::Policy::MinDelay;
        let r2 = run_adjust(&w, &ctl, &rail_opt::HighsSolver, other).unwrap();
        let mut all: Vec<u64> = list.iter().chain(&r2.proposals).map(|p| p.id).collect();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), r2.proposals.len());
        assert!(r2.proposals.windows(2).all(|p| p[0].metrics.j <= p[1].metrics.j));
        let r = run_adjust(&w, &ctl, &rail_opt::HighsSolver, adjust_input(line)).unwrap();
        let mine = r.proposals.iter().find(|p| Some(p.id) == r.pick).unwrap();

        // 却下：残りの案は残り、プロジェクトは変わらない
        let gone = mine.id;
        assert!(run_reject(&ctl, Some(gone)).iter().all(|p| p.id != gone));
        assert!(run_reject(&ctl, None).is_empty());
        let accept = |id, trains| run_accept(&w, &ctl, AcceptInput { id, trains });
        assert_eq!(accept(gone, None).unwrap_err().code, "E-TT-508");
        assert_eq!(hash(&w), h0);
        assert_eq!(
            serde_json::to_string(&view(&w, Some(line)).unwrap().trains).unwrap(),
            serde_json::to_string(&before.trains).unwrap()
        );

        // 採用：競合がなくなり、案のとおりになる。1回の「元に戻す」でDBハッシュまで戻る
        let r = run_adjust(&w, &ctl, &rail_opt::HighsSolver, adjust_input(line)).unwrap();
        let mine = r.proposals.iter().find(|p| Some(p.id) == r.pick).unwrap();
        let v = accept(mine.id, None).unwrap();
        assert!(v.conflicts.is_empty(), "{:?}", v.conflicts);
        for t in &mine.trains {
            let x = v.trains.iter().find(|x| x.id == t.id).unwrap();
            assert_eq!(
                serde_json::to_string(x).unwrap(),
                serde_json::to_string(t).unwrap()
            );
        }
        let h1 = hash(&w);
        assert_ne!(h1, h0);
        // 採用したら残りの案は消える
        assert_eq!(accept(mine.id, None).unwrap_err().code, "E-TT-508");
        assert_eq!(
            w.undo().unwrap(),
            format!("変更案の採用（列車 {} 本）", mine.trains.len())
        );
        assert_eq!(hash(&w), h0);
        w.redo().unwrap();
        assert_eq!(hash(&w), h1);
        w.undo().unwrap();

        // 一部採用：選んだ列車だけが変わり、競合は検出し直す
        let r = run_adjust(&w, &ctl, &rail_opt::HighsSolver, adjust_input(line)).unwrap();
        let mine = r.proposals.iter().find(|p| Some(p.id) == r.pick).unwrap();
        assert!(mine.trains.len() >= 2);
        let one = mine.trains[0].id;
        assert_eq!(accept(mine.id, Some(vec![])).unwrap_err().code, "E-TT-501");
        assert_eq!(accept(mine.id, Some(vec![ids[0]])).unwrap_err().code, "E-TT-501");
        assert_eq!(hash(&w), h0);
        let v = accept(mine.id, Some(vec![one])).unwrap();
        for t in &v.trains {
            let old = before.trains.iter().find(|x| x.id == t.id).unwrap();
            let same = serde_json::to_string(t).unwrap() == serde_json::to_string(old).unwrap();
            assert_eq!(same, t.id != one);
        }
        assert!(!v.conflicts.is_empty());
        w.undo().unwrap();
        assert_eq!(hash(&w), h0);

        // 案を作った後にダイヤが変わったら採用できない。元に戻せば採用できる
        let r = run_adjust(&w, &ctl, &rail_opt::HighsSolver, adjust_input(line)).unwrap();
        let id = r.pick.unwrap();
        shift(&w, line, ids[3]);
        let h2 = hash(&w);
        assert_eq!(accept(id, None).unwrap_err().code, "E-TT-508");
        assert_eq!(hash(&w), h2);
        w.undo().unwrap();
        assert!(accept(id, None).unwrap().conflicts.is_empty());
    }

    /// 列車の始発の間隔を `step` にする（競合を増やす）
    fn squeeze(w: &crate::Writer, step: TimeMs) {
        w.call(move |st| {
            let s = st.store.as_mut().unwrap();
            let old = load(s.conn()).unwrap();
            let mut new = old.clone();
            for (i, t) in new.trains.values_mut().enumerate() {
                let dt = 600_000 + i as i64 * step - t.stops[0].dep.unwrap();
                for x in &mut t.stops {
                    x.arr = x.arr.map(|v| v + dt);
                    x.dep = x.dep.map(|v| v + dt);
                }
            }
            st.history.execute(s, Box::new(changes("x", &old, &new))).unwrap();
        })
        .unwrap();
    }

    fn shift(w: &crate::Writer, line: i64, id: i64) {
        run_shift(
            w,
            IdsInput {
                view_line: Some(line),
                ids: vec![id],
                delta_ms: 15_000,
            },
        )
        .unwrap();
    }

    /// 計算の間に変わったら案にしない。中止なら前の案も含めて何も変えない
    #[test]
    fn run_adjust_rejects_stale_results_and_can_be_stopped() {
        use crate::adjust::{run_adjust, AdjustControl};
        let dir = tempfile::tempdir().unwrap();
        let (w, ids, _, line) = big_writer(&dir, 12);
        let ctl = AdjustControl::default();
        let first = run_adjust(&w, &ctl, &rail_opt::HighsSolver, adjust_input(line)).unwrap();
        let mut global = adjust_input(line);
        global.settings.method = crate::adjust::Method::Global;
        global.settings.time_limit_s = 5.0;
        let h0 = hash(&w);
        // 中止：何も変えない。前の案は残る
        let stop = || {
            assert!(ctl.progress().running);
            ctl.stop(false);
        };
        let r = run_adjust(&w, &ctl, &Hook(&stop), global.clone()).unwrap();
        assert!(
            !r.report.solved && r.report.stopped && r.report.changed == 0 && r.pick.is_none(),
            "{:?}",
            r.report
        );
        assert_eq!(r.proposals.len(), first.proposals.len());
        assert_eq!(hash(&w), h0);
        // 計算の間に列車を動かすと、結果を使わない（読み書きは止まらない）
        let edit = || shift(&w, line, ids[3]);
        let e = run_adjust(&w, &ctl, &Hook(&edit), global.clone()).unwrap_err();
        assert_eq!(e.code, "E-TT-508");
        assert!(!ctl.progress().running && !ctl.stop(true));
        // 計算の間に車両形式・個体が変わった場合も E-TT-508 で結果を使わない
        let edit_stock = || {
            w.call(|st| {
                let s = st.store.as_mut().unwrap();
                let old = crate::stock::load(s.conn()).unwrap();
                let mut new = old.clone();
                if let Some(t) = new.types.values_mut().next() {
                    t.max_speed_kmh += 1.0;
                }
                let ch = crate::stock::changes("stock", &old, &new);
                st.history.execute(s, Box::new(ch)).unwrap();
            })
            .unwrap();
        };
        let e = run_adjust(&w, &ctl, &Hook(&edit_stock), global.clone()).unwrap_err();
        assert_eq!(e.code, "E-TT-508");
        assert!(!ctl.progress().running);
        // ダイヤが変わった後の実行では、前のダイヤに対する案は並ばない
        let r = run_adjust(&w, &ctl, &rail_opt::HighsSolver, global).unwrap();
        assert_eq!(r.proposals.len(), 1);
        assert_eq!(r.proposals[0].title, "急行列車優先・全体最適化");
    }

    /// 解けない競合の対策をボタンで当てる：工事の要らない対策は、当てた変更案になる（T-507・T-508）
    #[test]
    fn fixes_can_be_applied_as_a_proposal() {
        use crate::adjust::{run_adjust, AdjustControl};
        use crate::proposal::{run_accept, AcceptInput, Relax};
        let dir = tempfile::tempdir().unwrap();
        let (w, ids, _, line) = big_writer(&dir, 2);
        w.call(move |st| {
            let s = st.store.as_mut().unwrap();
            let old = load(s.conn()).unwrap();
            let mut new = old.clone();
            for t in new.trains.values_mut() {
                t.no_auto = true;
                t.stops[0].time_pinned = true;
            }
            st.history.execute(s, Box::new(changes("x", &old, &new))).unwrap();
        })
        .unwrap();
        let h0 = hash(&w);
        let ctl = AdjustControl::default();
        let run = |relax: Vec<Relax>| {
            let i = crate::adjust::AdjustInput {
                relax,
                ..adjust_input(line)
            };
            run_adjust(&w, &ctl, &rail_opt::HighsSolver, i)
        };
        let r = run(vec![]).unwrap();
        assert!(!r.report.solved && r.proposals.is_empty() && r.pick.is_none());
        let q = &r.report.diagnosis.unwrap().conflicts[0];
        assert!(q.fixes.iter().all(|f| f.builds == f.apply.is_none()));
        let f = q.fixes.iter().find(|f| f.apply.is_some()).unwrap();
        assert!(
            f.solves_all == Some(true) && f.text.contains("時刻の固定を外す"),
            "{f:?}"
        );
        let fix = f.apply.clone().unwrap();
        let [Relax::Unpin { train }] = fix[..] else {
            panic!("{fix:?}")
        };
        assert!(ids.contains(&train));
        // 画面との行き来で形が変わらない
        let json = serde_json::to_string(&fix).unwrap();
        assert_eq!(serde_json::from_str::<Vec<Relax>>(&json).unwrap(), fix);

        let r = run(fix.clone()).unwrap();
        assert!(r.report.solved && hash(&w) == h0);
        assert_eq!(r.relaxed, std::slice::from_ref(&f.text));
        let p = r.proposals.iter().find(|p| Some(p.id) == r.pick).unwrap();
        assert_eq!(p.relaxed, r.relaxed);
        // 候補に出した J のとおりになる（局所修復で解けても、最も良い待ち方を探す）
        assert!((p.metrics.j - f.j).abs() < 1e-6, "{:?} {f:?}", p.metrics);
        assert!(p.report.global && p.report.optimal);
        // 固定を外すのは、その列車だけ
        assert_eq!(p.trains.iter().map(|t| t.id).collect::<Vec<_>>(), [train]);
        assert!(!p.trains[0].no_auto && p.trains[0].stops.iter().all(|s| !s.pinned));
        let input = AcceptInput {
            id: p.id,
            trains: None,
        };
        let v = run_accept(&w, &ctl, input).unwrap();
        assert!(v.conflicts.is_empty());
        assert!(v.trains.iter().all(|t| t.no_auto == (t.id != train)));
        // もう外してある固定は外せない
        assert_eq!(run(fix).unwrap_err().code, "E-TT-508");
        assert!(!ctl.progress().running);
        w.undo().unwrap();
        assert_eq!(hash(&w), h0);
    }

    /// 100 本のダイヤ：競合の検出 → 自動調整 → 採用で競合が0件、固定した列車は変わらない（IT-02）
    #[test]
    fn it_02_hundred_trains_adjust_and_accept() {
        use crate::adjust::{run_adjust, AdjustControl};
        use crate::proposal::{run_accept, AcceptInput};
        let dir = tempfile::tempdir().unwrap();
        let (w, ids, _, line) = big_writer(&dir, 100);
        squeeze(&w, 400_000);
        let fixed = [ids[10], ids[41], ids[70]];
        w.call(move |st| {
            let s = st.store.as_mut().unwrap();
            let old = load(s.conn()).unwrap();
            let mut new = old.clone();
            for (k, id) in fixed.into_iter().enumerate() {
                let t = new.trains.get_mut(&id).unwrap();
                t.no_auto = k > 0;
                t.stops[0].time_pinned = k == 0;
            }
            st.history.execute(s, Box::new(changes("x", &old, &new))).unwrap();
        })
        .unwrap();
        let before = view(&w, Some(line)).unwrap();
        assert!(before.trains.len() == 100 && before.conflicts.len() > 20);
        let ctl = AdjustControl::default();
        let r = run_adjust(&w, &ctl, &rail_opt::HighsSolver, adjust_input(line)).unwrap();
        for p in &r.proposals {
            assert!(p.conflicts.is_empty(), "{}：{:?}", p.title, p.conflicts);
        }
        let input = AcceptInput {
            id: r.proposals[0].id,
            trains: None,
        };
        let v = run_accept(&w, &ctl, input).unwrap();
        assert!(v.conflicts.is_empty());
        // 「自動調整で変えない」列車は何も変わらず、時刻を固定した列車は番線のほか変わらない
        for (k, id) in fixed.into_iter().enumerate() {
            let of = |v: &DiagramView| {
                let mut t = v.trains.iter().find(|t| t.id == id).unwrap().clone();
                if k == 0 {
                    t.stops.iter_mut().for_each(|s| s.track = None);
                }
                serde_json::to_string(&t).unwrap()
            };
            assert_eq!(of(&v), of(&before));
        }
    }

    /// 「自動調整で変えない」列車が本線に停車中でも、通過列車が同じ本線で競合する案を作らない（AC-06-5）
    #[test]
    fn no_auto_stopped_train_track_is_respected_by_solver() {
        use crate::adjust::{run_adjust, AdjustControl};
        use crate::proposal::{run_accept, AcceptInput};
        let dir = tempfile::tempdir().unwrap();
        let (w, ids, _, line) = big_writer(&dir, 2);
        let (t1, t2) = (ids[0], ids[1]);
        w.call(move |s| {
            let db = s.store.as_mut().unwrap();
            let old = load(db.conn()).unwrap();
            let mut d = old.clone();
            let b_t1 = d.trains[&t1].stops[1].dep.unwrap();
            let b_t2 = d.trains[&t2].stops[1].dep.unwrap();
            {
                let tr = d.trains.get_mut(&t1).unwrap();
                tr.no_auto = true;
                tr.stops[1].kind = StopKind::Stop;
                tr.stops[1].arr = Some(b_t1);
                tr.stops[1].dep = Some(b_t1 + 180_000);
                tr.stops[1].track = None;
                tr.stops[2].arr = tr.stops[2].arr.map(|v| v + 180_000);
            }
            let dt = (b_t1 + 90_000) - b_t2;
            for sp in &mut d.trains.get_mut(&t2).unwrap().stops {
                sp.arr = sp.arr.map(|v| v + dt);
                sp.dep = sp.dep.map(|v| v + dt);
            }
            s.history.execute(db, Box::new(changes("t", &old, &d))).unwrap();
        })
        .unwrap();
        let before = view(&w, Some(line)).unwrap();
        assert!(!before.conflicts.is_empty(), "B駅の番線競合が検出されるはず");
        let t1_before = before.trains.iter().find(|t| t.id == t1).unwrap().clone();
        let ctl = AdjustControl::default();
        let r = run_adjust(&w, &ctl, &rail_opt::HighsSolver, adjust_input(line)).unwrap();
        let p = r.proposals.iter().find(|p| Some(p.id) == r.pick).unwrap();
        assert!(p.conflicts.is_empty(), "{:?}", p.conflicts);
        let acc = AcceptInput {
            id: p.id,
            trains: None,
        };
        let v = run_accept(&w, &ctl, acc).unwrap();
        assert!(v.conflicts.is_empty(), "{:?}", v.conflicts);
        let t1_after = v.trains.iter().find(|t| t.id == t1).unwrap();
        assert_eq!(
            serde_json::to_string(t1_after).unwrap(),
            serde_json::to_string(&t1_before).unwrap()
        );
    }

    /// 列車が多い路線の自動調整にかかる時間（局所修復と全体最適化。計測用）
    #[test]
    #[ignore]
    fn adjust_time() {
        use crate::adjust::{run_adjust, AdjustControl, AdjustInput, Method};
        for count in [20, 40, 60, 100, 200, 300] {
            for method in [Method::Local, Method::Global] {
                let dir = tempfile::tempdir().unwrap();
                let (w, _, _, line) = big_writer(&dir, count);
                let i = AdjustInput {
                    line_id: line,
                    settings: AdjustSettings {
                        method,
                        ..AdjustSettings::default()
                    },
                    relax: Vec::new(),
                };
                let r = run_adjust(&w, &AdjustControl::default(), &rail_opt::HighsSolver, i).unwrap();
                println!(
                    "{count} 本 {method:?}：{:.1} s、解けた {}、最適 {}、J {:?}、残る競合 {}、{:?}",
                    r.report.elapsed_ms as f64 / 1000.0,
                    r.report.solved,
                    r.report.optimal,
                    r.report.j,
                    r.proposals.first().map_or(0, |p| p.conflicts.len()),
                    r.report.reason
                );
                for c in r.proposals.iter().flat_map(|p| &p.conflicts).take(3) {
                    println!(
                        "  {} {:?} {} {} s {}",
                        c.label,
                        c.numbers,
                        c.place,
                        c.overlap_ms / 1000,
                        rail_timetable::format_hms(c.start)
                    );
                }
            }
        }
    }
}
