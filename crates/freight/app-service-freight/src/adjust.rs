//! ダイヤの自動調整（T-503〜T-506、DES-06 §5・§6）：路線の列車を最適化の問題に直し、局所修復か全体
//! 最適化で解いて、時刻・運転停車・番線を書き戻す。
//!
//! - 方法は「自動」（局所修復で解き、解けない・駅に入りきらないときだけ全体最適化）・「局所だけ」・
//!   「全体最適化」（[`Method`]）
//! - 計算は書き込みスレッドの外で行う（長い計算の間も画面の読み書きを止めない）。結果は書き込まず、
//!   変更案（[`crate::proposal`]、T-508）にする。計算の間にダイヤか線路が変わっていたら E-TT-508
//! - 局所修復がすぐ解けたら、ほかの方針の案も作って並べる
//! - 進み具合（暫定解）の読み取りと、途中で止める操作は [`AdjustControl`]
//! - 解けなければ、続けて原因と対策を調べる（[`crate::diagnosis`]、T-507）
//!
//! trace: T-503, T-504, T-505, T-506, T-507, T-508

use crate::api::ApiResult;
use crate::diagnosis::{explain, relax_texts, DiagnosisView};
use crate::network::Network;
use crate::proposal::{relax, Base, Draft, ProposalView, Proposals, Relax};
use crate::runpath::line_steps;
use crate::stock::StockData;
use crate::timetable::{check_order, err, line_stations, train_dyn, LineStation, TimetableData};
use rail_core::CancelToken;
use rail_opt::global::{optimize, station_overloads, GlobalLimits, GlobalStatus, Incumbent, Problem};
use rail_opt::MilpSolver;
use rail_timetable::repair::{
    auto_adjust, Outcome, Policy, RSection, RStation, RTrain, RepairParams, Schedule,
};
use rail_timetable::{StopKind, TimeMs};
use rail_track::SegmentId;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

/// 解き方。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    /// 局所修復で解き、だめなら全体最適化
    Auto,
    Local,
    Global,
}

/// 調整の設定（T-505、DES-06 §5.4）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdjustSettings {
    pub policy: Policy,
    pub method: Method,
    /// 1回の待機の上限 [s]
    pub max_wait_s: i64,
    /// 通過予定の駅に運転停車を足してよい
    pub allow_new_stops: bool,
    /// 始発の発車を繰り下げてよい
    pub allow_origin_delay: bool,
    /// 番線を変えてよい
    pub allow_track_change: bool,
    /// 全体最適化の時間の上限 [s]（5〜600）
    pub time_limit_s: f64,
}

impl Default for AdjustSettings {
    fn default() -> Self {
        Self {
            policy: Policy::ExpressFirst,
            method: Method::Auto,
            max_wait_s: 600,
            allow_new_stops: true,
            allow_origin_delay: true,
            allow_track_change: true,
            time_limit_s: 30.0,
        }
    }
}

impl AdjustSettings {
    fn check(&self) -> ApiResult<()> {
        if !(0..=7_200).contains(&self.max_wait_s) {
            return Err(err(501, "待機の上限は 0〜120 分にしてください"));
        }
        if !(5.0..=600.0).contains(&self.time_limit_s) {
            return Err(err(501, "時間の上限は 5〜600 秒にしてください"));
        }
        Ok(())
    }
    fn params(&self) -> RepairParams {
        RepairParams {
            policy: self.policy,
            max_wait_ms: self.max_wait_s * 1000,
            allow_new_stops: self.allow_new_stops,
            allow_origin_delay: self.allow_origin_delay,
            allow_track_change: self.allow_track_change,
            ..RepairParams::default()
        }
    }
}

/// 自動調整の結果の説明。
#[derive(Debug, Clone, Default, Serialize)]
pub struct AdjustReport {
    /// 解けたか（駅間の競合がなくなった）
    pub solved: bool,
    /// 比べて採った案・大きく変えた列車（日本語）
    pub steps: Vec<String>,
    /// 評価関数 J
    pub j: Option<f64>,
    /// 変えた列車の数
    pub changed: usize,
    pub reason: Option<String>,
    /// 使った方法（全体最適化なら true）
    pub global: bool,
    /// 最適と示せた
    pub optimal: bool,
    /// 終着の遅れの合計・最大 [s]
    pub delay_s: f64,
    pub max_delay_s: f64,
    pub elapsed_ms: u64,
    /// 途中で止めた
    pub stopped: bool,
    /// MILP を解いたソルバ（`cp-sat`・`highs`）と回数。全体最適化で MILP を使わなければ None・0
    pub solver: Option<&'static str>,
    pub milps: u64,
    /// 解けなかったときの原因と対策の候補
    pub diagnosis: Option<DiagnosisView>,
}

