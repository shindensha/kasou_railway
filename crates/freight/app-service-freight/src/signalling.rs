//! 軌道回路・信号機（04章 §4・§5、T-207・T-208）：自動配置、手動の編集、検査、画面に出す形。
//!
//! 継目・信号機は線路網（[`Network`]）の一部として保存し、線路の編集と同じく1つの元に戻せる操作にする。
//! 軌道回路は保存せず、継目から毎回求める（rail-interlock の [`TvdMap`]）。
//!
//! - 自動配置：自動の要素（[`Origin::Auto`]）を消して置き直す。手動の要素と消した印は残す
//! - 手動の編集：足した・動かした要素は手動（[`Origin::Pinned`]）。自動の要素を消すと消した印を残す
//!
//! エラー：E-SIG-401（見つからない）、402（位置が線路の外）、403（同じ所に継目がある）、404（入力の誤り）
//!
//! trace: T-207, T-208

use crate::api::{ApiError, ApiResult};
use crate::netedit::{profile_of, seg_vips, DEFAULT_SWITCH_NUMBER};
use crate::network::Network;
use rail_core::geo::LonLat;
use rail_core::ErrorCode;
use rail_geo::Enu;
use rail_interlock::{
    check, generate, AspectSystem, BrakeSpec, CheckInput, GenInput, Issue, Joint, Loc, Origin, Signal,
    SignalKind, TvdMap,
};
use rail_track::{Dir, NodeId, SegmentId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 線路の最高速度の既定値 [km/h]（線路に指定がないとき。走行計算の既定と同じ）
pub const DEFAULT_LINE_KMH: f64 = 100.0;
/// 勾配を測る長さ [m]
const GRADE_WINDOW_M: f64 = 100.0;

pub(crate) fn err(n: u16, msg: impl Into<String>) -> ApiError {
    ApiError::new(ErrorCode::new("SIG", n), msg)
}

fn not_found(what: &str, id: i64) -> ApiError {
    err(401, format!("{what} {id} がありません"))
}

fn dir_code(d: Dir) -> &'static str {
    match d {
        Dir::AtoB => "ab",
        Dir::BtoA => "ba",
    }
}

fn dir_from(s: &str) -> ApiResult<Dir> {
    match s {
        "ab" => Ok(Dir::AtoB),
        "ba" => Ok(Dir::BtoA),
        _ => Err(err(404, format!("向きは ab か ba です：{s}"))),
    }
}

fn aspects_from(s: &str) -> ApiResult<AspectSystem> {
    AspectSystem::from_code(s).ok_or_else(|| err(404, format!("現示体系は 3〜6 です：{s}")))
}

fn kind_from(s: &str) -> ApiResult<SignalKind> {
    SignalKind::from_code(s).ok_or_else(|| err(404, format!("信号機の種別：{s}")))
}

// ---- 線路網からの入力 ----

fn switch_number(net: &Network, n: NodeId) -> u8 {
    net.switch_numbers
        .get(&n)
        .copied()
        .unwrap_or(DEFAULT_SWITCH_NUMBER)
}

fn line_speed(net: &Network, s: SegmentId) -> f64 {
    net.graph
        .segment(s)
        .and_then(|x| x.attrs.max_speed_kmh)
        .map(f64::from)
        .unwrap_or(DEFAULT_LINE_KMH)
}

/// 線路 `s` を `dir` の向きに [from, to] 進むときの最も急な下り勾配 [‰]（100 m の区間で測る）。
fn downhill(net: &Network, s: SegmentId, dir: Dir, from: f64, to: f64) -> f64 {
    let vp = profile_of(&seg_vips(net, s));
    if vp.vips.len() < 2 {
        return 0.0;
    }
    let (lo, hi) = (from.min(to), from.max(to));
    let w = GRADE_WINDOW_M.min((hi - lo).max(1.0));
    let mut worst: f64 = 0.0;
    let mut x = lo;
    while x + w <= hi + 1e-6 {
        if let (Some(z0), Some(z1)) = (vp.z_at(x), vp.z_at(x + w)) {
            // a→b の向きの勾配（‰）。下りは負
            let g = (z1 - z0) / w * 1000.0;
            let down = match dir {
                Dir::AtoB => -g,
                Dir::BtoA => g,
            };
            worst = worst.max(down);
        }
        x += 25.0;
    }
    worst
}

/// 線路ごとの駅。
pub fn station_map(net: &Network) -> BTreeMap<SegmentId, i64> {
    let mut m = BTreeMap::new();
    for (id, st) in &net.stations {
        for s in crate::station::station_segments(net, st) {
            m.entry(s).or_insert(*id);
        }
    }
    m
}

fn joints_vec(net: &Network) -> (Vec<i64>, Vec<Joint>) {
    net.joints.iter().map(|(k, v)| (*k, *v)).unzip()
}

