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
//! - E-TT-505 編成が入れない区間がある（非電化区間・交直の境界など。付け替える駅と、全区間を走れる
//!   機関車の形式を案内する、FT-306）
//!
//! trace: T-401, T-402, T-405, T-502, FT-306

use crate::api::{ApiError, ApiResult};
use crate::netmodel::{diff_tables, Rows, TableList};
use crate::network::Network;
use crate::runpath::{line_steps, steps_path, via_steps};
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
                    "priority": Json::Null, "no_auto": 0, "is_deadhead": 0,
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
        .prepare("SELECT id, number, kind_id, name, consist_id, via_json, margin_json FROM train WHERE version_id = 1 ORDER BY id")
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
            ))
        })
        .map_err(db)?;
    for x in rows {
        let (id, number, kind_id, name, consist_id, via, margin) = x.map_err(db)?;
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
    RowEdit::new(label, diff_tables(tables, &old.to_rows(), &new.to_rows()))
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
    let all = via_steps(net, &line, &via, compat)?;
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
    let p = train_path(net, &sets, t, &dynm.compat())?;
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
    tr.plan_times(&base, DEFAULT_DWELL_S)
        .map_err(|e| err(501, format!("列車 {}：{e}", t.number)))?;
    t.stops = tr.stops;
    Ok(())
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

fn train_dyn(stock: &StockData, t: &TrainRec) -> (rail_track::VehicleCompat, f64) {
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
        })
        .map_or_else(
            || (rail_track::VehicleCompat::diesel_narrow(), 0.0),
            |x| (x.compat(), x.length_m),
        )
}

/// 列車の占有時間（経路の線路ごと。駅の中は番線、駅間は閉塞区間）。
pub fn occupations(
    net: &Network,
    sets: &BTreeMap<i64, BTreeSet<SegmentId>>,
    stock: &StockData,
    t: &TrainRec,
) -> ApiResult<Vec<Occupation>> {
    let (compat, length_m) = train_dyn(stock, t);
    let p = train_path(net, sets, t, &compat)?;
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
    Ok(blocking_times(
        t.id,
        &Motion { points: pts },
        length_m,
        &uses,
        &BlockingParams::default(),
    ))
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
    for (i, a) in trains.iter().enumerate() {
        for b in &trains[i + 1..] {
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
    for t in d.trains.values() {
        match occupations(net, &sets, stock, t) {
            Ok(o) => occ.extend(o),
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
        Ok(diagram(&net, &stock, &new, line_id))
    })?
}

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
            stops: vec![],
        }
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
            down,
            stops: vec![StopView {
                station: b,
                station_name: String::new(),
                kind,
                arr,
                dep,
                track: None,
                min_dwell_s: None,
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
}