// ---- 進み具合と停止 ----

/// 計算中の進み具合。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct AdjustProgress {
    pub running: bool,
    /// 全体最適化の暫定解（局所修復の間は None）
    pub best: Option<Incumbent>,
    pub time_limit_s: f64,
    /// 解けなかったので、原因を調べている
    pub diagnosing: bool,
}

#[derive(Default)]
struct Running {
    diagnosing: bool,
    cancel: CancelToken,
    discard: bool,
    best: Option<Incumbent>,
    time_limit_s: f64,
}

/// 実行中の調整（同時に1つだけ）と、できた変更案。
#[derive(Default)]
pub struct AdjustControl {
    run: Mutex<Option<Running>>,
    proposals: Mutex<Proposals>,
}

impl AdjustControl {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Running>> {
        match self.run.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }
    pub(crate) fn proposals(&self) -> std::sync::MutexGuard<'_, Proposals> {
        match self.proposals.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }
    pub fn progress(&self) -> AdjustProgress {
        let g = self.lock();
        AdjustProgress {
            running: g.is_some(),
            best: g.as_ref().and_then(|r| r.best),
            time_limit_s: g.as_ref().map_or(0.0, |r| r.time_limit_s),
            diagnosing: g.as_ref().is_some_and(|r| r.diagnosing),
        }
    }
    /// 止める。`keep` ならそこまでの最も良い案を使い、そうでなければ何も変えない。
    pub fn stop(&self, keep: bool) -> bool {
        match self.lock().as_mut() {
            Some(r) => {
                r.discard |= !keep;
                r.cancel.cancel();
                true
            }
            None => false,
        }
    }
    fn begin(&self, time_limit_s: f64) -> ApiResult<CancelToken> {
        let mut g = self.lock();
        if g.is_some() {
            return Err(err(501, "別の自動調整が動いています"));
        }
        let r = Running {
            time_limit_s,
            ..Running::default()
        };
        let c = r.cancel.clone();
        *g = Some(r);
        Ok(c)
    }
    fn better(&self, x: Incumbent) {
        if let Some(r) = self.lock().as_mut() {
            r.best = Some(x);
        }
    }
    fn diagnosing(&self) {
        if let Some(r) = self.lock().as_mut() {
            r.diagnosing = true;
            r.best = None;
        }
    }
    fn discarded(&self) -> bool {
        self.lock().as_ref().is_some_and(|r| r.discard)
    }
}

/// 計算が終わったら（途中で失敗しても）実行中の印を消す。
struct Finish<'a>(&'a AdjustControl);
impl Drop for Finish<'_> {
    fn drop(&mut self) {
        *self.0.lock() = None;
    }
}

// ---- 問題に直す ----

#[derive(Clone)]
pub(crate) struct LineProblem {
    pub(crate) pb: Problem,
    pub(crate) ls: Vec<LineStation>,
    /// 駅ごとの本線の線路（番線として代表する1本）
    main: Vec<Option<i64>>,
    /// 駅ごとの本線でない番線
    loops: Vec<Vec<i64>>,
    numbers: BTreeMap<i64, String>,
    /// 人が番線を固定した停車（列車, 駅の並びでの位置）
    pub(crate) hard: BTreeSet<(i64, usize)>,
}

impl LineProblem {
    pub(crate) fn number(&self, id: i64) -> String {
        self.numbers.get(&id).cloned().unwrap_or_default()
    }
    pub(crate) fn station(&self, i: usize) -> String {
        self.ls.get(i).map(|s| s.name.clone()).unwrap_or_default()
    }
}

