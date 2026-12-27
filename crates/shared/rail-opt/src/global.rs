//! ダイヤの全体最適化（DES-06 §6、T-506）：挿入法で実行可能解を作り、LNS（大近傍探索）で良くする。
//!
//! 局所修復（`rail_timetable::repair`）と同じモデル（駅と駅間、評価関数 J、固定・待機の上限・変更の許可）
//! を、全列車の先後をまとめて決め直して解く。
//!
//! 1. **小さい問題**：0-1 変数が [`GlobalLimits::max_binaries`] 以下なら、全列車の MILP を1回で解く
//!    （最適と示せれば [`GlobalStatus::Optimal`]）
//! 2. **実行可能解**：列車を1本ずつ、ほかの列車の占有のすき間に入れる（[`State::insert`]）。入らない
//!    列車があれば、じゃまな列車を外して入れ直す
//! 3. **LNS**：遅れの大きい列車とその周りの数本を外し、順を変えて入れ直す。行き詰まったら、外した
//!    数本だけの部分 MILP を [`MilpSolver`] で解く。良くなるたびに暫定解を知らせる（OPT-016）
//!
//! 止まるのは、時間の上限・反復の上限・しばらく良くならない・中断のどれか。`time_limit_s` を None に
//! すれば、同じ入力とシードで同じ結果になる（DES-06 §6.3）。
//!
//! 駅の容量（同時にいる列車 ≤ 着発線の数、同じ番線に固定した列車は重ならない）も守る。局所修復は
//! これを見ないので、[`station_overloads`] で確かめて、あふれていれば全体最適化に切り替える。
//!
//! 複線の駅間を含む問題は、全列車の MILP（1.）だけで解く（挿入法は単線の駅間だけ）。
//!
//! trace: T-505, T-506

use crate::model::{MilpModel, Sense, SolveLimits, SolveStatus, VarKind};
use crate::MilpSolver;
use rail_core::CancelToken;
use rail_timetable::repair::{
    evaluate, planned, schedule, weight, Decision, Policy, RSection, RStation, RTimes, RTrain, RepairParams,
    Schedule,
};
use rail_timetable::TimeMs;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

/// 全体最適化の問題。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Problem {
    pub stations: Vec<RStation>,
    pub sections: Vec<RSection>,
    pub trains: Vec<RTrain>,
    pub params: RepairParams,
    /// 駅ごとの本線の番線（通過列車が使う）。空なら番線の重なりは数だけ見る
    #[serde(default)]
    pub main: Vec<Option<i64>>,
    /// 番線を固定した停車（列車, 列車の駅の並びでの位置, 番線）
    #[serde(default)]
    pub tracks: Vec<(i64, usize, i64)>,
}

/// 計算の制限。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GlobalLimits {
    /// 時間の上限 [s]（None なら反復だけで止める＝結果が毎回同じ）
    pub time_limit_s: Option<f64>,
    /// 反復の上限
    pub max_rounds: u64,
    /// この回数続けて良くならなければ止める
    pub stall_rounds: u64,
    pub seed: u64,
    /// MILP の相対ギャップ（DES-06 §6.2 の既定 2%。小さい問題の全体の MILP は 0）
    pub mip_rel_gap: f64,
    /// 1回の MILP の 0-1 変数の上限
    pub max_binaries: usize,
    /// 最初の実行可能解で止める（解けるかどうかだけを知りたいとき。T-507 の診断）
    pub first_feasible: bool,
}