fn signals_vec(net: &Network) -> (Vec<i64>, Vec<Signal>) {
    net.signals.iter().map(|(k, v)| (*k, v.clone())).unzip()
}

/// 生きている継目から軌道回路を作る。
pub fn tvd_map(net: &Network) -> TvdMap {
    let locs: Vec<Loc> = net
        .joints
        .values()
        .filter(|j| j.origin.is_live())
        .map(|j| j.loc)
        .collect();
    TvdMap::build(&net.graph, locs.iter())
}

// ---- 自動配置 ----

#[derive(Debug, Clone, Deserialize)]
pub struct GenerateInput {
    /// 現示体系（"3"〜"6"、既定 "5"）
    #[serde(default)]
    pub aspects: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct GenerateResult {
    pub signals: usize,
    pub joints: usize,
    /// 消した自動の要素の数（置き直す前にあったもの）
    pub replaced: usize,
}

/// 自動の継目・信号機を置き直す。
pub fn generate_into(net: &mut Network, input: &GenerateInput) -> ApiResult<(String, GenerateResult)> {
    let sys = match input.aspects.as_deref() {
        Some(s) => aspects_from(s)?,
        None => AspectSystem::default(),
    };
    let before = net.joints.len() + net.signals.len();
    net.joints.retain(|_, j| j.origin != Origin::Auto);
    net.signals.retain(|_, s| s.origin != Origin::Auto);
    let replaced = before - net.joints.len() - net.signals.len();
    let station_of = station_map(net);
    let keep_j: Vec<Joint> = net.joints.values().copied().collect();
    let keep_s: Vec<Signal> = net.signals.values().cloned().collect();
    let out = {
        let n: &Network = net;
        generate(&GenInput {
            graph: &n.graph,
            station_of: &station_of,
            switch_number: &|x| switch_number(n, x),
            line_speed_kmh: &|s| line_speed(n, s),
            downhill_permil: &|s, d, f, t| downhill(n, s, d, f, t),
            system: sys,
            brake: BrakeSpec::default(),
            keep_joints: &keep_j,
            keep_signals: &keep_s,
        })
    };
    let first_j = crate::netmodel::next_key(&net.joints);
    for (id, loc) in (first_j..).zip(&out.joints) {
        net.joints.insert(
            id,
            Joint {
                loc: *loc,
                origin: Origin::Auto,
            },
        );
    }
    // 名前：駅の信号は「駅名 場内1」のように駅ごとに、閉塞信号は線路網全体で通し番号
    let mut counters: BTreeMap<(Option<i64>, SignalKind), usize> = BTreeMap::new();
    for s in net.signals.values().filter(|s| s.origin.is_live()) {
        let st = if s.kind == SignalKind::Block {
            None
        } else {
            station_of.get(&s.loc.seg).copied()
        };
        *counters.entry((st, s.kind)).or_default() += 1;
    }
    let first_s = crate::netmodel::next_key(&net.signals);
    for (id, s) in (first_s..).zip(&out.signals) {
        let st = if s.kind == SignalKind::Block {
            None
        } else {
            s.station.or_else(|| station_of.get(&s.loc.seg).copied())
        };
        let k = counters.entry((st, s.kind)).or_default();
        *k += 1;
        let name = match st.and_then(|id| net.stations.get(&id)) {
            Some(station) => format!("{} {}{}", station.name, s.kind.label_ja(), k),
            None => format!("{}{}", s.kind.label_ja(), k),
        };
        net.signals.insert(
            id,
            Signal {
                name,
                loc: s.loc,
                dir: s.dir,
                kind: s.kind,
                aspects: sys,
                sight_m: None,
                origin: Origin::Auto,
            },
        );
    }
    let r = GenerateResult {
        signals: out.signals.len(),
        joints: out.joints.len(),
        replaced,
    };
    Ok((
        format!("信号の自動配置（信号機 {}・継目 {}）", r.signals, r.joints),
        r,
    ))
}

// ---- 手動の編集 ----

fn check_loc(net: &Network, seg: i64, at_m: f64) -> ApiResult<Loc> {
    let s = SegmentId::new(seg);
    let len = net
        .graph
        .segment(s)
        .map(|x| x.length_m)
        .ok_or_else(|| not_found("線路", seg))?;
    if !at_m.is_finite() || at_m < -1e-6 || at_m > len + 1e-6 {
        return Err(err(
            402,
            format!("位置 {at_m:.1} m は線路 {seg}（{len:.0} m）の外です"),
        ));
    }
    Ok(Loc {
        seg: s,
        at_m: at_m.clamp(0.0, len),
    })
}

/// 継目を足す（軌道回路を分ける）。同じ所の消した印は手動の継目に置き換える。
pub fn add_joint(net: &mut Network, seg: i64, at_m: f64) -> ApiResult<(String, i64)> {
    let loc = check_loc(net, seg, at_m)?;
    if net
        .joints
        .values()
        .any(|j| j.origin.is_live() && j.loc.seg == loc.seg && (j.loc.at_m - loc.at_m).abs() < 1.0)
    {
        return Err(err(403, "その位置（1 m 以内）にはもう継目があります"));
    }
    net.joints
        .retain(|_, j| !(j.loc.seg == loc.seg && (j.loc.at_m - loc.at_m).abs() < 1.0));
    let id = crate::netmodel::next_key(&net.joints);
    net.joints.insert(
        id,
        Joint {
            loc,
            origin: Origin::Pinned,
        },
    );
    Ok((format!("継目の追加（線路 {seg} の {:.0} m）", loc.at_m), id))
}

/// 継目を消す（軌道回路をつなぐ）。自動の継目は消した印を残す。
pub fn remove_joint(net: &mut Network, id: i64) -> ApiResult<(String, ())> {
    let j = net
        .joints
        .get_mut(&id)
        .filter(|j| j.origin.is_live())
        .ok_or_else(|| not_found("継目", id))?;
    let label = format!("継目の削除（線路 {} の {:.0} m）", j.loc.seg.raw(), j.loc.at_m);
    if j.origin == Origin::Auto {
        j.origin = Origin::Removed;
    } else {
        net.joints.remove(&id);
    }
    Ok((label, ()))
}

#[derive(Debug, Clone, Deserialize)]
pub struct AddSignalInput {
    pub segment: i64,
    pub at_m: f64,
    /// "ab" か "ba"
    pub dir: String,
    pub kind: String,
    #[serde(default)]
    pub aspects: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
}

/// 信号機を足す。その位置に継目がなければ手動の継目も足す。
pub fn add_signal(net: &mut Network, i: &AddSignalInput) -> ApiResult<(String, i64)> {
    let loc = check_loc(net, i.segment, i.at_m)?;
    let kind = kind_from(&i.kind)?;
    let dir = dir_from(&i.dir)?;
    let aspects = match i.aspects.as_deref() {
        Some(a) => aspects_from(a)?,
        None => AspectSystem::default(),
    };
    let name = match i.name.as_deref().map(str::trim) {
        Some(n) if !n.is_empty() => n.to_string(),
        _ => format!(
            "{}{}",
            kind.label_ja(),
            net.signals
                .values()
                .filter(|s| s.origin.is_live() && s.kind == kind)
                .count()
                + 1
        ),
    };
    if name.chars().count() > 30 {
        return Err(err(404, "信号機の名前は 30 文字までです"));
    }
    if !net
        .joints
        .values()
        .any(|j| j.origin.is_live() && j.loc.seg == loc.seg && (j.loc.at_m - loc.at_m).abs() <= 1.0)
    {
        net.joints
            .retain(|_, j| !(j.loc.seg == loc.seg && (j.loc.at_m - loc.at_m).abs() <= 1.0));
        let jid = crate::netmodel::next_key(&net.joints);
        net.joints.insert(
            jid,
            Joint {
                loc,
                origin: Origin::Pinned,
            },
        );
    }
    // 同じ位置・同じ向きの「消した印」があれば置き換える
    net.signals.retain(|_, s| {
        s.origin.is_live() || s.dir != dir || s.loc.seg != loc.seg || (s.loc.at_m - loc.at_m).abs() > 1.0
    });
    let id = crate::netmodel::next_key(&net.signals);
    let label = format!("信号機の追加（{name}）");
    net.signals.insert(
        id,
        Signal {
            name,
            loc,
            dir,
            kind,
            aspects,
            sight_m: None,
            origin: Origin::Pinned,
        },
    );
    Ok((label, id))
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateSignalInput {
    pub id: i64,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub at_m: Option<f64>,
    #[serde(default)]
    pub dir: Option<String>,
    #[serde(default)]
    pub aspects: Option<String>,
}

/// 信号機を直す（直した信号機は手動になり、再生成で動かない）。位置を動かすと、新しい位置に継目を足す。
pub fn update_signal(net: &mut Network, u: &UpdateSignalInput) -> ApiResult<(String, ())> {
    let cur = net
        .signals
        .get(&u.id)
        .filter(|s| s.origin.is_live())
        .cloned()
        .ok_or_else(|| not_found("信号機", u.id))?;
    let mut s = cur.clone();
    if let Some(n) = &u.name {
        let n = n.trim();
        if n.is_empty() || n.chars().count() > 30 {
            return Err(err(404, "信号機の名前は 1〜30 文字です"));
        }
        s.name = n.to_string();
    }
    if let Some(k) = &u.kind {
        s.kind = kind_from(k)?;
    }
    if let Some(d) = &u.dir {
        s.dir = dir_from(d)?;
    }
    if let Some(a) = &u.aspects {
        s.aspects = aspects_from(a)?;
    }
    if let Some(x) = u.at_m {
        s.loc = check_loc(net, cur.loc.seg.raw(), x)?;
    }
    if s == cur {
        return Ok((String::new(), ()));
    }
    s.origin = Origin::Pinned;
    if s.loc != cur.loc
        && !net
            .joints
            .values()
            .any(|j| j.origin.is_live() && j.loc.seg == s.loc.seg && (j.loc.at_m - s.loc.at_m).abs() <= 1.0)
    {
        net.joints
            .retain(|_, j| !(j.loc.seg == s.loc.seg && (j.loc.at_m - s.loc.at_m).abs() <= 1.0));
        let jid = crate::netmodel::next_key(&net.joints);
        net.joints.insert(
            jid,
            Joint {
                loc: s.loc,
                origin: Origin::Pinned,
            },
        );
    }
    net.signals.retain(|k, x| {
        *k == u.id
            || x.origin.is_live()
            || x.dir != s.dir
            || x.loc.seg != s.loc.seg
            || (x.loc.at_m - s.loc.at_m).abs() > 1.0
    });
    let label = format!("信号機の変更（{}）", s.name);
    net.signals.insert(u.id, s);
    Ok((label, ()))
}

/// 信号機を消す。自動の信号機は消した印を残す（継目は残す）。
pub fn remove_signal(net: &mut Network, id: i64) -> ApiResult<(String, ())> {
    let s = net
        .signals
        .get_mut(&id)
        .filter(|s| s.origin.is_live())
        .ok_or_else(|| not_found("信号機", id))?;
    let label = format!("信号機の削除（{}）", s.name);
    if s.origin == Origin::Auto {
        s.origin = Origin::Removed;
    } else {
        net.signals.remove(&id);
    }
    Ok((label, ()))
}

/// 手動の要素・消した印も含めて、信号設備をすべて消す。
pub fn clear(net: &mut Network) -> ApiResult<(String, usize)> {
    let n = net.joints.len() + net.signals.len();
    net.joints.clear();
    net.signals.clear();
    Ok(("信号設備をすべて削除".into(), n))
}

// ---- 画面に出す形 ----

#[derive(Debug, Clone, Serialize)]
pub struct JointView {
    pub id: i64,
    pub segment: i64,
    pub at_m: f64,
    pub origin: String,
    pub lon: f64,
    pub lat: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SignalView {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub kind_label: String,
    pub segment: i64,
    pub at_m: f64,
    pub dir: String,
    pub aspects: String,
    pub origin: String,
    pub station: Option<i64>,
    pub lon: f64,
    pub lat: f64,
    /// 列車の進む向きの方位 [度]（北 0、東 90）
    pub bearing_deg: f64,
    /// 停止から手前へ並ぶときの現示の例（この信号の現示体系で、停止・その手前・…）
    pub chain: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PieceView {
    pub segment: i64,
    pub from_m: f64,
    pub to_m: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TvdView {
    pub index: usize,
    pub name: String,
    pub length_m: f64,
    pub pieces: Vec<PieceView>,
    /// 含む分岐器・平面交差
    pub nodes: Vec<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct IssueView {
    pub kind: String,
    pub error: bool,
    pub message: String,
    pub signals: Vec<i64>,
    pub joints: Vec<i64>,
    /// 間隔が短いとき、その間隔で止まれる速度
    pub suggest_kmh: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SignallingView {
    pub joints: Vec<JointView>,
    pub signals: Vec<SignalView>,
    pub tvds: Vec<TvdView>,
    pub issues: Vec<IssueView>,
    /// 消した印の数（再生成で置かない所）
    pub removed: usize,
}

/// 線路の折れ線（局所座標の原点、点、始まりからの累積距離）
type Polyline = (Enu, Vec<(f64, f64)>, Vec<f64>);

/// 線路の上の点と、a→b の向きの方位（線路ごとに折れ線を1回だけ作る）。
struct Placer<'a> {
    net: &'a Network,
    cache: BTreeMap<SegmentId, Option<Polyline>>,
}

impl Placer<'_> {
    fn at(&mut self, loc: Loc) -> Option<(LonLat, f64)> {
        let net = self.net;
        let e = self.cache.entry(loc.seg).or_insert_with(|| {
            let line = crate::station::seg_polyline(net, loc.seg).ok()?;
            let enu = Enu::new(*line.first()?);
            let pts: Vec<(f64, f64)> = line.iter().map(|p| enu.to_local(*p)).collect();
            let mut acc = vec![0.0];
            for w in pts.windows(2) {
                let d = ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt();
                acc.push(acc.last().copied().unwrap_or(0.0) + d);
            }
            Some((enu, pts, acc))
        });
        let (enu, pts, acc) = e.as_ref()?;
        let total = acc.last().copied().unwrap_or(0.0);
        let len = net.graph.segment(loc.seg)?.length_m.max(1e-9);
        let d = (loc.at_m / len * total).clamp(0.0, total);
        let i = acc
            .iter()
            .rposition(|x| *x <= d + 1e-12)?
            .min(pts.len().saturating_sub(2));
        let (a, b) = (*pts.get(i)?, *pts.get(i + 1).or(pts.get(i))?);
        let seg_len = (acc.get(i + 1).copied().unwrap_or(total) - acc[i]).max(1e-9);
        let t = ((d - acc[i]) / seg_len).clamp(0.0, 1.0);
        let p = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        let bearing = (b.0 - a.0).atan2(b.1 - a.1).to_degrees().rem_euclid(360.0);
        Some((enu.to_lonlat(p.0, p.1), bearing))
    }
}

fn issue_view(i: &Issue, jids: &[i64], sids: &[i64], sigs: &[Signal], joints: &[Joint]) -> IssueView {
    let name = |k: usize| sigs.get(k).map(|s| s.name.clone()).unwrap_or_default();
    let (message, signals, js, suggest) = match i {
        Issue::Cover { message } => (message.clone(), vec![], vec![], None),
        Issue::Spacing {
            from,
            to,
            spacing_m,
            need_m,
            v_kmh,
            max_kmh,
        } => (
            format!(
                "{} から {} まで {spacing_m:.0} m：{v_kmh:.0} km/h には {need_m:.0} m 必要です（この間隔なら {max_kmh:.0} km/h まで）",
                name(*from),
                name(*to)
            ),
            vec![sids[*from], sids[*to]],
            vec![],
            Some(*max_kmh),
        ),
        Issue::Fouling {
            joint,
            node,
            dist_m,
            need_m,
        } => (
            format!(
                "線路 {} の継目（分岐器 {} から {dist_m:.0} m）が警標（{need_m:.0} m）の内側です",
                joints.get(*joint).map(|j| j.loc.seg.raw()).unwrap_or(0),
                node.raw()
            ),
            vec![],
            vec![jids[*joint]],
            None,
        ),
        Issue::NoJoint { signal } => (
            format!("{} の位置に軌道回路の継目がありません", name(*signal)),
            vec![sids[*signal]],
            vec![],
            None,
        ),
    };
    IssueView {
        kind: match i {
            Issue::Cover { .. } => "cover",
            Issue::Spacing { .. } => "spacing",
            Issue::Fouling { .. } => "fouling",
            Issue::NoJoint { .. } => "no_joint",
        }
        .into(),
        error: i.is_error(),
        message,
        signals,
        joints: js,
        suggest_kmh: suggest,
    }
}

/// 検査の結果。
pub fn issues(net: &Network) -> Vec<IssueView> {
    let (jids, joints) = joints_vec(net);
    let (sids, sigs) = signals_vec(net);
    let found = check(&CheckInput {
        graph: &net.graph,
        joints: &joints,
        signals: &sigs,
        switch_number: &|x| switch_number(net, x),
        line_speed_kmh: &|s| line_speed(net, s),
        downhill_permil: &|s, d, f, t| downhill(net, s, d, f, t),
        brake: BrakeSpec::default(),
    });
    found
        .iter()
        .map(|i| issue_view(i, &jids, &sids, &sigs, &joints))
        .collect()
}

/// 信号設備の全体（地図・配線図・一覧に出す）。
pub fn view(net: &Network) -> SignallingView {
    let mut placer = Placer {
        net,
        cache: BTreeMap::new(),
    };
    let station_of = station_map(net);
    let joints = net
        .joints
        .iter()
        .filter(|(_, j)| j.origin.is_live())
        .filter_map(|(id, j)| {
            let (p, _) = placer.at(j.loc)?;
            Some(JointView {
                id: *id,
                segment: j.loc.seg.raw(),
                at_m: j.loc.at_m,
                origin: j.origin.code().into(),
                lon: p.lon,
                lat: p.lat,
            })
        })
        .collect();
    let signals = net
        .signals
        .iter()
        .filter(|(_, s)| s.origin.is_live())
        .filter_map(|(id, s)| {
            let (p, b) = placer.at(s.loc)?;
            Some(SignalView {
                id: *id,
                name: s.name.clone(),
                kind: s.kind.code().into(),
                kind_label: s.kind.label_ja().into(),
                segment: s.loc.seg.raw(),
                at_m: s.loc.at_m,
                dir: dir_code(s.dir).into(),
                aspects: s.aspects.code().into(),
                origin: s.origin.code().into(),
                station: station_of.get(&s.loc.seg).copied(),
                lon: p.lon,
                lat: p.lat,
                bearing_deg: match s.dir {
                    Dir::AtoB => b,
                    Dir::BtoA => (b + 180.0).rem_euclid(360.0),
                },
                chain: rail_interlock::aspect::chain(s.aspects, s.aspects.aspects().len())
                    .into_iter()
                    .map(|a| a.label_ja().to_string())
                    .collect(),
            })
        })
        .collect();
    let tvds = tvd_map(net)
        .tvds
        .into_iter()
        .map(|t| TvdView {
            index: t.index,
            name: t.name,
            length_m: t.length_m,
            pieces: t
                .pieces
                .iter()
                .map(|p| PieceView {
                    segment: p.seg.raw(),
                    from_m: p.from_m,
                    to_m: p.to_m,
                })
                .collect(),
            nodes: t.nodes.iter().map(|n| n.raw()).collect(),
        })
        .collect();
    SignallingView {
        joints,
        signals,
        tvds,
        issues: issues(net),
        removed: net.joints.values().filter(|j| !j.origin.is_live()).count()
            + net.signals.values().filter(|s| !s.origin.is_live()).count(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::netmodel::{diff, to_rows};
    use crate::station::{save_station, StationInput};
    use crate::template::tests::{line_with_station, ll};
    use crate::template::{apply, ApplyTemplateInput};
    use rail_core::command::History;
    use rail_store::edit::RowEdit;
    use rail_store::Store;

    /// 10 km の単線に、行違いの駅 A（800〜2200 m）と B（7800〜9200 m）。
    fn two_stations() -> (Network, i64, i64) {
        let (mut n, a) = line_with_station(10000.0, 1, 800.0, 2200.0);
        apply(
            &mut n,
            &ApplyTemplateInput {
                station: a,
                template: "passing".into(),
            },
        )
        .unwrap();
        let (_, b) = save_station(
            &mut n,
            &StationInput {
                id: None,
                name: "B駅".into(),
                kind: "freight".into(),
                area: vec![
                    ll(7800.0, -40.0),
                    ll(9200.0, -40.0),
                    ll(9200.0, 40.0),
                    ll(7800.0, 40.0),
                ],
            },
        )
        .unwrap();
        apply(
            &mut n,
            &ApplyTemplateInput {
                station: b,
                template: "passing".into(),
            },
        )
        .unwrap();
        (n, a, b)
    }

    fn gen(n: &mut Network) -> GenerateResult {
        generate_into(n, &GenerateInput { aspects: None }).unwrap().1
    }

    fn count(n: &Network, k: SignalKind) -> usize {
        n.signals
            .values()
            .filter(|s| s.origin.is_live() && s.kind == k)
            .count()
    }

    #[test]
    fn generate_on_two_stations() {
        let (mut n, a, b) = two_stations();
        let r = gen(&mut n);
        assert_eq!(r.replaced, 0);
        // 各駅：場内 2、出発 4（本線・副本線の両端）
        assert_eq!(count(&n, SignalKind::Home), 4);
        assert_eq!(count(&n, SignalKind::Starting), 8);
        assert!(
            count(&n, SignalKind::Block) >= 2 * 10,
            "{}",
            count(&n, SignalKind::Block)
        );
        // 名前は駅ごと
        let names: Vec<&str> = n.signals.values().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"試験駅 場内1") && names.contains(&"B駅 出発4"));
        // 自動配置の結果は検査を通る（AC-04-2・AC-04-3）
        let v = view(&n);
        assert!(v.issues.is_empty(), "{:?}", v.issues);
        assert!(tvd_map(&n).check_cover(&n.graph).is_ok());
        // 駅の信号機には駅が付く。地図の位置は線路の上（駅 A は x = 800〜2200 m）
        let enu = Enu::new(LonLat::new(139.70, 35.60));
        for s in v.signals.iter().filter(|s| s.kind == "starting") {
            let st = s.station.unwrap();
            assert!(st == a || st == b);
            let (x, y) = enu.to_local(LonLat::new(s.lon, s.lat));
            assert!(y.abs() < 10.0, "{y}");
            if st == a {
                assert!((800.0..2200.0).contains(&x), "{x}");
            }
        }
        // 方位：東西の線路なので 90° か 270°
        for s in &v.signals {
            let b = s.bearing_deg;
            assert!((b - 90.0).abs() < 5.0 || (b - 270.0).abs() < 5.0, "{b}");
        }
        // もう一度置き直しても同じ数（自動の要素を置き直す）
        let before = (n.joints.len(), n.signals.len());
        let r2 = gen(&mut n);
        assert_eq!(r2.replaced, before.0 + before.1);
        assert_eq!((n.joints.len(), n.signals.len()), before);
        // 3現示にすると最小間隔が長くなり、閉塞信号が減る
        let blocks5 = count(&n, SignalKind::Block);
        generate_into(
            &mut n,
            &GenerateInput {
                aspects: Some("3".into()),
            },
        )
        .unwrap();
        assert!(count(&n, SignalKind::Block) < blocks5);
        assert!(n.signals.values().all(|s| s.aspects == AspectSystem::Three));
        assert_eq!(
            generate_into(
                &mut n,
                &GenerateInput {
                    aspects: Some("7".into())
                }
            )
            .unwrap_err()
            .code,
            "E-SIG-404"
        );
    }

    #[test]
    fn manual_split_merge_survive_regeneration_and_database() {
        let (mut n, _, _) = two_stations();
        gen(&mut n);
        let tvds0 = tvd_map(&n).tvds.len();
        // 駅間の長い軌道回路を手動で分ける
        let long = tvd_map(&n)
            .tvds
            .into_iter()
            .max_by(|a, b| a.length_m.total_cmp(&b.length_m))
            .unwrap();
        let p = long.pieces[0];
        let mid = (p.from_m + p.to_m) / 2.0;
        let (_, jid) = add_joint(&mut n, p.seg.raw(), mid).unwrap();
        assert_eq!(tvd_map(&n).tvds.len(), tvds0 + 1);
        assert_eq!(
            add_joint(&mut n, p.seg.raw(), mid + 0.5).unwrap_err().code,
            "E-SIG-403"
        );
        assert_eq!(
            add_joint(&mut n, p.seg.raw(), -5.0).unwrap_err().code,
            "E-SIG-402"
        );
        // 自動の継目を1つ消して結合（消した印が残る）
        let auto_id = *n.joints.iter().find(|(_, j)| j.origin == Origin::Auto).unwrap().0;
        remove_joint(&mut n, auto_id).unwrap();
        assert_eq!(n.joints[&auto_id].origin, Origin::Removed);
        assert_eq!(tvd_map(&n).tvds.len(), tvds0);
        assert_eq!(remove_joint(&mut n, auto_id).unwrap_err().code, "E-SIG-401");
        // 置き直しても手動の分割と結合は残る
        gen(&mut n);
        assert_eq!(n.joints[&jid].origin, Origin::Pinned);
        assert_eq!(tvd_map(&n).tvds.len(), tvds0);
        assert_eq!(view(&n).removed, 1);
        // 保存して読み直しても同じ。元に戻すと何もない状態に戻る
        let dir = tempfile::tempdir().unwrap();
        let mut s: Store = crate::netmodel::tests::store(&dir);
        let mut h: History<Store> = History::default();
        let e = RowEdit::new("全部", diff(&to_rows(&Network::default()), &to_rows(&n)));
        h.execute(&mut s, Box::new(e)).unwrap();
        let back = crate::network::load(s.conn()).unwrap();
        assert_eq!(back.joints, n.joints);
        assert_eq!(back.signals, n.signals);
        assert!(diff(&to_rows(&back), &to_rows(&n)).is_empty());
        let e = crate::netmodel::changes_for(s.conn(), |x| clear(x).map(|r| r.0)).unwrap();
        h.execute(&mut s, Box::new(e)).unwrap();
        assert!(crate::network::load(s.conn()).unwrap().signals.is_empty());
        h.undo(&mut s).unwrap();
        assert_eq!(crate::network::load(s.conn()).unwrap().signals, n.signals);
    }

    #[test]
    fn manual_signal_edits_and_spacing_check() {
        let (mut n, _, _) = two_stations();
        gen(&mut n);
        // 閉塞信号を次の同じ向きの信号の 100 m 手前まで動かす → 間隔の誤りと、止まれる速度の提案
        let main: Vec<(i64, Signal)> = n
            .signals
            .iter()
            .filter(|(_, s)| s.kind.is_main())
            .map(|(k, v)| (*k, v.clone()))
            .collect();
        let ((bid, blk), other) = main
            .iter()
            .filter(|(_, s)| s.kind == SignalKind::Block)
            .find_map(|(k, s)| {
                let o = main
                    .iter()
                    .filter(|(k2, o)| k2 != k && o.dir == s.dir && o.loc.seg == s.loc.seg)
                    .min_by(|a, b| {
                        (a.1.loc.at_m - s.loc.at_m)
                            .abs()
                            .total_cmp(&(b.1.loc.at_m - s.loc.at_m).abs())
                    })?;
                Some(((*k, s.clone()), o.clone()))
            })
            .unwrap();
        let toward = if other.1.loc.at_m > blk.loc.at_m {
            -100.0
        } else {
            100.0
        };
        update_signal(
            &mut n,
            &UpdateSignalInput {
                id: bid,
                name: None,
                kind: None,
                at_m: Some(other.1.loc.at_m + toward),
                dir: None,
                aspects: None,
            },
        )
        .unwrap();
        assert_eq!(n.signals[&bid].origin, Origin::Pinned);
        let is = issues(&n);
        let sp: Vec<&IssueView> = is.iter().filter(|i| i.kind == "spacing").collect();
        assert_eq!(sp.len(), 1, "{is:?}");
        assert!(sp[0].signals.contains(&bid) && sp[0].signals.contains(&other.0));
        let v = sp[0].suggest_kmh.unwrap();
        assert!((0.0..100.0).contains(&v));
        assert!(sp[0].message.contains("km/h"));
        // 動かした先には手動の継目ができる（継目のない信号はない）
        assert!(!is.iter().any(|i| i.kind == "no_joint"));
        // 信号機を足す・消す（自動は消した印、手動は削除）
        let (_, sid) = add_signal(
            &mut n,
            &AddSignalInput {
                segment: blk.loc.seg.raw(),
                at_m: 10.0,
                dir: "ab".into(),
                kind: "shunt".into(),
                aspects: None,
                name: Some("入換A".into()),
            },
        )
        .unwrap();
        assert_eq!(n.signals[&sid].kind, SignalKind::Shunt);
        remove_signal(&mut n, sid).unwrap();
        assert!(!n.signals.contains_key(&sid));
        let auto_s = *n
            .signals
            .iter()
            .find(|(_, s)| s.origin == Origin::Auto)
            .unwrap()
            .0;
        remove_signal(&mut n, auto_s).unwrap();
        assert_eq!(n.signals[&auto_s].origin, Origin::Removed);
        assert!(!view(&n).signals.iter().any(|s| s.id == auto_s));
        // 自動信号を消した同じ位置・向きに手動で置き直すと、消した印は置き換わる
        let removed_loc = n.signals[&auto_s].loc;
        let removed_dir = n.signals[&auto_s].dir;
        let removed_before = view(&n).removed;
        let (_, replaced_id) = add_signal(
            &mut n,
            &AddSignalInput {
                segment: removed_loc.seg.raw(),
                at_m: removed_loc.at_m,
                dir: dir_code(removed_dir).into(),
                kind: "block".into(),
                aspects: None,
                name: None,
            },
        )
        .unwrap();
        assert_eq!(view(&n).removed, removed_before - 1);
        remove_signal(&mut n, replaced_id).unwrap();
        // 入力の誤り
        let bad = AddSignalInput {
            segment: blk.loc.seg.raw(),
            at_m: 10.0,
            dir: "up".into(),
            kind: "home".into(),
            aspects: None,
            name: None,
        };
        assert_eq!(add_signal(&mut n, &bad).unwrap_err().code, "E-SIG-404");
        assert_eq!(remove_signal(&mut n, 99_999).unwrap_err().code, "E-SIG-401");
    }

    #[test]
    fn signals_follow_track_split_and_delete() {
        let (mut n, _, _) = two_stations();
        gen(&mut n);
        // 駅間の線路を分ける：分けた点より先の信号機・継目は後ろの線路へ移り、地図の位置は変わらない
        let blk = n
            .signals
            .values()
            .find(|s| s.kind == SignalKind::Block)
            .cloned()
            .unwrap();
        let before: Vec<(f64, f64)> = view(&n).signals.iter().map(|s| (s.lon, s.lat)).collect();
        let cut = blk.loc.at_m / 2.0;
        let (_, rest, _) = crate::netedit::split_with_geometry(&mut n, blk.loc.seg, cut).unwrap();
        let moved = n.signals.values().find(|s| s.name == blk.name).unwrap();
        assert_eq!(moved.loc.seg, rest);
        assert!((moved.loc.at_m - (blk.loc.at_m - cut)).abs() < 1e-6);
        let after: Vec<(f64, f64)> = view(&n).signals.iter().map(|s| (s.lon, s.lat)).collect();
        assert_eq!(before.len(), after.len());
        for (p, q) in before.iter().zip(&after) {
            assert!((p.0 - q.0).abs() < 1e-5 && (p.1 - q.1).abs() < 1e-5);
        }
        assert!(tvd_map(&n).check_cover(&n.graph).is_ok());
        // 線路を消すと、その上の信号設備も消える
        let k = n.signals.values().filter(|s| s.loc.seg == rest).count();
        assert!(k > 0);
        let total = n.signals.len();
        crate::netedit::delete(&mut n, rest).unwrap();
        assert_eq!(n.signals.len(), total - k);
        assert!(to_rows(&n).keys().filter(|(t, _)| *t == "signal").count() == n.signals.len());
    }
}