fn line_problem(
    d: &TimetableData,
    net: &Network,
    stock: Option<&StockData>,
    line_id: i64,
    set: &AdjustSettings,
) -> ApiResult<LineProblem> {
    let ls = line_stations(net, line_id)?;
    if ls.len() < 2 {
        return Err(err(501, "路線に駅が2つ以上必要です"));
    }
    let on_line: BTreeSet<SegmentId> = line_steps(net, line_id, false)
        .map(|v| v.iter().map(|x| x.seg).collect())
        .unwrap_or_default();
    let main: Vec<Option<i64>> = ls
        .iter()
        .map(|s| {
            s.tracks
                .iter()
                .map(|x| x.0)
                .find(|x| on_line.contains(&SegmentId::new(*x)))
        })
        .collect();
    // 駅の中で本線が何本かの線路に分かれていても、番線としては1本に数える
    let loops: Vec<Vec<i64>> = ls
        .iter()
        .map(|s| {
            s.tracks
                .iter()
                .map(|x| x.0)
                .filter(|x| !on_line.contains(&SegmentId::new(*x)))
                .collect()
        })
        .collect();
    let idx: BTreeMap<i64, usize> = ls.iter().enumerate().map(|(i, s)| (s.id, i)).collect();
    let mut trains = Vec::new();
    let mut tracks = Vec::new();
    let mut hard = BTreeSet::new();
    for t in d.trains.values() {
        let st: Option<Vec<usize>> = t.stops.iter().map(|s| idx.get(&s.station).copied()).collect();
        let Some(st) = st else { continue };
        let contiguous = st.windows(2).all(|w| w[0].abs_diff(w[1]) == 1);
        let mono = st.windows(2).all(|w| w[1] > w[0]) || st.windows(2).all(|w| w[1] < w[0]);
        if st.len() < 2 || !contiguous || !mono {
            continue;
        }
        let time = |k: usize| {
            let s = &t.stops[k];
            (s.arr.or(s.dep), s.dep.or(s.arr))
        };
        let run: Option<Vec<TimeMs>> = (0..st.len() - 1)
            .map(|k| match (time(k).1, time(k + 1).0) {
                (Some(a), Some(b)) if b >= a => Some(b - a),
                _ => None,
            })
            .collect();
        let Some(run) = run else { continue };
        let dwell: Vec<Option<TimeMs>> = t
            .stops
            .iter()
            .enumerate()
            .map(|(k, s)| match (k, s.kind, s.arr, s.dep) {
                (0, ..) => None,
                (_, StopKind::Pass, ..) => None,
                (_, _, Some(a), Some(dp)) if dp >= a => Some(dp - a),
                _ => None,
            })
            .collect();
        for (k, s) in t.stops.iter().enumerate() {
            let fixed = if s.track_pinned {
                hard.insert((t.id, k));
                s.track.or(main[st[k]])
            } else if t.no_auto || !set.allow_track_change {
                s.track.or(main[st[k]])
            } else {
                None
            };
            tracks.extend(fixed.map(|x| (t.id, k, x)));
        }
        trains.push(RTrain {
            id: t.id,
            weight: d.kinds.get(&t.kind_id).map_or(1.0, |k| k.priority.max(0.1)),
            down: st[1] > st[0],
            stations: st,
            dep_ms: t.stops[0].dep.unwrap_or(0),
            run_ms: run,
            dwell_ms: dwell,
            pinned: t.no_auto || t.stops.iter().any(|s| s.time_pinned),
        });
    }
    if trains.is_empty() {
        return Err(err(501, "この路線の駅を通る列車がありません"));
    }
    if let Some(st) = stock {
        for rt in &trains {
            if let Some(rec) = d.trains.get(&rt.id) {
                check_order(st, rec)?;
            }
        }
    }
    Ok(LineProblem {
        pb: Problem {
            stations: ls
                .iter()
                .zip(main.iter().zip(&loops))
                .map(|(s, (m, l))| RStation {
                    id: s.id,
                    tracks: (usize::from(m.is_some()) + l.len()).min(255) as u8,
                })
                .collect(),
            // 路線は1本の線路（複線は平行する別の路線）なので、駅間はすべて単線・駅間1閉塞として扱う
            sections: vec![RSection { single: true }; ls.len() - 1],
            trains,
            params: set.params(),
            main: main.clone(),
            tracks,
        },
        numbers: d.trains.iter().map(|(id, t)| (*id, t.number.clone())).collect(),
        ls,
        main,
        loops,
        hard,
    })
}

// ---- 解く ----

struct Solved {
    schedule: Option<Schedule>,
    report: AdjustReport,
    /// 全体最適化で入らなかった列車
    unplaced: Vec<i64>,
    /// 全体最適化に切り替えたときの、局所修復で解けなかった所
    first: Option<String>,
}

impl Solved {
    /// 解けていなければ、原因と対策を調べて足す。
    fn explain(
        &mut self,
        d: &TimetableData,
        lp: &LineProblem,
        set: &AdjustSettings,
        solver: &dyn MilpSolver,
        cancel: &CancelToken,
    ) {
        if self.schedule.is_some() {
            return;
        }
        let g = explain(d, lp, set, &self.unplaced, solver, cancel);
        // 矛盾が分かったら、局所修復がつまずいた所は要らない
        if g.as_ref().is_none_or(|g| g.conflicts.is_empty()) {
            if let (Some(r), Some(why)) = (&mut self.report.reason, &self.first) {
                *r = format!("{r}（はじめに解けなかった所：{why}）");
            }
        }
        self.report.diagnosis = g;
    }
}