impl Default for GlobalLimits {
    fn default() -> Self {
        Self {
            time_limit_s: Some(30.0),
            max_rounds: u64::MAX,
            stall_rounds: 20_000,
            seed: 1,
            mip_rel_gap: 0.02,
            max_binaries: 500,
            first_feasible: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GlobalStatus {
    /// 最適と示せた（小さい問題だけ）
    Optimal,
    /// 実行可能解（制限の中で最も良いもの）
    Feasible,
    /// 解がないと示せた
    Infeasible,
    /// 制限の中で実行可能解が見つからなかった
    NoSolution,
}

/// 途中経過（暫定解）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Incumbent {
    /// 評価関数 J（入っていない列車は数えない）
    pub j: f64,
    /// 終着の遅れの合計 [s]
    pub delay_s: f64,
    /// まだ入っていない列車の数（0 なら実行可能解）
    pub unplaced: usize,
    pub rounds: u64,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GlobalResult {
    pub status: GlobalStatus,
    pub best: Option<Schedule>,
    pub rounds: u64,
    /// 解いた部分 MILP の数
    pub milps: u64,
    pub elapsed_ms: u64,
    pub cancelled: bool,
    /// 解がないときに入らなかった列車
    pub unplaced: Vec<i64>,
}

// ---- 駅の容量 ----

fn gcd(a: TimeMs, b: TimeMs) -> TimeMs {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// 通過列車が番線を使う時間。これがほかの列車の時刻を決めることがあるので、端数の出ない 1 秒にする
const PASS_MS: TimeMs = 1_000;

/// 駅の滞在。`[a, d]`（通過は a = d）。
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stay {
    a: TimeMs,
    d: TimeMs,
    idx: usize,
    req: Option<i64>,
}

impl Stay {
    /// 通過も [`PASS_MS`] は番線を使う
    fn end(&self) -> TimeMs {
        self.d.max(self.a + PASS_MS)
    }
    fn hits(&self, o: &Stay) -> bool {
        self.a < o.end() && o.a < self.end()
    }
}

/// `s` を加えると容量を超えるなら、超える組（`s` を除く）を返す。
fn overload(stays: &[Stay], s: &Stay, tracks: u8) -> Option<Vec<usize>> {
    let hit: Vec<&Stay> = stays.iter().filter(|o| o.hits(s)).collect();
    if let Some(o) = hit.iter().find(|o| o.req.is_some() && o.req == s.req) {
        return Some(vec![o.idx]);
    }
    for p in hit.iter().map(|o| o.a.max(s.a)).chain([s.a]) {
        let at: Vec<usize> = hit
            .iter()
            .filter(|o| o.a <= p && p < o.end())
            .map(|o| o.idx)
            .collect();
        if at.len() >= usize::from(tracks.max(1)) {
            return Some(at);
        }
    }
    None
}

/// 駅の容量・番線の固定に反する所：（駅の添字, 列車の番号の組）。
pub fn station_overloads(pb: &Problem, s: &Schedule) -> Vec<(usize, Vec<i64>)> {
    let ix = Index::new(pb);
    let mut st: Vec<Vec<Stay>> = vec![Vec::new(); pb.stations.len()];
    let mut out = Vec::new();
    for (i, t) in pb.trains.iter().enumerate() {
        let Some(tm) = s.times.get(&t.id) else { continue };
        for k in 0..t.stations.len() {
            let (Some(a), Some(d)) = (tm.arr[k].or(tm.dep[k]), tm.dep[k].or(tm.arr[k])) else {
                continue;
            };
            let stopped = t.dwell_ms[k].is_some() || tm.new_stops.contains(&k);
            let stay = Stay {
                a,
                d,
                idx: i,
                req: ix.request(pb, i, k, stopped),
            };
            let j = t.stations[k];
            if let Some(v) = overload(&st[j], &stay, pb.stations[j].tracks) {
                let mut ids: Vec<i64> = v.iter().map(|&x| pb.trains[x].id).collect();
                ids.push(t.id);
                out.push((j, ids));
            }
            st[j].push(stay);
        }
    }
    out
}

/// 時刻が規則（運転時分・駅間の占有・待機の上限・固定・変更の許可・駅の容量）を守っているか調べ、
/// 反する所を返す（単線の駅間だけ）。最適化とは別の道で確かめるためのもの。
pub fn verify(pb: &Problem, s: &Schedule) -> Vec<String> {
    let p = &pb.params;
    let mut out = Vec::new();
    let mut occ: Vec<Vec<(TimeMs, TimeMs, i64)>> = vec![Vec::new(); pb.sections.len()];
    for t in &pb.trains {
        let Some(tm) = s.times.get(&t.id) else {
            out.push(format!("列車 {} の時刻がない", t.id));
            continue;
        };
        let n = t.stations.len();
        let mut bad = |m: &str| out.push(format!("列車 {}：{m}", t.id));
        let (Some(d0), Some(end)) = (tm.dep[0], tm.arr[n - 1]) else {
            bad("始発・終着の時刻がない");
            continue;
        };
        let wait0 = d0 - t.dep_ms;
        if wait0 < 0 || wait0 > p.max_wait_ms || (wait0 > 0 && (t.pinned || !p.allow_origin_delay)) {
            bad("始発の繰下げが許されない");
        }
        let secs = t.secs();
        for k in 0..n - 1 {
            let Some(e) = tm.dep[k] else {
                bad("発時刻がない");
                break;
            };
            let x = if k + 2 == n {
                end
            } else {
                tm.arr[k + 1].or(tm.dep[k + 1]).unwrap_or(e)
            };
            let loss = |j: usize| {
                if tm.new_stops.contains(&j) {
                    p.stop_loss_ms
                } else {
                    0
                }
            };
            let refuge = if tm.refuge.contains(&(k + 1)) {
                p.refuge_loss_ms
            } else {
                0
            };
            if x - e != t.run_ms[k] + loss(k) + loss(k + 1) + refuge {
                bad("運転時分が合わない");
            }
            occ[secs[k]].push((e, x, t.id));
            if k > 0 {
                let a = tm.arr[k].or(tm.dep[k]).unwrap_or(e);
                let ext = e - a - t.dwell_ms[k].unwrap_or(0);
                let new = tm.new_stops.contains(&k);
                if ext < 0 || ext > p.max_wait_ms {
                    bad("停車時間が範囲の外");
                }
                if (ext > 0 || new) && (t.pinned || pb.stations[t.stations[k]].tracks < 2) {
                    bad("待てない駅・列車が待っている");
                }
                if ext > 0 && t.dwell_ms[k].is_none() && !new {
                    bad("通過なのに止まっている");
                }
                if new && !p.allow_new_stops {
                    bad("運転停車を足してはいけない");
                }
            }
        }
    }
    for (i, v) in occ.iter_mut().enumerate() {
        v.sort_unstable();
        for w in v.windows(2) {
            if pb.sections[i].single && w[1].0 < w[0].1 + p.h_ms {
                out.push(format!(
                    "駅間 {i}：列車 {} と {} の間隔が足りない",
                    w[0].2, w[1].2
                ));
            }
        }
    }
    for (j, ids) in station_overloads(pb, s) {
        out.push(format!("駅 {j}：列車 {ids:?} が着発線の数を超える"));
    }
    out
}

// ---- 列車の下ごしらえ ----

struct Index {
    secs: Vec<Vec<usize>>,
    enter: Vec<Vec<TimeMs>>,
    exit: Vec<Vec<TimeMs>>,
    weight: Vec<f64>,
    tracks: BTreeMap<(usize, usize), i64>,
}

impl Index {
    fn new(pb: &Problem) -> Self {
        let pos: BTreeMap<i64, usize> = pb.trains.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
        let (enter, exit) = pb.trains.iter().map(planned).unzip();
        Self {
            secs: pb.trains.iter().map(RTrain::secs).collect(),
            enter,
            exit,
            weight: pb.trains.iter().map(|t| weight(t, &pb.params)).collect(),
            tracks: pb
                .tracks
                .iter()
                .filter_map(|(id, k, tr)| pos.get(id).map(|i| ((*i, *k), *tr)))
                .collect(),
        }
    }
    /// 使う番線が決まっているか（固定、または通過の本線）
    fn request(&self, pb: &Problem, i: usize, k: usize, stopped: bool) -> Option<i64> {
        self.tracks.get(&(i, k)).copied().or_else(|| {
            let t = &pb.trains[i];
            let passes = k > 0 && k + 1 < t.stations.len() && !stopped;
            if passes {
                pb.main.get(t.stations[k]).copied().flatten()
            } else {
                None
            }
        })
    }
}

fn valid(pb: &Problem) -> bool {
    let ids: BTreeSet<i64> = pb.trains.iter().map(|t| t.id).collect();
    ids.len() == pb.trains.len()
        && pb.sections.len() + 1 == pb.stations.len()
        && pb.trains.iter().all(|t| {
            let n = t.stations.len();
            n >= 2
                && t.run_ms.len() + 1 == n
                && t.dwell_ms.len() == n
                && t.run_ms.iter().all(|&r| r >= 0)
                && t.dwell_ms.iter().flatten().all(|&d| d >= 0)
                && t.stations.iter().all(|&s| s < pb.stations.len())
                && t.stations.windows(2).all(|w| {
                    if t.down {
                        w[1] == w[0] + 1
                    } else {
                        w[0] == w[1] + 1
                    }
                })
        })
}

// ---- 挿入法と LNS の状態 ----

/// 駅間の占有。
#[derive(Debug, Clone, Copy)]
struct Occ {
    e: TimeMs,
    x: TimeMs,
    plan_e: TimeMs,
    idx: usize,
    down: bool,
}

/// 列車の道すじ（`enter[k]` は k 番目の駅の発、`exit[k]` は次の駅の着・通過）。
#[derive(Debug, Clone, PartialEq)]
struct Path {
    enter: Vec<TimeMs>,
    exit: Vec<TimeMs>,
    new_stops: Vec<usize>,
    refuge: Vec<usize>,
    cost: f64,
}

impl Path {
    fn times(&self, t: &RTrain) -> RTimes {
        let n = t.stations.len();
        RTimes {
            arr: (0..n)
                .map(|k| {
                    (k > 0 && (k + 1 == n || t.dwell_ms[k].is_some() || self.new_stops.contains(&k)))
                        .then(|| self.exit[k - 1])
                })
                .collect(),
            dep: (0..n).map(|k| self.enter.get(k).copied()).collect(),
            new_stops: self.new_stops.clone(),
            refuge: self.refuge.clone(),
        }
    }
    fn of(t: &RTrain, tm: &RTimes, cost: f64) -> Option<Self> {
        let n = t.stations.len();
        Some(Self {
            enter: tm.dep[..n - 1].iter().copied().collect::<Option<_>>()?,
            exit: (1..n).map(|k| tm.arr[k].or(tm.dep[k])).collect::<Option<_>>()?,
            new_stops: tm.new_stops.clone(),
            refuge: tm.refuge.clone(),
            cost,
        })
    }
}

/// 挿入の途中：`leg` 番目の駅間に時刻 `e` に入る。
#[derive(Debug, Clone, Copy)]
struct Label {
    e: TimeMs,
    accel: bool,
    cost: f64,
    /// この駅の着（前の駅間を出た時刻）
    arr: TimeMs,
    new_stop: bool,
    refuge: bool,
    parent: usize,
}

/// 1つの駅間で残す途中の案の数
const BEAM: usize = 48;
/// 始発の発車の候補を作るとき、待てる駅があっても先まで見る駅間の数
const ORIGIN_LOOK: usize = 4;

struct State<'a> {
    pb: &'a Problem,
    ix: &'a Index,
    sec: Vec<Vec<Occ>>,
    st: Vec<Vec<Stay>>,
    paths: Vec<Option<Path>>,
}

impl<'a> State<'a> {
    fn new(pb: &'a Problem, ix: &'a Index) -> Self {
        Self {
            pb,
            ix,
            sec: vec![Vec::new(); pb.sections.len()],
            st: vec![Vec::new(); pb.stations.len()],
            paths: vec![None; pb.trains.len()],
        }
    }
    fn cost(&self) -> f64 {
        self.paths.iter().flatten().map(|p| p.cost).sum()
    }
    fn unplaced(&self) -> usize {
        self.paths.iter().filter(|p| p.is_none()).count()
    }
    fn stays(&self, i: usize, p: &Path) -> Vec<(usize, Stay)> {
        let t = &self.pb.trains[i];
        let n = t.stations.len();
        (0..n)
            .map(|k| {
                let stopped = t.dwell_ms[k].is_some() || p.new_stops.contains(&k);
                let a = if k == 0 { p.enter[0] } else { p.exit[k - 1] };
                let d = if k + 1 == n { a } else { p.enter[k] };
                (
                    t.stations[k],
                    Stay {
                        a,
                        d,
                        idx: i,
                        req: self.ix.request(self.pb, i, k, stopped),
                    },
                )
            })
            .collect()
    }
    fn place(&mut self, i: usize, p: Path) {
        let down = self.pb.trains[i].down;
        for (k, &s) in self.ix.secs[i].iter().enumerate() {
            let o = Occ {
                e: p.enter[k],
                x: p.exit[k],
                plan_e: self.ix.enter[i][k],
                idx: i,
                down,
            };
            let at = self.sec[s].partition_point(|q| (q.e, q.idx) < (o.e, o.idx));
            self.sec[s].insert(at, o);
        }
        for (j, stay) in self.stays(i, &p) {
            self.st[j].push(stay);
        }
        self.paths[i] = Some(p);
    }
    fn remove(&mut self, i: usize) -> Option<Path> {
        let p = self.paths[i].take()?;
        for &s in &self.ix.secs[i] {
            self.sec[s].retain(|o| o.idx != i);
        }
        for &j in &self.pb.trains[i].stations {
            self.st[j].retain(|o| o.idx != i);
        }
        Some(p)
    }
    /// 駅間 `s` に `[e, x]` で入れるか（先着優先なら、同じ向きは計画の順を守る）
    fn free(&self, i: usize, k: usize, e: TimeMs, x: TimeMs) -> bool {
        let v = &self.sec[self.ix.secs[i][k]];
        let h = self.pb.params.h_ms;
        let at = v.partition_point(|o| o.e < e);
        if at > 0 && v[at - 1].x + h > e {
            return false;
        }
        if at < v.len() && x + h > v[at].e {
            return false;
        }
        if self.pb.params.policy == Policy::FirstCome {
            let (pe, down) = (self.ix.enter[i][k], self.pb.trains[i].down);
            return v
                .iter()
                .filter(|o| o.down == down && o.plan_e != pe)
                .all(|o| (o.plan_e < pe) == (o.e < e));
        }
        true
    }
    fn room(&self, i: usize, k: usize, a: TimeMs, d: TimeMs, stopped: bool) -> bool {
        let j = self.pb.trains[i].stations[k];
        let s = Stay {
            a,
            d,
            idx: i,
            req: self.ix.request(self.pb, i, k, stopped),
        };
        overload(&self.st[j], &s, self.pb.stations[j].tracks).is_none()
    }
    /// 計画では後の同じ向きの列車が、駅間 `k` に `e` より先に入っているか（追越される）
    fn overtaken(&self, i: usize, k: usize, e: TimeMs) -> bool {
        let (pe, down) = (self.ix.enter[i][k], self.pb.trains[i].down);
        let v = &self.sec[self.ix.secs[i][k]];
        let from = v.partition_point(|o| o.e <= pe);
        v[from..]
            .iter()
            .take_while(|o| o.e < e)
            .any(|o| o.down == down && o.plan_e > pe)
    }
    fn can_wait(&self, i: usize, k: usize) -> bool {
        let t = &self.pb.trains[i];
        !t.pinned
            && self.pb.stations[t.stations[k]].tracks >= 2
            && (t.dwell_ms[k].is_some() || self.pb.params.allow_new_stops)
    }
    /// 駅 `k` を出る時刻の候補（`base`〜`limit`）：先の駅間・駅が空く時刻に合わせる。次に待てる駅まで見る
    fn candidates(&self, i: usize, k: usize, base: TimeMs, limit: TimeMs, accel: bool) -> Vec<TimeMs> {
        let t = &self.pb.trains[i];
        let p = &self.pb.params;
        let mut out = vec![base];
        let mut off = 0;
        for m in k..self.ix.secs[i].len() {
            let lo = base + off - p.h_ms;
            let hi = limit + off - p.h_ms;
            let v = &self.sec[self.ix.secs[i][m]];
            let from = v.partition_point(|o| o.x <= lo);
            out.extend(
                v[from..]
                    .iter()
                    .take_while(|o| o.x <= hi)
                    .map(|o| o.x + p.h_ms - off),
            );
            off += t.run_ms[m] + if m == k && accel { p.stop_loss_ms } else { 0 };
            if m + 1 < self.ix.secs[i].len() {
                out.extend(
                    self.st[t.stations[m + 1]]
                        .iter()
                        .map(|s| s.end() - off)
                        .filter(|x| *x > base && *x <= limit),
                );
                // 始発で待てば途中で止まらずに済むことがあるので、始発だけは少し先まで見る
                if self.can_wait(i, m + 1) && (k > 0 || m >= ORIGIN_LOOK) {
                    break;
                }
                off += t.dwell_ms[m + 1].unwrap_or(0);
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// 列車を、ほかの列車の占有のすき間に入れる最も安い道すじ（案の数を限るので近似）。
    fn insert(&self, i: usize) -> Option<Path> {
        let t = &self.pb.trains[i];
        let p = &self.pb.params;
        let legs = self.ix.secs[i].len();
        let w = self.ix.weight[i];
        let mut levels: Vec<Vec<Label>> = Vec::with_capacity(legs);
        let limit0 = if t.pinned || !p.allow_origin_delay {
            t.dep_ms
        } else {
            t.dep_ms + p.max_wait_ms
        };
        levels.push(
            self.candidates(i, 0, t.dep_ms, limit0, false)
                .into_iter()
                .filter(|&e| self.room(i, 0, e, e, true))
                .map(|e| Label {
                    e,
                    accel: false,
                    cost: 0.0,
                    arr: e,
                    new_stop: false,
                    refuge: false,
                    parent: 0,
                })
                .collect(),
        );
        let mut best: Option<(f64, usize, TimeMs)> = None;
        for k in 0..legs {
            let mut next: BTreeMap<(TimeMs, bool), Label> = BTreeMap::new();
            for (li, l) in levels[k].iter().enumerate() {
                let x = l.e + t.run_ms[k] + if l.accel { p.stop_loss_ms } else { 0 };
                if !self.free(i, k, l.e, x) {
                    continue;
                }
                if k + 1 == legs {
                    let c = l.cost + w * (x - self.ix.exit[i][k]).max(0) as f64 / 1000.0;
                    if self.room(i, k + 1, x, x, true) && best.is_none_or(|b| (c, x) < (b.0, b.2)) {
                        best = Some((c, li, x));
                    }
                    continue;
                }
                let j = k + 1;
                let dwell = t.dwell_ms[j];
                let mut push = |n: Label| {
                    let o = next.entry((n.e, n.accel)).or_insert(n);
                    if n.cost < o.cost {
                        *o = n;
                    }
                };
                let go = x + dwell.unwrap_or(0);
                if self.room(i, j, x, go, dwell.is_some()) {
                    push(Label {
                        e: go,
                        accel: false,
                        cost: l.cost,
                        arr: x,
                        new_stop: false,
                        refuge: false,
                        parent: li,
                    });
                }
                if !self.can_wait(i, j) {
                    continue;
                }
                let accel = dwell.is_none();
                let arr0 = if accel { x + p.stop_loss_ms } else { x };
                let base = arr0 + dwell.unwrap_or(0);
                for e in self.candidates(i, j, base, base + p.max_wait_ms, accel) {
                    if !accel && e == base {
                        continue; // 待たない案は上で入れた
                    }
                    let refuge = !accel && self.overtaken(i, j, e);
                    if refuge && !p.allow_track_change {
                        continue;
                    }
                    let arr = if refuge { arr0 + p.refuge_loss_ms } else { arr0 };
                    let e = e.max(arr + dwell.unwrap_or(0));
                    let ext = e - arr - dwell.unwrap_or(0);
                    if ext > p.max_wait_ms
                        || (arr != x && !self.free(i, k, l.e, arr))
                        || !self.room(i, j, arr, e, true)
                    {
                        continue;
                    }
                    push(Label {
                        e,
                        accel,
                        cost: l.cost
                            + p.mu * ext as f64 / 1000.0
                            + if accel { p.nu } else { 0.0 }
                            + if refuge { p.pi } else { 0.0 },
                        arr,
                        new_stop: accel,
                        refuge,
                        parent: li,
                    });
                }
            }
            if k + 1 == legs {
                break;
            }
            let mut v: Vec<Label> = next.into_values().collect();
            if v.is_empty() {
                return None;
            }
            if v.len() > BEAM {
                let pe = self.ix.enter[i][k + 1];
                let key = |l: &Label| l.cost + w * (l.e - pe) as f64 / 1000.0;
                v.sort_by(|a, b| key(a).total_cmp(&key(b)).then(a.e.cmp(&b.e)));
                v.truncate(BEAM);
            }
            levels.push(v);
        }
        let (cost, mut li, x) = best?;
        let mut path = Path {
            enter: vec![0; legs],
            exit: vec![0; legs],
            new_stops: Vec::new(),
            refuge: Vec::new(),
            cost,
        };
        path.exit[legs - 1] = x;
        for k in (0..legs).rev() {
            let l = levels[k][li];
            path.enter[k] = l.e;
            if k > 0 {
                path.exit[k - 1] = l.arr;
                if l.new_stop {
                    path.new_stops.push(k);
                }
                if l.refuge {
                    path.refuge.push(k);
                }
            }
            li = l.parent;
        }
        path.new_stops.reverse();
        path.refuge.reverse();
        Some(path)
    }

    /// 列車 `i` の計画の道すじの近く（待機の上限まで）で駅間を使っている列車
    fn neighbours(&self, i: usize) -> Vec<usize> {
        let wait = self.pb.params.max_wait_ms;
        let mut out = BTreeSet::new();
        for (k, &s) in self.ix.secs[i].iter().enumerate() {
            let (lo, hi) = match &self.paths[i] {
                Some(p) => (self.ix.enter[i][k] - wait / 4, p.exit[k] + wait / 4),
                None => (self.ix.enter[i][k] - wait / 4, self.ix.exit[i][k] + wait),
            };
            let from = self.sec[s].partition_point(|o| o.x < lo);
            out.extend(
                self.sec[s][from..]
                    .iter()
                    .take_while(|o| o.e <= hi)
                    .map(|o| o.idx),
            );
        }
        out.remove(&i);
        out.into_iter().collect()
    }

    fn schedule(&self) -> Option<Schedule> {
        let mut times = BTreeMap::new();
        for (t, p) in self.pb.trains.iter().zip(&self.paths) {
            times.insert(t.id, p.as_ref()?.times(t));
        }
        Some(evaluate(&self.pb.trains, times, &self.pb.params))
    }

    /// いまの先後のままで最早の時刻に詰める（駅の容量に反しなければ使う）
    fn compact(&mut self) {
        if self.unplaced() > 0 {
            return;
        }
        let mut ds = Vec::new();
        for (s, v) in self.sec.iter().enumerate() {
            for (n, a) in v.iter().enumerate() {
                for (m, b) in v[n + 1..].iter().enumerate() {
                    if m == 0 || (a.down == b.down && a.plan_e > b.plan_e) {
                        ds.push(Decision {
                            section: s,
                            first: self.pb.trains[a.idx].id,
                            second: self.pb.trains[b.idx].id,
                        });
                    } else if b.plan_e > a.e + 4 * self.pb.params.max_wait_ms {
                        break;
                    }
                }
            }
        }
        let (Some(old), Some(new)) = (
            self.schedule(),
            schedule(
                &self.pb.stations,
                &self.pb.sections,
                &self.pb.trains,
                &ds,
                &self.pb.params,
            ),
        ) else {
            return;
        };
        if new.j < old.j - 1e-6 && verify(self.pb, &new).is_empty() {
            self.load(&new);
        }
    }

    fn load(&mut self, s: &Schedule) {
        for i in 0..self.pb.trains.len() {
            self.remove(i);
        }
        for (i, t) in self.pb.trains.iter().enumerate() {
            let Some(tm) = s.times.get(&t.id) else { continue };
            let one: BTreeMap<i64, RTimes> = [(t.id, tm.clone())].into();
            let cost = evaluate(std::slice::from_ref(t), one, &self.pb.params).j;
            if let Some(p) = Path::of(t, tm, cost) {
                self.place(i, p);
            }
        }
    }
}

// ---- 部分 MILP ----

/// 部分 MILP の結果。
enum Milp {
    /// 解けた（`proven`：上限より良い解はこれが最適と示せた）
    Better { paths: Vec<(usize, Path)>, proven: bool },
    /// 上限より良い解はないと示せた
    NoBetter,
    /// 制限の中では分からない・大きすぎる
    Unknown,
}

/// 駅の容量の違反を足して解き直す回数
const CUT_ROUNDS: usize = 6;

struct Sub<'a> {
    pb: &'a Problem,
    ix: &'a Index,
    /// 動かす列車
    free: &'a [usize],
    /// 動かさない列車の占有
    rest: &'a State<'a>,
    /// これより良い解だけを探す（動かす列車の J の合計）
    ub: f64,
}

/// 複線の駅間の運転時分：（動かす列車の番号, 駅間の位置, 運転時分, 式）
type Slow = (usize, usize, f64, Vec<(usize, f64)>);

/// 0-1 変数・連続変数の番号（列車ごと）
struct Cols {
    arr: Vec<usize>,
    dep: Vec<usize>,
    /// 運転停車・待避線に入る 0-1 変数（駅ごと）
    stop: Vec<Option<usize>>,
    refuge: Vec<Option<usize>>,
}

impl Sub<'_> {
    /// この問題に出てくる時刻（`t0` から）と時間の最大公約数 [ms]
    fn grid_ms(&self, t0: TimeMs) -> TimeMs {
        let p = &self.pb.params;
        let mut g = [
            p.h_ms,
            p.follow_ms,
            p.stop_loss_ms,
            p.refuge_loss_ms,
            p.max_wait_ms,
        ]
        .into_iter()
        .fold(0, |g, x| gcd(g, x.abs()));
        let mut add = |x: TimeMs| g = gcd(g, x.abs());
        for &i in self.free {
            let t = &self.pb.trains[i];
            add(t.dep_ms - t0);
            t.run_ms.iter().for_each(|x| add(*x));
            t.dwell_ms.iter().flatten().for_each(|x| add(*x));
            for &s in &self.ix.secs[i] {
                for o in &self.rest.sec[s] {
                    add(o.e - t0);
                    add(o.x - t0);
                }
            }
            for &j in &t.stations {
                for o in &self.rest.st[j] {
                    add(o.a - t0);
                    add(o.d - t0);
                }
            }
        }
        g.max(1)
    }

    fn solve(
        &self,
        solver: &dyn MilpSolver,
        limits: SolveLimits,
        max_bin: usize,
        cancel: &CancelToken,
    ) -> Milp {
        let p = &self.pb.params;
        let sec = |ms: TimeMs| ms as f64 / 1000.0;
        let inf = f64::INFINITY;
        let t0 = self
            .free
            .iter()
            .map(|&i| self.pb.trains[i].dep_ms)
            .min()
            .unwrap_or(0);
        let rel = |ms: TimeMs| (ms - t0) as f64 / 1000.0;
        // 時刻の刻み：先後を決めると残りは「時刻の差 ≥ 定数」だけなので、定数がみな g の倍数なら
        // 最適な時刻も g の倍数になる
        let g = self.grid_ms(t0);
        // 遅れの上限：待てる回数 × 上限。J の上限が分かっていればそれでも縛る
        let slack: Vec<f64> = self
            .free
            .iter()
            .map(|&i| {
                let t = &self.pb.trains[i];
                if t.pinned {
                    return 0.0;
                }
                let n = t.stations.len();
                let waits = (1..n - 1).filter(|&k| self.rest.can_wait(i, k)).count() as f64;
                let most = sec(p.max_wait_ms) * (waits + 1.0)
                    + waits * (2.0 * sec(p.stop_loss_ms) + sec(p.refuge_loss_ms));
                if self.ub.is_finite() && self.ix.weight[i] > 1e-6 {
                    // 刻みに切り上げる（big-M の係数にもなる）
                    let ub = (self.ub / self.ix.weight[i] * 1000.0 / g as f64).ceil() * g as f64;
                    most.min(ub / 1000.0)
                } else {
                    most
                }
            })
            .collect();
        let mut m = MilpModel::new(Sense::Minimize);
        m.grid = g as f64 / 1000.0;
        let mut cols: Vec<Cols> = Vec::new();
        let mut constant = 0.0;
        let mut refuge_cols: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        let mut slow: Vec<Slow> = Vec::new();
        for (f, &i) in self.free.iter().enumerate() {
            let t = &self.pb.trains[i];
            let n = t.stations.len();
            let (pe, px) = (&self.ix.enter[i], &self.ix.exit[i]);
            let d = slack[f];
            let w = self.ix.weight[i];
            let origin = if t.pinned || !p.allow_origin_delay {
                0.0
            } else {
                d.min(sec(p.max_wait_ms))
            };
            let mut c = Cols {
                arr: Vec::new(),
                dep: Vec::new(),
                stop: Vec::new(),
                refuge: Vec::new(),
            };
            let mut stop_col: Vec<Option<usize>> = vec![None; n];
            for k in 0..n {
                let plan_a = if k == 0 { rel(pe[0]) } else { rel(px[k - 1]) };
                let a = if k + 1 == n {
                    constant -= w * plan_a;
                    m.add_var("a", VarKind::Continuous, plan_a, plan_a + d, w)
                } else {
                    m.add_var(
                        "a",
                        VarKind::Continuous,
                        plan_a,
                        plan_a + if k == 0 { origin } else { d },
                        0.0,
                    )
                };
                c.arr.push(a);
                if k == 0 || k + 1 == n {
                    c.dep.push(a);
                    continue;
                }
                let dv = m.add_var("d", VarKind::Continuous, rel(pe[k]), rel(pe[k]) + d, 0.0);
                c.dep.push(dv);
                let dwell = sec(t.dwell_ms[k].unwrap_or(0));
                if !self.rest.can_wait(i, k) {
                    m.add_row("dwell", dwell, dwell, vec![(dv, 1.0), (a, -1.0)]);
                    continue;
                }
                let ext = m.add_var(
                    "w",
                    VarKind::Continuous,
                    0.0,
                    sec(p.max_wait_ms).min(d.max(0.0)),
                    p.mu,
                );
                m.add_row("dwell", dwell, dwell, vec![(dv, 1.0), (a, -1.0), (ext, -1.0)]);
                if t.dwell_ms[k].is_none() {
                    let z = m.add_var("z", VarKind::Binary, 0.0, 1.0, p.nu);
                    m.add_row("stop", -inf, 0.0, vec![(ext, 1.0), (z, -sec(p.max_wait_ms))]);
                    stop_col[k] = Some(z);
                } else {
                    let r = m.add_var(
                        "r",
                        VarKind::Binary,
                        0.0,
                        if p.allow_track_change { 1.0 } else { 0.0 },
                        p.pi,
                    );
                    if !p.allow_track_change {
                        m.add_row("norefuge", 0.0, 0.0, vec![(r, 1.0)]);
                    }
                    refuge_cols.insert((f, k), r);
                }
            }
            for k in 0..n - 1 {
                let mut terms = vec![(c.arr[k + 1], 1.0), (c.dep[k], -1.0)];
                for z in [stop_col[k], stop_col[k + 1]].into_iter().flatten() {
                    terms.push((z, -sec(p.stop_loss_ms)));
                }
                if let Some(r) = refuge_cols.get(&(f, k + 1)) {
                    terms.push((*r, -sec(p.refuge_loss_ms)));
                }
                let run = sec(t.run_ms[k]);
                let single = self.pb.sections[self.ix.secs[i][k]].single;
                if !single {
                    slow.push((f, k, run, terms.clone()));
                }
                m.add_row("run", run, if single { run } else { inf }, terms);
            }
            c.refuge = (0..n).map(|k| refuge_cols.get(&(f, k)).copied()).collect();
            c.stop = stop_col;
            cols.push(c);
        }
        // 駅間の先後
        let h = sec(p.h_ms);
        let fol = sec(p.follow_ms);
        // ahead[(後の列車 f, 相手, 駅間 k)]：相手が先に入るとき 1 になる式（列, 係数, 定数）
        let mut ahead: BTreeMap<(usize, usize, usize), (usize, f64, f64)> = BTreeMap::new();
        let mut bins = 0;
        for (f, &i) in self.free.iter().enumerate() {
            let ti = &self.pb.trains[i];
            for (k, &s) in self.ix.secs[i].iter().enumerate() {
                let (ei, xi) = (cols[f].dep[k], cols[f].arr[k + 1]);
                let (ei0, xi0) = (rel(self.ix.enter[i][k]), rel(self.ix.exit[i][k]));
                let single = self.pb.sections[s].single;
                // 動かす列車どうし
                for (g, &j) in self.free.iter().enumerate().skip(f + 1) {
                    let tj = &self.pb.trains[j];
                    let Some(kj) = self.ix.secs[j].iter().position(|x| *x == s) else {
                        continue;
                    };
                    let same = ti.down == tj.down;
                    if !single && !same {
                        continue;
                    }
                    let (ej, xj) = (cols[g].dep[kj], cols[g].arr[kj + 1]);
                    let (ej0, xj0) = (rel(self.ix.enter[j][kj]), rel(self.ix.exit[j][kj]));
                    let gap = if single { h } else { fol };
                    // y = 1：i が先
                    if xi0 + slack[f] + gap <= ej0 || xj0 + slack[g] + gap <= ei0 {
                        continue;
                    }
                    let y = m.add_var("y", VarKind::Binary, 0.0, 1.0, 0.0);
                    bins += 1;
                    if single {
                        let m1 = xi0 + slack[f] + h - ej0;
                        m.add_row("ij", h - m1, inf, vec![(ej, 1.0), (xi, -1.0), (y, -m1)]);
                        let m2 = xj0 + slack[g] + h - ei0;
                        m.add_row("ji", h, inf, vec![(ei, 1.0), (xj, -1.0), (y, m2)]);
                    } else {
                        for (vi, vj, i0, j0) in [(ei, ej, ei0, ej0), (xi, xj, xi0, xj0)] {
                            let m1 = i0 + slack[f] + fol - j0;
                            m.add_row("ij", fol - m1, inf, vec![(vj, 1.0), (vi, -1.0), (y, -m1)]);
                            let m2 = j0 + slack[g] + fol - i0;
                            m.add_row("ji", fol, inf, vec![(vi, 1.0), (vj, -1.0), (y, m2)]);
                        }
                    }
                    if same {
                        if p.policy == Policy::FirstCome && ei0 != ej0 {
                            let v = if ei0 < ej0 { 1.0 } else { 0.0 };
                            m.add_row("fcfs", v, v, vec![(y, 1.0)]);
                        }
                        ahead.insert((f, j, k), (y, -1.0, 1.0));
                        ahead.insert((g, i, kj), (y, 1.0, 0.0));
                    }
                }
                // 動かさない列車
                for o in &self.rest.sec[s] {
                    let same = o.down == ti.down;
                    if !single && !same {
                        continue;
                    }
                    let (oe, ox) = (rel(o.e), rel(o.x));
                    let gap = if single { h } else { fol };
                    if ox + gap <= ei0 || xi0 + slack[f] + gap <= oe {
                        continue;
                    }
                    let y = m.add_var("y", VarKind::Binary, 0.0, 1.0, 0.0);
                    bins += 1;
                    // y = 1：i が先
                    if single {
                        let m1 = xi0 + slack[f] + h - oe;
                        m.add_row("io", -inf, oe - h + m1, vec![(xi, 1.0), (y, m1)]);
                        let m2 = ox + h - ei0;
                        m.add_row("oi", ox + h, inf, vec![(ei, 1.0), (y, m2)]);
                    } else {
                        for (vi, ov, i0) in [(ei, oe, ei0), (xi, ox, xi0)] {
                            let m1 = (i0 + slack[f] + fol - ov).max(0.0);
                            m.add_row("io", -inf, ov - fol + m1, vec![(vi, 1.0), (y, m1)]);
                            let m2 = (ov + fol - i0).max(0.0);
                            m.add_row("oi", ov + fol, inf, vec![(vi, 1.0), (y, m2)]);
                        }
                    }
                    if same {
                        if p.policy == Policy::FirstCome && o.plan_e != self.ix.enter[i][k] {
                            let v = if self.ix.enter[i][k] < o.plan_e { 1.0 } else { 0.0 };
                            m.add_row("fcfs", v, v, vec![(y, 1.0)]);
                        }
                        ahead.insert((f, o.idx, k), (y, -1.0, 1.0));
                    }
                }
            }
        }
        if bins > max_bin {
            return Milp::Unknown;
        }
        // 複線の駅間で運転時分を延ばせる（前の列車に続いて速度を落とす）のは、先に入った同じ向きの列車が
        // あるときだけ。これがないと、待てない駅の手前の駅間でゆっくり走って待つ解を作ってしまう
        for (f, k, run, mut terms) in slow {
            let mut ub = run;
            for ((f2, _, k2), (y, c, c0)) in &ahead {
                if *f2 == f && *k2 == k {
                    terms.push((*y, -slack[f] * c));
                    ub += slack[f] * c0;
                }
            }
            m.add_row("follow", -inf, ub, terms);
        }
        // 追越される駅では待避線に入る：駅の後の駅間で相手が先、前の駅間では自分が先
        for ((f, k), r) in &refuge_cols {
            let i = self.free[*f];
            for ((f2, j, k2), (y, c, c0)) in &ahead {
                if f2 != f || k2 != k {
                    continue;
                }
                let Some(kj) = self.ix.secs[*j].iter().position(|x| *x == self.ix.secs[i][*k]) else {
                    continue;
                };
                if self.ix.enter[*j][kj] <= self.ix.enter[i][*k] {
                    continue;
                }
                // r ≥ ahead(k) − ahead(k−1)
                let mut terms = vec![(*r, 1.0), (*y, -c)];
                let mut lb = *c0;
                if let Some((y2, c2, d2)) = ahead.get(&(*f, *j, k - 1)) {
                    terms.push((*y2, *c2));
                    lb -= d2;
                }
                m.add_row("refuge", lb, inf, terms);
            }
        }
        if self.ub.is_finite() {
            let terms: Vec<(usize, f64)> = m
                .vars
                .iter()
                .enumerate()
                .filter(|(_, v)| v.obj != 0.0)
                .map(|(i, v)| (i, v.obj))
                .collect();
            m.add_row("cutoff", -inf, self.ub - constant - 0.05, terms);
        }
        for _ in 0..CUT_ROUNDS {
            if cancel.is_cancelled() {
                return Milp::Unknown;
            }
            let Ok(r) = solver.solve(&m, limits, cancel) else {
                return Milp::Unknown;
            };
            let proven = match r.status {
                SolveStatus::Optimal => true,
                SolveStatus::Feasible => false,
                SolveStatus::Infeasible => return Milp::NoBetter,
                SolveStatus::NoSolution => return Milp::Unknown,
            };
            // MILP の時刻をそのまま丸めた案と、その先後で最早に詰めた案（丸めの誤差がない）の良い方
            let plans = [self.rounded(&cols, &r.values), self.exact(&cols, &r.values)];
            let sum = |v: &[(usize, Path)]| v.iter().map(|x| x.1.cost).sum::<f64>();
            let mut over = None;
            let mut best: Option<Vec<(usize, Path)>> = None;
            for v in plans.into_iter().flatten() {
                // 駅の容量に反していれば、その組のどれか2本を離す制約を足して解き直す
                if let Some(o) = self.first_overload(&v) {
                    over.get_or_insert(o);
                } else if best.as_ref().is_none_or(|b| sum(&v) < sum(b)) {
                    best = Some(v);
                }
            }
            if let Some(paths) = best {
                return Milp::Better { paths, proven };
            }
            let Some((j, set)) = over else {
                return Milp::Unknown;
            };
            self.add_cut(&mut m, &cols, &slack, j, &set, &rel);
        }
        Milp::Unknown
    }

    /// MILP の先後から、ミリ秒の単位で正確な時刻を作り直す（局所修復と同じ計算）
    fn exact(&self, cols: &[Cols], x: &[f64]) -> Option<Vec<(usize, Path)>> {
        let p = &self.pb.params;
        let t0 = self
            .free
            .iter()
            .map(|&i| self.pb.trains[i].dep_ms)
            .min()
            .unwrap_or(0);
        let at = |c: usize| x.get(c).map(|v| t0 + (v * 1000.0).round() as TimeMs);
        let mut trains: Vec<RTrain> = self.free.iter().map(|&i| self.pb.trains[i].clone()).collect();
        let mut ds = Vec::new();
        let mut used: BTreeSet<usize> = BTreeSet::new();
        for (f, &i) in self.free.iter().enumerate() {
            for (k, &s) in self.ix.secs[i].iter().enumerate() {
                let e = at(*cols[f].dep.get(k)?)?;
                let single = self.pb.sections[s].single;
                let mut push = |other: i64, other_first: bool| {
                    let me = self.pb.trains[i].id;
                    ds.push(Decision {
                        section: s,
                        first: if other_first { other } else { me },
                        second: if other_first { me } else { other },
                    });
                };
                for (g, &j) in self.free.iter().enumerate().skip(f + 1) {
                    let Some(kj) = self.ix.secs[j].iter().position(|q| *q == s) else {
                        continue;
                    };
                    if single || self.pb.trains[i].down == self.pb.trains[j].down {
                        push(self.pb.trains[j].id, at(*cols[g].dep.get(kj)?)? < e);
                    }
                }
                let v = &self.rest.sec[s];
                let n = v.partition_point(|o| o.e < e);
                let near = 4 * p.max_wait_ms;
                for (q, o) in v.iter().enumerate() {
                    if (!single && o.down != self.pb.trains[i].down) || o.x + near < e || o.e > e + near {
                        continue;
                    }
                    push(self.pb.trains[o.idx].id, q < n);
                    used.insert(o.idx);
                }
            }
        }
        for j in used {
            // 動かさない列車は、いまの時刻を計画とする固定の列車にする
            let (t, q) = (&self.pb.trains[j], self.rest.paths[j].as_ref()?);
            let n = t.stations.len();
            trains.push(RTrain {
                dep_ms: q.enter[0],
                run_ms: q.enter.iter().zip(&q.exit).map(|(e, x)| x - e).collect(),
                dwell_ms: (0..n)
                    .map(|k| {
                        (k > 0 && k + 1 < n && q.enter[k] > q.exit[k - 1]).then(|| q.enter[k] - q.exit[k - 1])
                    })
                    .collect(),
                pinned: true,
                ..t.clone()
            });
        }
        let s = schedule(&self.pb.stations, &self.pb.sections, &trains, &ds, p)?;
        self.free
            .iter()
            .map(|&i| {
                let t = &self.pb.trains[i];
                let tm = s.times.get(&t.id)?;
                let one: BTreeMap<i64, RTimes> = [(t.id, tm.clone())].into();
                let cost = evaluate(std::slice::from_ref(t), one, p).j;
                Some((i, Path::of(t, tm, cost)?))
            })
            .collect()
    }

    /// MILP の時刻をミリ秒に丸めた道すじ。駅間の規則を守っていれば返す（単線の駅間だけ。駅の容量は呼び出し側で見る）
    fn rounded(&self, cols: &[Cols], x: &[f64]) -> Option<Vec<(usize, Path)>> {
        let p = &self.pb.params;
        let t0 = self
            .free
            .iter()
            .map(|&i| self.pb.trains[i].dep_ms)
            .min()
            .unwrap_or(0);
        let at = |c: usize| x.get(c).map(|v| t0 + (v * 1000.0).round() as TimeMs);
        let mut st = State::new(self.pb, self.ix);
        let mut near: BTreeSet<usize> = BTreeSet::new();
        for &i in self.free {
            for &s in &self.ix.secs[i] {
                near.extend(self.rest.sec[s].iter().map(|o| o.idx));
            }
            for &j in &self.pb.trains[i].stations {
                near.extend(self.rest.st[j].iter().map(|o| o.idx));
            }
        }
        for j in near {
            st.place(j, self.rest.paths[j].clone()?);
        }
        let mut out = Vec::new();
        for (f, &i) in self.free.iter().enumerate() {
            let t = &self.pb.trains[i];
            let legs = self.ix.secs[i].len();
            let enter: Vec<TimeMs> = (0..legs).map(|k| at(cols[f].dep[k])).collect::<Option<_>>()?;
            let exit: Vec<TimeMs> = (0..legs).map(|k| at(cols[f].arr[k + 1])).collect::<Option<_>>()?;
            let on = |v: &[Option<usize>]| -> Vec<usize> {
                let yes = |c: &Option<usize>| c.and_then(|c| x.get(c)).is_some_and(|v| *v > 0.5);
                (0..v.len()).filter(|&k| yes(&v[k])).collect()
            };
            let new_stops = on(&cols[f].stop);
            let refuge = on(&cols[f].refuge);
            for k in 0..legs {
                let stops = [k, k + 1].iter().filter(|q| new_stops.contains(q)).count() as TimeMs;
                let loss = stops * p.stop_loss_ms
                    + if refuge.contains(&(k + 1)) {
                        p.refuge_loss_ms
                    } else {
                        0
                    };
                // 複線の駅間では、前の列車に続いて遅く走ることがある
                let extra = exit[k] - enter[k] - t.run_ms[k] - loss;
                if extra < 0 || (extra > 0 && self.pb.sections[self.ix.secs[i][k]].single) {
                    return None;
                }
            }
            let mut path = Path {
                enter,
                exit,
                new_stops,
                refuge,
                cost: 0.0,
            };
            let clear = |k: usize| {
                let s = self.ix.secs[i][k];
                let (e, x) = (path.enter[k], path.exit[k]);
                if self.pb.sections[s].single {
                    return st.free(i, k, e, x);
                }
                // 複線：同じ向きの列車とだけ、入る・出る時刻の両方を同じ順であける
                st.sec[s].iter().filter(|o| o.down == t.down).all(|o| {
                    (e >= o.e + p.follow_ms && x >= o.x + p.follow_ms)
                        || (o.e >= e + p.follow_ms && o.x >= x + p.follow_ms)
                })
            };
            if (0..legs).any(|k| !clear(k)) {
                return None;
            }
            let one: BTreeMap<i64, RTimes> = [(t.id, path.times(t))].into();
            path.cost = evaluate(std::slice::from_ref(t), one, p).j;
            st.place(i, path.clone());
            out.push((i, path));
        }
        Some(out)
    }

    /// 最初に見つかった駅の容量の違反：（駅, 列車の組）
    fn first_overload(&self, paths: &[(usize, Path)]) -> Option<(usize, Vec<usize>)> {
        let mut st: BTreeMap<usize, Vec<Stay>> = BTreeMap::new();
        for (i, p) in paths {
            for (j, s) in self.rest.stays(*i, p) {
                let v = st.entry(j).or_insert_with(|| self.rest.st[j].clone());
                if let Some(mut set) = overload(v, &s, self.pb.stations[j].tracks) {
                    set.push(*i);
                    return Some((j, set));
                }
                v.push(s);
            }
        }
        None
    }

    /// 組のうち少なくとも1つの対は、片方が出てからもう片方が着く
    fn add_cut(
        &self,
        m: &mut MilpModel,
        cols: &[Cols],
        slack: &[f64],
        j: usize,
        set: &[usize],
        rel: &dyn Fn(TimeMs) -> f64,
    ) {
        // 通過列車の後は PASS_MS あけるので、時刻の刻みもその約数にする
        let pass = PASS_MS as f64 / 1000.0;
        m.grid = gcd((m.grid * 1000.0).round() as TimeMs, PASS_MS) as f64 / 1000.0;
        // （着の列か定数, 発の列か定数, 着の最小, 発の最大）
        let at = |i: usize| -> Option<(Option<usize>, Option<usize>, f64, f64)> {
            let k = self.pb.trains[i].stations.iter().position(|s| *s == j)?;
            if let Some(f) = self.free.iter().position(|q| *q == i) {
                let c = &cols[f];
                let a0 = m.vars[c.arr[k]].lb;
                let d1 = m.vars[c.dep[k]].ub.max(m.vars[c.dep[k]].lb + slack[f]);
                Some((Some(c.arr[k]), Some(c.dep[k]), a0, d1))
            } else {
                let p = self.rest.paths[i].as_ref()?;
                let a = if k == 0 { p.enter[0] } else { p.exit[k - 1] };
                let d = p.enter.get(k).copied().unwrap_or(a).max(a + PASS_MS);
                Some((None, None, rel(a), rel(d)))
            }
        };
        let ends: Vec<_> = set.iter().map(|&i| at(i)).collect();
        let mut any = Vec::new();
        for (x, a) in ends.iter().enumerate() {
            for (y, b) in ends.iter().enumerate() {
                let (Some(a), Some(b)) = (a, b) else { continue };
                if x == y || (a.1.is_none() && b.0.is_none()) {
                    continue;
                }
                // w = 1：a が出てから b が着く。a の発 ≤ b の着、通過でも a の着 ＋ PASS_MS ≤ b の着
                let big = (a.3 - b.2).max(0.0) + pass;
                let w = m.add_var("sep", VarKind::Binary, 0.0, 1.0, 0.0);
                // 動かさない列車の発（a.3）には PASS_MS が入っている
                for (col, gap) in [(a.1, 0.0), (a.0.filter(|_| a.1.is_some()), pass)] {
                    let mut terms = vec![(w, big)];
                    let mut ub = big - gap;
                    match col {
                        Some(c) => terms.push((c, 1.0)),
                        None if gap > 0.0 => continue,
                        None => ub -= a.3,
                    }
                    match b.0 {
                        Some(c) => terms.push((c, -1.0)),
                        None => ub += b.2,
                    }
                    m.add_row("sep", f64::NEG_INFINITY, ub, terms);
                }
                any.push((w, 1.0));
            }
        }
        // 離せる対がなければ「0 ≥ 1」になり、解なしになる
        if any.is_empty() {
            let w = m.add_var("sep", VarKind::Continuous, 0.0, 0.0, 0.0);
            any.push((w, 1.0));
        }
        m.add_row("cap", 1.0, f64::INFINITY, any);
    }
}

// ---- 全体 ----

/// 決まった順の擬似乱数（SplitMix64）。
pub(crate) struct Rng(pub(crate) u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub(crate) fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j = self.below(i + 1);
            v.swap(i, j);
        }
    }
}

/// 全体最適化。良くなるたびに `on_better` を呼ぶ。中断されたら、そこまでの最も良い解を返す。
pub fn optimize(
    pb: &Problem,
    solver: &dyn MilpSolver,
    limits: GlobalLimits,
    cancel: &CancelToken,
    on_better: &mut dyn FnMut(Incumbent),
) -> GlobalResult {
    let t0 = Instant::now();
    let mut res = GlobalResult {
        status: GlobalStatus::NoSolution,
        best: None,
        rounds: 0,
        milps: 0,
        elapsed_ms: 0,
        cancelled: false,
        unplaced: Vec::new(),
    };
    if !valid(pb) {
        res.unplaced = pb.trains.iter().map(|t| t.id).collect();
        return res;
    }
    let left = || limits.time_limit_s.map(|l| l - t0.elapsed().as_secs_f64());
    let stop = || cancel.is_cancelled() || left().is_some_and(|l| l <= 0.0);
    let ix = Index::new(pb);
    let mut st = State::new(pb, &ix);
    let single = pb.sections.iter().all(|s| s.single);
    let mut rng = Rng(limits.seed);
    let n = pb.trains.len();
    let mut best: Option<Vec<Option<Path>>> = None;
    let mut best_key = (usize::MAX, f64::INFINITY);
    let mut report = |st: &State, rounds: u64| {
        let delay_s = st
            .paths
            .iter()
            .zip(&ix.exit)
            .filter_map(|(p, x)| Some((p.as_ref()?.exit.last()? - x.last()?) as f64 / 1000.0))
            .sum();
        on_better(Incumbent {
            j: st.cost(),
            delay_s,
            unplaced: st.unplaced(),
            rounds,
            elapsed_ms: t0.elapsed().as_millis() as u64,
        });
    };

    // 2. 実行可能解：固定の列車、発車の早い順に入れる
    if single {
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by_key(|&i| (!pb.trains[i].pinned, pb.trains[i].dep_ms, pb.trains[i].id));
        for i in order {
            if stop() {
                break;
            }
            if let Some(p) = st.insert(i) {
                st.place(i, p);
            }
        }
        st.compact();
        best_key = (st.unplaced(), st.cost());
        best = Some(st.paths.clone());
        report(&st, 0);
    }

    // 1. 小さい問題は、全列車の MILP で最適を示す
    let all: Vec<usize> = (0..n).collect();
    let empty = State::new(pb, &ix);
    let feasible = single && st.unplaced() == 0;
    let enough = feasible && limits.first_feasible;
    if n <= 64 && !stop() && !enough && !(feasible && best_key.1 < 1e-9) {
        let r = Sub {
            pb,
            ix: &ix,
            free: &all,
            rest: &empty,
            ub: if feasible { best_key.1 } else { f64::INFINITY },
        }
        .solve(
            solver,
            SolveLimits {
                time_limit_s: left().map(|l| if single { l / 2.0 } else { l }),
                node_limit: limits.time_limit_s.is_none().then_some(20_000),
                // 最初の解でよいときは、どんな解でも「最適」とみなして止める
                mip_rel_gap: if limits.first_feasible { 1e6 } else { 0.0 },
                seed: limits.seed,
                threads: 1,
            },
            limits.max_binaries,
            cancel,
        );
        match r {
            Milp::Better { paths, proven } => {
                res.milps += 1;
                let mut s2 = State::new(pb, &ix);
                for (i, p) in paths {
                    s2.place(i, p);
                }
                if s2.cost() < best_key.1 || !feasible {
                    st = s2;
                    best_key = (0, st.cost());
                    best = Some(st.paths.clone());
                    report(&st, 0);
                }
                res.status = if proven && !limits.first_feasible {
                    GlobalStatus::Optimal
                } else {
                    GlobalStatus::Feasible
                };
            }
            Milp::NoBetter => {
                res.milps += 1;
                res.status = if feasible {
                    GlobalStatus::Optimal
                } else {
                    GlobalStatus::Infeasible
                };
            }
            Milp::Unknown => {}
        }
    } else if feasible && best_key.1 < 1e-9 {
        res.status = GlobalStatus::Optimal; // 遅れなし
    }

    // 3. LNS
    let done = matches!(res.status, GlobalStatus::Optimal | GlobalStatus::Infeasible);
    if single && !done && n > 1 {
        let mut stall = 0u64;
        // 入らなかった回数。入りにくい列車を先に入れるための重み
        let mut absent = vec![1u64; n];
        while res.rounds < limits.max_rounds
            && (stall < limits.stall_rounds || best_key.0 > 0)
            && !stop()
            && best_key != (0, 0.0)
            && !(limits.first_feasible && best_key.0 == 0)
        {
            res.rounds += 1;
            stall += 1;
            let polish = st.unplaced() == 0 && stall % 200 == 199;
            // 外す列車：入っていない列車か、遅れの大きい列車と、その周り
            let missing: Vec<usize> = (0..n).filter(|&i| st.paths[i].is_none()).collect();
            let seed = if !missing.is_empty() {
                missing[rng.below(missing.len())]
            } else if rng.below(8) == 0 {
                rng.below(n)
            } else {
                let total = st.cost();
                let mut x = rng.unit() * total;
                (0..n)
                    .find(|&i| {
                        x -= st.paths[i].as_ref().map_or(0.0, |p| p.cost);
                        x <= 0.0
                    })
                    .unwrap_or_else(|| rng.below(n))
            };
            let mut set = st.neighbours(seed);
            set.retain(|&i| !pb.trains[i].pinned);
            rng.shuffle(&mut set);
            let q = if polish { 5 } else { 1 + rng.below(9) };
            set.truncate(q);
            set.insert(0, seed);
            let old_key = (st.unplaced(), st.cost());
            let old_absent: u64 = missing.iter().map(|&i| absent[i]).sum();
            let old: Vec<(usize, Option<Path>)> = set.iter().map(|&i| (i, st.remove(i))).collect();
            let undo = |st: &mut State| {
                for &i in &set {
                    st.remove(i);
                }
                for (i, p) in &old {
                    if let Some(p) = p {
                        st.place(*i, p.clone());
                    }
                }
            };
            if polish {
                let ub: f64 = old.iter().filter_map(|(_, p)| p.as_ref()).map(|p| p.cost).sum();
                res.milps += 1;
                let r = Sub {
                    pb,
                    ix: &ix,
                    free: &set,
                    rest: &st,
                    ub,
                }
                .solve(
                    solver,
                    SolveLimits {
                        time_limit_s: left().map(|l| l.clamp(0.05, 2.0)),
                        node_limit: Some(2_000),
                        mip_rel_gap: limits.mip_rel_gap,
                        seed: limits.seed,
                        threads: 1,
                    },
                    limits.max_binaries,
                    cancel,
                );
                match r {
                    Milp::Better { paths, .. } if paths.iter().map(|x| x.1.cost).sum::<f64>() < ub - 1e-6 => {
                        for (i, p) in paths {
                            st.place(i, p);
                        }
                    }
                    _ => undo(&mut st),
                }
            } else {
                let mut order = set.clone();
                match rng.below(4) {
                    0 => {}
                    1 => order.sort_by_key(|&i| (ix.enter[i][0], i)),
                    2 => order.sort_by(|&a, &b| ix.weight[b].total_cmp(&ix.weight[a]).then(a.cmp(&b))),
                    _ => rng.shuffle(&mut order),
                }
                for i in order {
                    if let Some(p) = st.insert(i) {
                        st.place(i, p);
                    }
                }
                let key = (st.unplaced(), st.cost());
                let accept = if missing.is_empty() {
                    // 少し悪い案も受け入れて、行き詰まりから抜ける（最も良い案は別に持つ）
                    key.0 == 0 && key.1 <= old_key.1.max(best_key.1 * 1.003)
                } else {
                    // 入りにくい列車が入るなら、入りやすい列車が外れてもよい
                    let now: u64 = (0..n).filter(|&i| st.paths[i].is_none()).map(|i| absent[i]).sum();
                    now <= old_absent
                };
                if !accept {
                    undo(&mut st);
                }
                for (a, p) in absent.iter_mut().zip(&st.paths) {
                    if p.is_none() {
                        *a += 1;
                    }
                }
            }
            let key = (st.unplaced(), st.cost());
            if key.0 < best_key.0 || (key.0 == best_key.0 && key.1 < best_key.1 - 1e-6) {
                best_key = key;
                best = Some(st.paths.clone());
                stall = 0;
                report(&st, res.rounds);
            }
        }
    }

    // 最も良い案を取り出し、詰めて、別の道で確かめる
    if let Some(b) = best {
        let mut s = State::new(pb, &ix);
        for (i, p) in b.into_iter().enumerate() {
            match p {
                Some(p) => s.place(i, p),
                None => res.unplaced.push(pb.trains[i].id),
            }
        }
        s.compact();
        if let Some(sch) = s.schedule() {
            if !single || verify(pb, &sch).is_empty() {
                res.best = Some(sch);
                if res.status != GlobalStatus::Optimal {
                    res.status = GlobalStatus::Feasible;
                }
            } else {
                res.status = GlobalStatus::NoSolution;
            }
        }
    }
    if res.best.is_none() && res.unplaced.is_empty() {
        res.unplaced = pb.trains.iter().map(|t| t.id).collect();
    }
    res.cancelled = cancel.is_cancelled();
    res.elapsed_ms = t0.elapsed().as_millis() as u64;
    res
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(crate) mod tests;