fn local(lp: &LineProblem) -> Solved {
    let pb = &lp.pb;
    let mut r = AdjustReport::default();
    match auto_adjust(&pb.stations, &pb.sections, &pb.trains, &pb.params) {
        Outcome::Partial { mut reason, steps } => {
            for (id, num) in lp.numbers.iter().rev() {
                reason = reason.replace(&format!("#{id}"), num);
            }
            r.reason = Some(reason);
            r.steps = steps
                .iter()
                .map(|x| {
                    format!(
                        "{}–{}：{} を先に",
                        lp.station(x.section),
                        lp.station(x.section + 1),
                        lp.number(x.chosen.first)
                    )
                })
                .collect();
            Solved {
                schedule: None,
                report: r,
                unplaced: Vec::new(),
                first: None,
            }
        }
        Outcome::Solved { schedule, steps } => {
            r.steps = steps
                .iter()
                .map(|x| {
                    let other = if x.chosen.first == x.trains[0] {
                        x.trains[1]
                    } else {
                        x.trains[0]
                    };
                    let opts = x
                        .options
                        .iter()
                        .map(|(f, j)| format!("{} 先 J={j:.1}", lp.number(*f)))
                        .collect::<Vec<_>>()
                        .join("、");
                    format!(
                        "{}–{}：{} を先に通し、{} が待つ（{opts}）",
                        lp.station(x.section),
                        lp.station(x.section + 1),
                        lp.number(x.chosen.first),
                        lp.number(other)
                    )
                })
                .collect();
            Solved {
                schedule: Some(schedule),
                report: r,
                unplaced: Vec::new(),
                first: None,
            }
        }
    }
}

/// 全体最適化の結果の説明に出す、遅れの大きい列車の数
const WORST: usize = 10;

fn global(
    lp: &LineProblem,
    set: &AdjustSettings,
    solver: &dyn MilpSolver,
    cancel: &CancelToken,
    on_better: &mut dyn FnMut(Incumbent),
) -> Solved {
    let g = optimize(
        &lp.pb,
        solver,
        GlobalLimits {
            time_limit_s: Some(set.time_limit_s),
            ..GlobalLimits::default()
        },
        cancel,
        on_better,
    );
    let mut r = AdjustReport {
        global: true,
        optimal: g.status == GlobalStatus::Optimal,
        elapsed_ms: g.elapsed_ms,
        stopped: g.cancelled,
        solver: (g.milps > 0).then(|| solver.name()),
        milps: g.milps,
        ..AdjustReport::default()
    };
    match &g.best {
        Some(s) => {
            let mut late: Vec<(i64, TimeMs)> = s.delay_ms.iter().map(|(i, d)| (*i, *d)).collect();
            late.retain(|x| x.1 > 0);
            late.sort_by_key(|x| (-x.1, x.0));
            r.steps = late
                .iter()
                .take(WORST)
                .map(|(id, d)| {
                    let stops = s.times.get(id).map_or(0, |t| t.new_stops.len());
                    let extra = if stops > 0 {
                        format!("、運転停車を {stops} 回足す")
                    } else {
                        String::new()
                    };
                    format!("列車 {}：終着が {} 遅れる{extra}", lp.number(*id), hm(*d))
                })
                .collect();
            if late.len() > WORST {
                r.steps.push(format!("ほか {} 本が遅れる", late.len() - WORST));
            }
        }
        None => {
            let names: Vec<String> = g.unplaced.iter().take(5).map(|i| lp.number(*i)).collect();
            let more = if g.unplaced.len() > 5 { " など" } else { "" };
            r.reason = Some(if g.status == GlobalStatus::Infeasible {
                "いまの固定・待機の上限・変更の許可では、競合のないダイヤは作れません".into()
            } else if g.cancelled {
                "止めるまでに、競合のないダイヤは見つかりませんでした".into()
            } else {
                format!(
                    "{} 秒では競合のないダイヤが見つかりませんでした（入らない列車 {} 本：{}{more}）",
                    set.time_limit_s,
                    g.unplaced.len(),
                    names.join("・")
                )
            });
        }
    }
    Solved {
        schedule: g.best,
        report: r,
        unplaced: g.unplaced,
        first: None,
    }
}

pub(crate) fn hm(ms: TimeMs) -> String {
    let s = ms / 1000;
    if s < 60 {
        format!("{s} 秒")
    } else if s % 60 == 0 {
        format!("{} 分", s / 60)
    } else {
        format!("{} 分 {} 秒", s / 60, s % 60)
    }
}

fn solve(
    lp: &LineProblem,
    set: &AdjustSettings,
    solver: &dyn MilpSolver,
    cancel: &CancelToken,
    on_better: &mut dyn FnMut(Incumbent),
) -> Solved {
    let t0 = std::time::Instant::now();
    // 自動：列車がとても多いと局所修復（1件ずつ直す）は時間がかかるので、はじめから全体最適化にする
    let many = set.method == Method::Auto && lp.pb.trains.len() > LOCAL_MAX;
    let mut out = if set.method == Method::Global || many {
        global(lp, set, solver, cancel, on_better)
    } else {
        let a = local(lp);
        let why = match &a.schedule {
            None => a.report.reason.clone(),
            Some(s) => station_overloads(&lp.pb, s)
                .first()
                .map(|(j, _)| format!("局所の案では {} に列車が入りきりません", lp.station(*j))),
        };
        match why {
            Some(why) if set.method == Method::Auto && !cancel.is_cancelled() => {
                let mut b = global(lp, set, solver, cancel, on_better);
                if b.schedule.is_some() {
                    b.report
                        .steps
                        .insert(0, format!("局所修復では解けず、全体最適化に切り替え（{why}）"));
                }
                b.first = Some(why);
                b
            }
            _ => a,
        }
    };
    let r = &mut out.report;
    r.elapsed_ms = t0.elapsed().as_millis() as u64;
    if let Some(s) = &out.schedule {
        r.j = Some(s.j);
        r.delay_s = s.delay_ms.values().sum::<i64>() as f64 / 1000.0;
        r.max_delay_s = s.delay_ms.values().max().copied().unwrap_or(0) as f64 / 1000.0;
        r.solved = true;
    }
    out
}

/// 「自動」で局所修復から始める列車の数の上限
const LOCAL_MAX: usize = 200;

// ---- 書き戻す ----

/// 番線を選ぶ停車：着・発と、試す順の番線
struct Berth {
    id: i64,
    k: usize,
    arr: TimeMs,
    dep: TimeMs,
    order: Vec<i64>,
}

impl Berth {
    /// 番線 `x` が、前後に `gap` をあけて空いているか
    fn clear(&self, x: i64, taken: &[(i64, TimeMs, TimeMs)], gap: TimeMs) -> bool {
        !taken
            .iter()
            .any(|&(y, a, d)| y == x && self.arr < d.max(a + 1) + gap && a < self.dep.max(self.arr + 1) + gap)
    }
}

/// 番線の選び直しで試す回数の上限（在線が重なるひとまとまりごと）
const TRIES: usize = 20_000;

/// 在線が重なるひとまとまりの列車の番線を、どれも重ならないように選ぶ（好みの順に試し、行き詰まったら
/// 前の列車を選び直す）。`taken` には、選べたときだけ足す。
fn assign(list: &[Berth], taken: &mut Vec<(i64, TimeMs, TimeMs)>, gap: TimeMs) -> Option<Vec<i64>> {
    let base = taken.len();
    let mut next = vec![0_usize; list.len()];
    let mut i = 0;
    for _ in 0..TRIES {
        let Some(b) = list.get(i) else {
            return Some(taken[base..].iter().map(|x| x.0).collect());
        };
        let found = (next[i]..b.order.len()).find(|&n| b.clear(b.order[n], taken, gap));
        if let Some(n) = found {
            taken.push((b.order[n], b.arr, b.dep));
            next[i] = n + 1;
            i += 1;
        } else {
            next[i] = 0;
            if i == 0 {
                break;
            }
            i -= 1;
            taken.pop();
        }
    }
    taken.truncate(base);
    None
}

/// 番線を選び直す停車：（着, 列車, 位置, 発, 待つか）
type Choice = (TimeMs, i64, usize, TimeMs, bool);

/// 番線を選ぶときに、前後の列車とあける時間
const TRACK_GAP_MS: TimeMs = 30_000;

/// 解いた時刻をダイヤに書く。変えた列車の数を返す。
fn apply(
    d: &mut TimetableData,
    net: &Network,
    stock: Option<&StockData>,
    lp: &LineProblem,
    schedule: &Schedule,
) -> Result<usize, String> {
    let max_t = 48 * rail_timetable::time::HOUR;
    for rt in &lp.pb.trains {
        let dep0 = schedule
            .times
            .get(&rt.id)
            .and_then(|tm| tm.dep.first().copied().flatten())
            .unwrap_or(0);
        if !(0..max_t).contains(&dep0) {
            return Err(format!(
                "列車 {} の発車時刻が 0:00〜47:59 を外れます",
                lp.number(rt.id)
            ));
        }
    }
    let before = d.trains.clone();
    // 番線を選び直す停車（駅ごと）
    let mut choose: BTreeMap<usize, Vec<Choice>> = BTreeMap::new();
    // 番線が決まっている列車：駅ごとの（番線, 着, 発）
    let mut used: BTreeMap<usize, Vec<(i64, TimeMs, TimeMs)>> = BTreeMap::new();
    for rt in &lp.pb.trains {
        let (Some(tm), Some(rec)) = (schedule.times.get(&rt.id), d.trains.get_mut(&rt.id)) else {
            continue;
        };
        let n = rec.stops.len();
        for (k, s) in rec.stops.iter_mut().enumerate() {
            let j = rt.stations[k];
            if tm.new_stops.contains(&k) {
                s.kind = StopKind::OperationalStop;
            }
            if k == 0 {
                s.dep = tm.dep[0];
            } else if k + 1 == n {
                s.arr = tm.arr[k];
            } else if s.kind == StopKind::Pass {
                s.dep = tm.dep[k];
            } else {
                s.arr = tm.arr[k];
                s.dep = tm.dep[k];
                // 停車時間が変わった所だけ、停車時間の指定を書き換える
                if let (Some(a), Some(dp)) = (s.arr, s.dep) {
                    if rt.dwell_ms[k] != Some(dp - a) {
                        s.min_dwell_s = Some(((dp - a) / 1000).max(0) as u32);
                    }
                }
            }
            let (Some(a), Some(dp)) = (tm.arr[k].or(tm.dep[k]), tm.dep[k].or(tm.arr[k])) else {
                continue;
            };
            let middle = k > 0 && k + 1 < n;
            // 「自動調整で変えない」列車は、番線も変えない（ほかの列車がよける。AC-06-5）
            let movable = !rec.no_auto && !s.track_pinned && lp.pb.params.allow_track_change;
            if middle && s.kind != StopKind::Pass && movable {
                let waits = tm.new_stops.contains(&k)
                    || tm.refuge.contains(&k)
                    || (dp - a > rt.dwell_ms[k].unwrap_or(0) && s.track.is_none());
                choose.entry(j).or_default().push((a, rt.id, k, dp, waits));
            } else if let Some(x) = s.track.or(lp.main[j]) {
                used.entry(j).or_default().push((x, a, dp));
            }
        }
    }
    for (j, mut list) in choose {
        list.sort_unstable();
        let taken = used.entry(j).or_default();
        let main = lp.main[j];
        let mut berths = Vec::new();
        for (arr, id, k, dep, waits) in list {
            let Some(rec) = d.trains.get(&id) else { continue };
            let compat = stock.map(|st| train_dyn(st, rec).0);
            let fits = |x: i64| {
                compat.as_ref().is_none_or(|c| {
                    net.effective_attrs(SegmentId::new(x))
                        .is_some_and(|at| at.check(c).is_ok())
                })
            };
            let cur = rec.stops[k].track.or(main);
            let loops = lp.loops[j].iter().copied();
            // 待つ列車は本線でない番線から、ほかは今の番線から探す（空きがなければ本線も候補にする）
            let all: Vec<i64> = if waits {
                loops.chain(cur).chain(main).collect()
            } else {
                cur.into_iter().chain(loops).chain(main).collect()
            };
            let mut order: Vec<i64> = Vec::new();
            for x in all {
                if !order.contains(&x) && (Some(x) == cur || fits(x)) {
                    order.push(x);
                }
            }
            if !order.is_empty() {
                berths.push(Berth {
                    id,
                    k,
                    arr,
                    dep,
                    order,
                });
            }
        }
        // 在線の時間が離れている所で分けて、まとまりごとに選ぶ
        let mut rest = berths.as_slice();
        while !rest.is_empty() {
            let mut end = TimeMs::MIN;
            let n = rest
                .iter()
                .position(|b| {
                    let split = end != TimeMs::MIN && b.arr >= end + TRACK_GAP_MS;
                    end = end.max(b.dep).max(b.arr + 1);
                    split
                })
                .unwrap_or(rest.len());
            let (group, tail) = rest.split_at(n);
            rest = tail;
            let picked = assign(group, taken, TRACK_GAP_MS)
                .or_else(|| assign(group, taken, 0))
                .unwrap_or_else(|| {
                    // 重ならない選び方がない：列車ごとに、空いている番線か好みのはじめの番線
                    let mut out = Vec::new();
                    for b in group {
                        let x = b.order.iter().copied().find(|&x| b.clear(x, taken, 0));
                        let x = x.unwrap_or(b.order[0]);
                        taken.push((x, b.arr, b.dep));
                        out.push(x);
                    }
                    out
                });
            for (b, x) in group.iter().zip(picked) {
                if let Some(s) = d.trains.get_mut(&b.id).and_then(|t| t.stops.get_mut(b.k)) {
                    if Some(x) != s.track.or(main) {
                        s.track = Some(x);
                    }
                }
            }
        }
    }
    Ok(d.trains
        .iter()
        .filter(|(id, t)| before.get(id) != Some(t))
        .count())
}

/// 路線 `line_id` の駅を連続して通る列車を調整し、`d` に当てる（変更案として作る場合は [`run_adjust`]）。
pub fn adjust_line(
    d: &mut TimetableData,
    net: &Network,
    stock: Option<&StockData>,
    line_id: i64,
    set: &AdjustSettings,
    solver: &dyn MilpSolver,
) -> ApiResult<(String, AdjustReport)> {
    set.check()?;
    let lp = line_problem(d, net, stock, line_id, set)?;
    let cancel = CancelToken::new();
    let mut s = solve(&lp, set, solver, &cancel, &mut |_| {});
    s.explain(d, &lp, set, solver, &cancel);
    Ok(commit(d, net, stock, &lp, s))
}

fn commit(
    d: &mut TimetableData,
    net: &Network,
    stock: Option<&StockData>,
    lp: &LineProblem,
    s: Solved,
) -> (String, AdjustReport) {
    let mut r = s.report;
    if let Some(sch) = &s.schedule {
        match apply(d, net, stock, lp, sch) {
            Ok(n) => {
                r.changed = n;
                let how = if r.global {
                    "全体最適化"
                } else {
                    "自動調整"
                };
                return (format!("{how}（列車 {n} 本）"), r);
            }
            Err(e) => {
                r = AdjustReport {
                    reason: Some(e),
                    ..AdjustReport::default()
                };
            }
        }
    }
    ("自動調整（変更なし）".into(), r)
}

// ---- 変更案を作る ----

/// 局所修復がこれより早く解けたら、ほかの方針の案も作る [ms]
const ALT_MS: u64 = 2_000;

fn policy_name(p: Policy) -> &'static str {
    match p {
        Policy::ExpressFirst => "急行列車優先",
        Policy::FirstCome => "先着列車優先",
        Policy::MinDelay => "遅れの合計を最小に",
    }
}

/// ほかの方針での局所修復の案（駅に入りきらないものは除く）。
fn alternatives(
    lp: &LineProblem,
    set: &AdjustSettings,
    main: &Solved,
    solver: &dyn MilpSolver,
    cancel: &CancelToken,
) -> Vec<(AdjustSettings, LineProblem, Solved)> {
    if main.schedule.is_none() || main.report.global || main.report.elapsed_ms > ALT_MS {
        return Vec::new();
    }
    [Policy::ExpressFirst, Policy::FirstCome, Policy::MinDelay]
        .into_iter()
        .filter(|p| *p != set.policy && !cancel.is_cancelled())
        .filter_map(|policy| {
            let alt = AdjustSettings {
                policy,
                method: Method::Local,
                ..set.clone()
            };
            let mut lp = lp.clone();
            lp.pb.params = alt.params();
            let s = solve(&lp, &alt, solver, cancel, &mut |_| {});
            let fits = s
                .schedule
                .as_ref()
                .is_some_and(|x| station_overloads(&lp.pb, x).is_empty());
            fits.then_some((alt, lp, s))
        })
        .collect()
}

#[derive(Debug, Clone, Deserialize)]
pub struct AdjustInput {
    pub line_id: i64,
    #[serde(flatten)]
    pub settings: AdjustSettings,
    /// 先に当てる対策（解けなかったときの候補から選んだもの）
    #[serde(default)]
    pub relax: Vec<Relax>,
}

/// 自動調整の結果。ダイヤはまだ変えていない。
#[derive(Debug, Clone, Serialize)]
pub struct AdjustView {
    pub report: AdjustReport,
    /// 並べて比べる変更案（良い順。前の実行の案も、ダイヤが同じなら残る）
    pub proposals: Vec<ProposalView>,
    /// 今回の設定での案
    pub pick: Option<u64>,
    /// 当てた対策
    pub relaxed: Vec<String>,
}

/// 自動調整を計算し、変更案を作る。プロジェクトには書き込まない（採用は [`crate::proposal::run_accept`]）。
pub fn run_adjust(
    w: &crate::Writer,
    ctl: &AdjustControl,
    solver: &dyn MilpSolver,
    i: AdjustInput,
) -> ApiResult<AdjustView> {
    i.settings.check()?;
    let cancel = ctl.begin(i.settings.time_limit_s)?;
    let _finish = Finish(ctl);
    let base = Arc::new(w.call(|st| Base::load(st))??);
    ctl.proposals().keep_only(&base, i.line_id);
    let (mut from, mut set) = (base.old.clone(), i.settings.clone());
    relax(&mut from, &mut set, &i.relax)?;
    if !i.relax.is_empty() && set.method == Method::Auto {
        // 対策の候補は最も良い待ち方の J を出しているので、それと同じ解き方にする
        set.method = Method::Global;
    }
    set.check()?;
    let (net, stock) = (&base.net, Some(&base.stock));
    let lp = line_problem(&from, net, stock, i.line_id, &set)?;
    let relaxed = relax_texts(&base.old, &lp, &i.relax);
    let mut solved = solve(&lp, &set, solver, &cancel, &mut |x| ctl.better(x));
    if solved.schedule.is_none() && !cancel.is_cancelled() {
        ctl.diagnosing();
        solved.explain(&from, &lp, &set, solver, &cancel);
    }
    let others = alternatives(&lp, &set, &solved, solver, &cancel);
    let mut drafts = Vec::new();
    let mut report = None;
    if ctl.discarded() {
        report = Some(AdjustReport {
            reason: Some("中止しました（ダイヤは変えていません）".into()),
            stopped: true,
            ..AdjustReport::default()
        });
    } else {
        for (set, lp, s) in std::iter::once((set.clone(), lp, solved)).chain(others) {
            let mut new = from.clone();
            let schedule = s.schedule.clone();
            let mut r = commit(&mut new, net, stock, &lp, s).1;
            if r.solved {
                r.changed = (base.old.trains.iter())
                    .filter(|(id, t)| new.trains.get(id) != Some(t))
                    .count();
            }
            report.get_or_insert_with(|| r.clone());
            if let (Some(schedule), true) = (schedule, r.solved) {
                let how = if r.global {
                    "全体最適化"
                } else {
                    "局所修復"
                };
                drafts.push(Draft {
                    title: format!("{}・{how}", policy_name(set.policy)),
                    relaxed: relaxed.clone(),
                    new,
                    plan: lp.pb.trains,
                    schedule,
                    report: r,
                });
            }
        }
    }
    let mut pick = None;
    if !drafts.is_empty() {
        let mine = base.clone();
        if !w.call(move |st| ApiResult::Ok(Base::load(st)?.same(&mine)))?? {
            return Err(err(
                508,
                "自動調整の計算の間にダイヤ・線路・編成が変わったので、結果を使いませんでした。もう一度実行してください",
            ));
        }
        let mut g = ctl.proposals();
        // はじめの案が、今回の設定での案
        for (k, x) in drafts.into_iter().enumerate() {
            let main = report.as_ref().is_some_and(|r| r.solved) && k == 0;
            let id = g.add(&base, i.line_id, x);
            if main {
                pick = id;
            }
        }
        g.rank(&set.params(), pick);
    }
    let proposals = ctl.proposals().views();
    Ok(AdjustView {
        report: report.unwrap_or_default(),
        proposals,
        pick,
        relaxed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn berth(id: i64, arr: TimeMs, dep: TimeMs, order: &[i64]) -> Berth {
        Berth {
            id,
            k: 1,
            arr,
            dep,
            order: order.to_vec(),
        }
    }

    /// 後の列車が動かせない列車とぶつかるなら、前の列車の番線を選び直す
    #[test]
    fn assign_goes_back_when_stuck() {
        // 番線1には 200 から動かせない列車がいる。2本目は番線2しか使えないので、1本目は好みの2を譲る
        let list = [berth(1, 0, 150, &[2, 1]), berth(2, 100, 300, &[1, 2])];
        let mut taken = vec![(1, 200, 400)];
        assert_eq!(assign(&list, &mut taken, 0), Some(vec![1, 2]));
        assert_eq!(taken.len(), 3);
        // 選び方がなければ、何も足さない
        let list = [berth(1, 0, 250, &[2, 1]), berth(2, 100, 300, &[1, 2])];
        let mut taken = vec![(1, 200, 400)];
        assert_eq!(assign(&list, &mut taken, 0), None);
        assert_eq!(taken, [(1, 200, 400)]);
    }
}
