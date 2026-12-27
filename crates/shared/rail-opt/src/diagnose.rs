//! 解けない競合の診断（DES-06 §7、OPT-015、T-507）：原因の列車と制約の、これ以上減らせない組と、
//! 対策の候補。
//!
//! 1. **列車を絞る**：列車を減らした問題は元の問題をゆるめたものなので、少数の列車だけで解がなければ
//!    全体にも解がない。固定どうしの重なり、入らなかった列車の周り、の順に「解なし」と示せる組を探す
//! 2. **減らす**：二分しながら外していき（QuickXplain）、1つでも外せば解ける組にする。はじめは列車、
//!    次に制約（固定・待機の上限・変更の許可・番線・単線）
//! 3. **対策**：組の制約を1つずつゆるめて、実際に解いて遅れと J を出す。別の原因も重なっていて
//!    まだ解けなければ、残る原因を同じやり方で調べて足し、合わせて解ける組にする（余分なものは除く）。
//!    単線が原因なら信号場（交換設備）と複線化も比べる
//!
//! 互いに別の原因があるときは、見つけた組の列車を1本外して繰り返す（[`DiagnoseLimits::max_conflicts`]）。
//!
//! trace: T-507

use crate::global::{optimize, GlobalLimits, GlobalStatus, Problem};
use crate::MilpSolver;
use rail_core::CancelToken;
use rail_timetable::repair::{planned, RStation, RTrain, Schedule};
use rail_timetable::TimeMs;
use serde::Serialize;
use std::collections::BTreeSet;
use std::time::Instant;

/// 待機の上限をゆるめるときの最大（画面で決められる上限と同じ 120 分）
const WAIT_CAP_MS: TimeMs = 7_200_000;
/// 待機の上限を探す刻み
const WAIT_STEP_MS: TimeMs = 30_000;
/// 信号場の位置を試す数（駅間を何等分するか）
const LOOP_PARTS: i64 = 8;
/// 1つの対策に合わせる変更の数の上限
const MAX_COMBO: usize = 4;

/// 矛盾の原因になる制約。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Cause {
    /// 動かさない列車（時刻の固定・自動調整で変えない）
    Pinned {
        train: i64,
    },
    /// 番線の固定（列車の `at` 番目の駅）
    TrackPinned {
        train: i64,
        at: usize,
    },
    MaxWait,
    NoNewStops,
    NoOriginDelay,
    NoTrackChange,
    /// 駅の着発線の数
    Tracks {
        station: usize,
    },
    /// 駅間が単線
    Single {
        section: usize,
    },
}

/// 対策。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    Unpin {
        train: i64,
    },
    UnpinTrack {
        train: i64,
        at: usize,
    },
    MaxWait {
        ms: TimeMs,
    },
    AllowNewStops,
    AllowOriginDelay,
    AllowTrackChange,
    AddTracks {
        station: usize,
        count: u8,
    },
    Double {
        section: usize,
    },
    /// 駅間の途中（小さい添字の駅から `at` の割合）に信号場を作る。`unpin` の固定も外す
    PassingLoop {
        section: usize,
        at: f64,
        unpin: Vec<i64>,
    },
}

impl Action {
    /// 建設が要る
    pub fn builds(&self) -> bool {
        matches!(
            self,
            Action::AddTracks { .. } | Action::Double { .. } | Action::PassingLoop { .. }
        )
    }
}

/// 対策をしたときに遅れる列車。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Late {
    pub train: i64,
    /// はじめて計画より遅く発車する駅（路線の駅の添字。新しい信号場なら None）
    pub station: Option<usize>,
    pub dep_ms: TimeMs,
    /// その駅での遅れと、終着の遅れ
    pub dep_delay_ms: TimeMs,
    pub end_delay_ms: TimeMs,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Fix {
    /// 合わせて行う変更（ふつうは1つ）
    pub actions: Vec<Action>,
    /// 矛盾している列車だけで解いたときの J と遅れ
    pub j: f64,
    pub late: Vec<Late>,
    /// この対策だけで路線全体が解けるか（時間内に分からなければ None）
    pub solves_all: Option<bool>,
}

/// 1つの矛盾。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Contradiction {
    pub trains: Vec<i64>,
    pub causes: Vec<Cause>,
    /// これ以上減らせないと確かめた（false なら、時間内に確かめられなかったものを含む）
    pub minimal: bool,
    /// 計画の時刻ではじめに重なる駅間と時刻
    pub section: Option<usize>,
    pub at_ms: Option<TimeMs>,
    pub fixes: Vec<Fix>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Diagnosis {
    pub conflicts: Vec<Contradiction>,
    /// 見つけた矛盾から列車を1本ずつ外した残りは解けるか（分からなければ None）
    pub rest_ok: Option<bool>,
    /// 問題はそのままで解けた（局所修復だけでは解けなかった場合など）
    pub solvable: bool,
    /// 矛盾を絞り込めなかったときに、路線全体が解けるようになった設定の変更
    pub hints: Vec<Action>,
    /// 解いた問題の数
    pub checks: u64,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DiagnoseLimits {
    /// 全体の時間の上限 [s]
    pub time_limit_s: f64,
    /// 解けるかどうかを1回調べる時間の上限 [s]
    pub check_s: f64,
    pub max_conflicts: usize,
}

impl Default for DiagnoseLimits {
    fn default() -> Self {
        Self {
            time_limit_s: 20.0,
            check_s: 2.0,
            max_conflicts: 3,
        }
    }
}

/// `items` は「だめ」と分かっている。1つでも外すとだめでなくなる組に減らす（QuickXplain）。前にある
/// ものほど残りやすい。
fn shrink<T: Clone>(items: &[T], bad: &mut dyn FnMut(&[T]) -> bool) -> Vec<T> {
    fn go<T: Clone>(base: &mut Vec<T>, added: bool, c: &[T], bad: &mut dyn FnMut(&[T]) -> bool) -> Vec<T> {
        if added && bad(base) {
            return Vec::new();
        }
        if c.len() <= 1 {
            return c.to_vec();
        }
        let (a, b) = c.split_at(c.len() / 2);
        let len = base.len();
        base.extend_from_slice(a);
        let mut out_b = go(base, true, b, bad);
        base.truncate(len);
        base.extend_from_slice(&out_b);
        let mut out = go(base, !out_b.is_empty(), a, bad);
        base.truncate(len);
        out.append(&mut out_b);
        out
    }
    go(&mut Vec::new(), false, items, bad)
}

struct Doctor<'a> {
    pb: &'a Problem,
    /// 人が決めた番線（番線の変更を許さない設定で固定した分を除く）
    hard: &'a BTreeSet<(i64, usize)>,
    solver: &'a dyn MilpSolver,
    limits: DiagnoseLimits,
    cancel: &'a CancelToken,
    t0: Instant,
    checks: u64,
    /// 時間内に分からなかった検査があった
    unsure: bool,
}

fn only(pb: &Problem, ids: &[i64]) -> Problem {
    let keep: BTreeSet<i64> = ids.iter().copied().collect();
    let mut q = pb.clone();
    q.trains.retain(|t| keep.contains(&t.id));
    q.tracks.retain(|x| keep.contains(&x.0));
    q
}

/// 小さい添字の駅から `at` の割合の所に、2線の信号場を作る。
fn with_loop(pb: &Problem, section: usize, at: f64) -> Problem {
    let mut q = pb.clone();
    q.stations.insert(section + 1, RStation { id: -1, tracks: 2 });
    q.sections.insert(section, q.sections[section]);
    if !q.main.is_empty() {
        q.main.insert(section + 1, None);
    }
    for t in &mut q.trains {
        let hit = t.secs().iter().position(|s| *s == section);
        for s in &mut t.stations {
            if *s > section {
                *s += 1;
            }
        }
        let Some(k) = hit else { continue };
        let run = t.run_ms[k];
        let f = if t.down { at } else { 1.0 - at };
        // 時刻に半端な秒が出ないよう、15 秒の単位で分ける
        let first = ((run as f64 * f / 15_000.0).round() as TimeMs * 15_000).clamp(0, run);
        t.stations.insert(k + 1, section + 1);
        t.run_ms[k] = first;
        t.run_ms.insert(k + 1, run - first);
        t.dwell_ms.insert(k + 1, None);
        for x in q.tracks.iter_mut().filter(|x| x.0 == t.id && x.1 > k) {
            x.1 += 1;
        }
    }
    q
}

impl Doctor<'_> {
    fn left(&self) -> f64 {
        if self.cancel.is_cancelled() {
            return 0.0;
        }
        let rem = self.limits.time_limit_s - self.t0.elapsed().as_secs_f64();
        if !rem.is_finite() || rem <= 0.0 {
            0.0
        } else {
            rem
        }
    }

    /// 解けるか。時間内に分からなければ None。
    fn feasible(&mut self, pb: &Problem) -> Option<bool> {
        let left = self.left();
        if left <= 0.0 {
            self.unsure = true;
            return None;
        }
        self.checks += 1;
        let r = optimize(
            pb,
            self.solver,
            GlobalLimits {
                time_limit_s: Some(left.min(self.limits.check_s)),
                max_rounds: 2_000,
                first_feasible: true,
                ..GlobalLimits::default()
            },
            self.cancel,
            &mut |_| {},
        );
        match (r.best.is_some(), r.status) {
            (true, _) => Some(true),
            (_, GlobalStatus::Infeasible) => Some(false),
            _ => {
                self.unsure = true;
                None
            }
        }
    }

    fn bad(&mut self, pb: &Problem) -> bool {
        self.feasible(pb) == Some(false)
    }

    /// 最も良い解（矛盾の列車だけの小さい問題に使う）
    fn best(&mut self, pb: &Problem) -> Option<Schedule> {
        let left = self.left();
        if left <= 0.0 {
            return None;
        }
        self.checks += 1;
        optimize(
            pb,
            self.solver,
            GlobalLimits {
                time_limit_s: Some(left.min(self.limits.check_s)),
                max_rounds: 2_000,
                stall_rounds: 1_000,
                ..GlobalLimits::default()
            },
            self.cancel,
            &mut |_| {},
        )
        .best
    }

    /// `causes` の制約をなくした問題。
    fn relaxed(&self, pb: &Problem, causes: &[Cause]) -> Problem {
        let mut q = pb.clone();
        let more = q.trains.len().min(200) as u8;
        for c in causes {
            match *c {
                Cause::Pinned { train } => unpin(&mut q, train),
                Cause::TrackPinned { train, at } => q.tracks.retain(|x| (x.0, x.1) != (train, at)),
                Cause::MaxWait => q.params.max_wait_ms = q.params.max_wait_ms.max(WAIT_CAP_MS),
                Cause::NoNewStops => q.params.allow_new_stops = true,
                Cause::NoOriginDelay => q.params.allow_origin_delay = true,
                Cause::NoTrackChange => {
                    q.params.allow_track_change = true;
                    q.tracks.retain(|x| self.hard.contains(&(x.0, x.1)));
                }
                Cause::Tracks { station } => {
                    let s = &mut q.stations[station];
                    s.tracks = s.tracks.saturating_add(more.max(1));
                    if let Some(m) = q.main.get_mut(station) {
                        *m = None;
                    }
                }
                Cause::Single { section } => q.sections[section].single = false,
            }
        }
        q
    }

    /// 問題に効いている、ゆるめられる制約。人が変えやすいものを前に置く。
    fn causes(&self, pb: &Problem) -> Vec<Cause> {
        let p = &pb.params;
        let mut v: Vec<Cause> = pb
            .trains
            .iter()
            .filter(|t| t.pinned)
            .map(|t| Cause::Pinned { train: t.id })
            .collect();
        v.extend(
            pb.tracks
                .iter()
                .filter(|x| self.hard.contains(&(x.0, x.1)))
                .map(|x| Cause::TrackPinned { train: x.0, at: x.1 }),
        );
        if !p.allow_new_stops {
            v.push(Cause::NoNewStops);
        }
        if !p.allow_origin_delay {
            v.push(Cause::NoOriginDelay);
        }
        if !p.allow_track_change {
            v.push(Cause::NoTrackChange);
        }
        if p.max_wait_ms < WAIT_CAP_MS {
            v.push(Cause::MaxWait);
        }
        let st: BTreeSet<usize> = pb
            .trains
            .iter()
            .flat_map(|t| t.stations.iter().copied())
            .collect();
        let se: BTreeSet<usize> = pb.trains.iter().flat_map(RTrain::secs).collect();
        v.extend(st.into_iter().map(|station| Cause::Tracks { station }));
        v.extend(
            se.into_iter()
                .filter(|s| pb.sections[*s].single)
                .map(|section| Cause::Single { section }),
        );
        v
    }

    /// 解がないと示せる列車の組を探す。
    fn find(&mut self, pb: &Problem, hint: &[i64]) -> Option<Vec<i64>> {
        // 固定どうしの重なりは、それだけで解がない
        for (a, b, ..) in overlaps(pb, true) {
            if self.left() <= 0.0 {
                return None;
            }
            let v = vec![a, b];
            if self.bad(&only(pb, &v)) {
                return Some(v);
            }
        }
        for (v, ..) in station_overlaps(pb, true) {
            if self.left() <= 0.0 {
                return None;
            }
            if self.bad(&only(pb, &v)) {
                return Some(v);
            }
        }
        let all: Vec<i64> = pb.trains.iter().map(|t| t.id).collect();
        if all.len() <= 12 {
            return self.bad(pb).then_some(all);
        }
        let mut seeds: Vec<i64> = hint.iter().copied().filter(|h| all.contains(h)).collect();
        for (a, b, ..) in overlaps(pb, false) {
            for x in [a, b] {
                if !seeds.contains(&x) {
                    seeds.push(x);
                }
            }
            if seeds.len() >= 8 {
                break;
            }
        }
        if seeds.len() < 8 {
            for (ids, ..) in station_overlaps(pb, false) {
                for x in ids {
                    if !seeds.contains(&x) {
                        seeds.push(x);
                    }
                }
                if seeds.len() >= 8 {
                    break;
                }
            }
        }
        seeds.truncate(8);
        for size in [6usize, 12, 24, 48] {
            for &s in &seeds {
                if self.left() <= 0.0 {
                    return None;
                }
                let v = around(pb, s, size);
                if self.bad(&only(pb, &v)) {
                    return Some(v);
                }
            }
        }
        (all.len() <= 64 && self.bad(pb)).then_some(all)
    }

    /// 解けない問題 `pb` の、1つでも外せば（ほかの制約がなければ）解ける制約の組。
    fn core(&mut self, pb: &Problem) -> Vec<Cause> {
        let all = self.causes(pb);
        let without =
            |v: &[Cause]| -> Vec<Cause> { all.iter().filter(|c| !v.contains(c)).copied().collect() };
        let mut v = shrink(&all, &mut |v| {
            let q = self.relaxed(pb, &without(v));
            self.bad(&q)
        });
        let q = self.relaxed(pb, &without(&v));
        if !self.bad(&q) {
            v = all; // 途中で分からなかった検査があった
        }
        v.sort_unstable();
        v
    }

    /// 原因 `causes` のそれぞれをゆるめて解けるようにする、制約の組（重なりは除く）。
    fn corrections(&mut self, sub: &Problem, causes: &[Cause]) -> Vec<Vec<Cause>> {
        let mut out: Vec<Vec<Cause>> = Vec::new();
        for &c in causes {
            let mut set = vec![c];
            let mut ok = false;
            while !ok {
                let q = self.relaxed(sub, &set);
                match self.feasible(&q) {
                    Some(true) => ok = true,
                    Some(false) if set.len() < MAX_COMBO => {
                        // 残る原因のうち、それで解けるものを（なければ最初のものを）足す
                        let more = self.core(&q);
                        let last = more.iter().copied().find(|x| {
                            let q = self.relaxed(&q, &[*x]);
                            self.feasible(&q) == Some(true)
                        });
                        match last.or(more.first().copied()) {
                            Some(x) => set.push(x),
                            None => break,
                        }
                    }
                    _ => break,
                }
            }
            if !ok {
                continue;
            }
            // なくても解けるものを除く
            for x in set.clone() {
                let less: Vec<Cause> = set.iter().copied().filter(|y| *y != x).collect();
                if !less.is_empty() && self.feasible(&self.relaxed(sub, &less)) == Some(true) {
                    set = less;
                }
            }
            set.sort_unstable();
            if !out.contains(&set) {
                out.push(set);
            }
        }
        out
    }

    fn contradiction(&mut self, pb: &Problem, trains: Vec<i64>) -> Contradiction {
        self.unsure = false;
        let mut ids = shrink(&trains, &mut |v| self.bad(&only(pb, v)));
        if !self.bad(&only(pb, &ids)) {
            ids = trains; // 途中で分からなかった検査があった
        }
        ids.sort_unstable();
        let sub = only(pb, &ids);
        let causes = self.core(&sub);
        let minimal = !self.unsure;
        let first = overlaps(&sub, false).into_iter().next();
        let st_first = station_overlaps(&sub, false).into_iter().next();
        let section = causes
            .iter()
            .find_map(|c| match c {
                Cause::Single { section } => Some(*section),
                _ => None,
            })
            .or(first.map(|x| x.2));
        let fixes = self.fixes(&sub, &causes);
        Contradiction {
            trains: ids,
            causes,
            minimal,
            section,
            at_ms: first.map(|x| x.3).or(st_first.map(|x| x.2)),
            fixes,
        }
    }

    /// 変更をまとめて行う（駅の添字が変わる信号場は最後に置くこと）。
    fn apply_all(&self, pb: &Problem, actions: &[Action]) -> Problem {
        actions.iter().fold(pb.clone(), |q, a| self.apply(&q, a))
    }

    fn apply(&self, pb: &Problem, a: &Action) -> Problem {
        match a {
            Action::Unpin { train } => self.relaxed(pb, &[Cause::Pinned { train: *train }]),
            Action::UnpinTrack { train, at } => self.relaxed(
                pb,
                &[Cause::TrackPinned {
                    train: *train,
                    at: *at,
                }],
            ),
            Action::MaxWait { ms } => {
                let mut q = pb.clone();
                q.params.max_wait_ms = *ms;
                q
            }
            Action::AllowNewStops => self.relaxed(pb, &[Cause::NoNewStops]),
            Action::AllowOriginDelay => self.relaxed(pb, &[Cause::NoOriginDelay]),
            Action::AllowTrackChange => self.relaxed(pb, &[Cause::NoTrackChange]),
            Action::AddTracks { station, count } => {
                let mut q = pb.clone();
                if let Some(s) = q.stations.get_mut(*station) {
                    s.tracks = s.tracks.saturating_add(*count);
                }
                if let Some(m) = q.main.get_mut(*station) {
                    *m = None;
                }
                q
            }
            Action::Double { section } => self.relaxed(pb, &[Cause::Single { section: *section }]),
            Action::PassingLoop {
                section,
                at,
                unpin: u,
            } => {
                let mut q = with_loop(pb, *section, *at);
                u.iter().for_each(|t| unpin(&mut q, *t));
                q
            }
        }
    }

    /// 対策をした問題を解いて、効果をつける。解けなければ None。
    fn fix(&mut self, sub: &Problem, actions: Vec<Action>) -> Option<Fix> {
        let q = self.apply_all(sub, &actions);
        let s = self.best(&q)?;
        let new = actions.iter().find_map(|a| match a {
            Action::PassingLoop { section, .. } => Some(section + 1),
            _ => None,
        });
        let mut late: Vec<Late> = q
            .trains
            .iter()
            .filter_map(|t| {
                let tm = s.times.get(&t.id)?;
                let end = *s.delay_ms.get(&t.id)?;
                let plan = planned(t).0;
                let map_station = |j: usize| match new {
                    Some(x) if j == x => None,
                    Some(x) if j > x => Some(j - 1),
                    _ => Some(j),
                };
                if let Some(k) = (0..plan.len()).find(|&k| tm.dep[k].is_some_and(|d| d > plan[k])) {
                    let dep = tm.dep[k]?;
                    let j = t.stations[k];
                    return Some(Late {
                        train: t.id,
                        station: map_station(j),
                        dep_ms: dep,
                        dep_delay_ms: dep - plan[k],
                        end_delay_ms: end,
                    });
                }
                // 発車は定刻だが終着到着だけ遅れる場合（複線の最終駅間での続行減速など）
                if end > 0 {
                    let last = t.stations.len().checked_sub(1)?;
                    let arr = tm.arr.get(last).copied().flatten()?;
                    return Some(Late {
                        train: t.id,
                        station: map_station(t.stations[last]),
                        dep_ms: arr,
                        dep_delay_ms: 0,
                        end_delay_ms: end,
                    });
                }
                None
            })
            .collect();
        late.sort_by_key(|l| (-l.end_delay_ms, l.train));
        Some(Fix {
            actions,
            j: s.j,
            late,
            solves_all: None,
        })
    }

    fn fixes(&mut self, sub: &Problem, causes: &[Cause]) -> Vec<Fix> {
        let mut out: Vec<Fix> = Vec::new();
        for set in self.corrections(sub, causes) {
            for f in self.carry_out(sub, &set) {
                if !out.iter().any(|x| x.actions == f.actions) {
                    out.push(f);
                }
            }
        }
        // 建設の要らないもの、影響の小さいものを先に
        let key = |f: &Fix| (f.actions.iter().any(Action::builds), f.j);
        out.sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal));
        for f in &mut out {
            let q = self.apply_all(self.pb, &f.actions);
            f.solves_all = if q.trains.len() == sub.trains.len() {
                Some(true)
            } else {
                self.feasible(&q)
            };
        }
        out
    }

    /// 制約の組 `set` をゆるめる対策。待機の上限と着発線の数は、解ける最も小さい値にする。単線があれば、
    /// 複線化と信号場の2通りになる。
    fn carry_out(&mut self, sub: &Problem, set: &[Cause]) -> Vec<Fix> {
        let mut acts: Vec<Action> = Vec::new();
        let (mut wait, mut single) = (false, None);
        let mut stations = Vec::new();
        for c in set {
            match *c {
                Cause::Pinned { train } => acts.push(Action::Unpin { train }),
                Cause::TrackPinned { train, at } => acts.push(Action::UnpinTrack { train, at }),
                Cause::NoNewStops => acts.push(Action::AllowNewStops),
                Cause::NoOriginDelay => acts.push(Action::AllowOriginDelay),
                Cause::NoTrackChange => acts.push(Action::AllowTrackChange),
                Cause::MaxWait => wait = true,
                Cause::Tracks { station } => stations.push(station),
                // 2か所目からの単線は複線化だけを試す
                Cause::Single { section } if single.is_none() => single = Some(section),
                Cause::Single { section } => acts.push(Action::Double { section }),
            }
        }
        let mut ways: Vec<Option<bool>> = vec![None];
        if single.is_some() {
            ways = vec![Some(true), Some(false)];
        }
        let mut out = Vec::new();
        for double in ways {
            let mut a = acts.clone();
            if let (Some(section), Some(true)) = (single, double) {
                a.push(Action::Double { section });
            }
            let most = |a: &mut Vec<Action>| {
                if wait {
                    a.push(Action::MaxWait { ms: WAIT_CAP_MS });
                }
            };
            if !stations.is_empty() {
                let found = (1..=3u8).find_map(|count| {
                    let mut b = a.clone();
                    b.extend(
                        stations
                            .iter()
                            .map(|&station| Action::AddTracks { station, count }),
                    );
                    let tracks = b.clone();
                    most(&mut b);
                    if let (Some(section), Some(false)) = (single, double) {
                        return self.passing_loop(sub, &b, section).map(|_| tracks);
                    }
                    let q = self.apply_all(sub, &b);
                    (self.feasible(&q) == Some(true)).then_some(tracks)
                });
                match found {
                    Some(b) => a = b,
                    None => continue,
                }
            }
            if let (Some(section), Some(false)) = (single, double) {
                if !wait {
                    out.extend(self.passing_loop(sub, &a, section));
                    continue;
                }
                // 信号場と待機の上限を合わせる場合も、上限を最小の値に絞る
                let mut with_cap = a.clone();
                with_cap.push(Action::MaxWait { ms: WAIT_CAP_MS });
                if let Some(found) = self.passing_loop(sub, &with_cap, section) {
                    if let Some(loop_act) = found
                        .actions
                        .into_iter()
                        .find(|x| matches!(x, Action::PassingLoop { .. }))
                    {
                        let mut base_acts = a.clone();
                        base_acts.push(loop_act.clone());
                        let q = self.apply_all(sub, &base_acts);
                        if self.feasible(&q) == Some(true) {
                            out.extend(self.fix(sub, base_acts));
                        } else if let Some(ms) = self.min_wait(&q) {
                            let mut min_acts = a;
                            min_acts.push(Action::MaxWait { ms });
                            min_acts.push(loop_act);
                            out.extend(self.fix(sub, min_acts));
                        }
                    }
                }
                continue;
            }
            if wait {
                let q = self.apply_all(sub, &a);
                match self.min_wait(&q) {
                    Some(ms) => a.push(Action::MaxWait { ms }),
                    None => continue,
                }
            }
            out.extend(self.fix(sub, a));
        }
        out
    }

    /// 解ける最も短い待機の上限
    fn min_wait(&mut self, sub: &Problem) -> Option<TimeMs> {
        let cur = sub.params.max_wait_ms.max(0);
        let ok = |d: &mut Self, ms: TimeMs| {
            let mut q = sub.clone();
            q.params.max_wait_ms = ms;
            d.feasible(&q) == Some(true)
        };
        let (mut lo, mut hi) = (cur / WAIT_STEP_MS, WAIT_CAP_MS / WAIT_STEP_MS);
        if !ok(self, hi * WAIT_STEP_MS) {
            return None;
        }
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if ok(self, mid * WAIT_STEP_MS) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        Some(hi * WAIT_STEP_MS)
    }

    /// 駅間の途中の信号場：位置を変えて最も良いもの。固定のままでは待てないときは、固定も1本
    /// （だめなら全部）外して比べる。
    fn passing_loop(&mut self, sub: &Problem, with: &[Action], section: usize) -> Option<Fix> {
        let base = self.apply_all(sub, with);
        let pins: Vec<i64> = base.trains.iter().filter(|t| t.pinned).map(|t| t.id).collect();
        let mut tries: Vec<Vec<Vec<i64>>> = vec![vec![Vec::new()]];
        tries.push(pins.iter().map(|p| vec![*p]).collect());
        if pins.len() > 1 {
            tries.push(vec![pins]);
        }
        for group in tries {
            let mut best: Option<Fix> = None;
            for u in group {
                for part in 1..LOOP_PARTS {
                    let a = Action::PassingLoop {
                        section,
                        at: part as f64 / LOOP_PARTS as f64,
                        unpin: u.clone(),
                    };
                    let all = with.iter().cloned().chain([a]).collect();
                    if let Some(f) = self.fix(sub, all) {
                        if best.as_ref().is_none_or(|b| f.j < b.j - 1e-6) {
                            best = Some(f);
                        }
                    }
                }
            }
            if best.is_some() {
                return best;
            }
        }
        None
    }
}

fn unpin(q: &mut Problem, id: i64) {
    for t in q.trains.iter_mut().filter(|t| t.id == id) {
        t.pinned = false;
    }
}

/// 計画の時刻で単線の駅間が重なる2列車：（列車, 列車, 駅間, 重なりの始まり）を時刻の順に。
fn overlaps(pb: &Problem, pinned_only: bool) -> Vec<(i64, i64, usize, TimeMs)> {
    let mut occ: Vec<Vec<(TimeMs, TimeMs, i64)>> = vec![Vec::new(); pb.sections.len()];
    for t in pb.trains.iter().filter(|t| t.pinned || !pinned_only) {
        let (enter, exit) = planned(t);
        for ((s, e), x) in t.secs().into_iter().zip(enter).zip(exit) {
            occ[s].push((e, x, t.id));
        }
    }
    let mut out = Vec::new();
    for (s, v) in occ.iter_mut().enumerate() {
        if !pb.sections[s].single {
            continue;
        }
        v.sort_unstable();
        for (i, a) in v.iter().enumerate() {
            for b in v[i + 1..].iter().take_while(|b| b.0 < a.1 + pb.params.h_ms) {
                if a.2 != b.2 {
                    out.push((a.2, b.2, s, b.0));
                }
            }
        }
    }
    out.sort_by_key(|x| (x.3, x.0, x.1));
    out
}

/// 計画の時刻で駅の着発線数または番線の固定が重なる列車の組：（列車群, 駅, 重なりの始まり）を時刻の順に。
fn station_overlaps(pb: &Problem, pinned_only: bool) -> Vec<(Vec<i64>, usize, TimeMs)> {
    const PASS_MS: TimeMs = 1_000;
    type Stay = (TimeMs, TimeMs, i64, Option<i64>);
    let mut stays: Vec<Vec<Stay>> = vec![Vec::new(); pb.stations.len()];
    for t in pb.trains.iter().filter(|t| t.pinned || !pinned_only) {
        let (enter, exit) = planned(t);
        let n = t.stations.len();
        for (k, &j) in t.stations.iter().enumerate() {
            let a = if k == 0 { enter[0] } else { exit[k - 1] };
            let d = if k + 1 == n { a } else { enter[k] };
            let end = d.max(a + PASS_MS);
            let req = pb
                .tracks
                .iter()
                .find(|x| x.0 == t.id && x.1 == k)
                .map(|x| x.2)
                .or_else(|| {
                    let passes = k > 0 && k + 1 < n && t.dwell_ms[k].is_none();
                    if passes {
                        pb.main.get(j).copied().flatten()
                    } else {
                        None
                    }
                });
            stays[j].push((a, end, t.id, req));
        }
    }
    let mut out = Vec::new();
    for (j, v) in stays.iter_mut().enumerate() {
        let cap = usize::from(pb.stations[j].tracks.max(1));
        v.sort_unstable();
        for (i, a) in v.iter().enumerate() {
            let mut active = vec![a.2];
            for b in &v[..i] {
                if b.1 > a.0 && b.2 != a.2 {
                    if a.3.is_some() && a.3 == b.3 {
                        let mut pair = vec![b.2, a.2];
                        pair.sort_unstable();
                        out.push((pair, j, a.0));
                    }
                    if !active.contains(&b.2) {
                        active.push(b.2);
                    }
                }
            }
            if active.len() > cap {
                active.sort_unstable();
                active.truncate(cap + 1);
                out.push((active, j, a.0));
            }
        }
    }
    out.sort_by_key(|x| (x.2, x.1, x.0.clone()));
    out.dedup();
    out
}

/// 列車 `id` と、同じ駅間を近い時刻に通る列車（合わせて `size` 本まで）。
fn around(pb: &Problem, id: i64, size: usize) -> Vec<i64> {
    let spans = |t: &RTrain| -> Vec<(usize, TimeMs, TimeMs)> {
        let (e, x) = planned(t);
        t.secs()
            .into_iter()
            .zip(e.into_iter().zip(x))
            .map(|(s, (e, x))| (s, e, x))
            .collect()
    };
    let Some(me) = pb.trains.iter().find(|t| t.id == id).map(spans) else {
        return Vec::new();
    };
    let mut near: Vec<(TimeMs, i64)> = pb
        .trains
        .iter()
        .filter(|t| t.id != id)
        .filter_map(|t| {
            let gap = spans(t)
                .iter()
                .flat_map(|(s, e, x)| {
                    me.iter()
                        .filter(move |m| m.0 == *s)
                        .map(move |m| (m.1 - x).max(e - m.2).max(0))
                })
                .min()?;
            Some((gap, t.id))
        })
        .collect();
    near.sort_unstable();
    std::iter::once(id)
        .chain(near.into_iter().map(|x| x.1))
        .take(size)
        .collect()
}

/// 解けない問題 `pb` の原因と対策を調べる。`hard` は人が決めた番線（列車, 駅の並びでの位置）、`hint` は
/// 最適化で入らなかった列車。
pub fn diagnose(
    pb: &Problem,
    hard: &BTreeSet<(i64, usize)>,
    hint: &[i64],
    solver: &dyn MilpSolver,
    limits: DiagnoseLimits,
    cancel: &CancelToken,
) -> Diagnosis {
    let def = DiagnoseLimits::default();
    let limits = DiagnoseLimits {
        time_limit_s: if !limits.time_limit_s.is_finite() || limits.time_limit_s <= 0.0 {
            0.0
        } else {
            limits.time_limit_s
        },
        check_s: if !limits.check_s.is_finite() || limits.check_s <= 0.0 {
            def.check_s
        } else {
            limits.check_s
        },
        max_conflicts: limits.max_conflicts,
    };
    let mut d = Doctor {
        pb,
        hard,
        solver,
        limits,
        cancel,
        t0: Instant::now(),
        checks: 0,
        unsure: false,
    };
    let mut out = Diagnosis {
        conflicts: Vec::new(),
        rest_ok: None,
        solvable: false,
        hints: Vec::new(),
        checks: 0,
        elapsed_ms: 0,
    };
    let mut rest = pb.clone();
    while out.conflicts.len() < limits.max_conflicts {
        let Some(v) = d.find(&rest, hint) else { break };
        let c = d.contradiction(&rest, v);
        // 動かせない列車どうしなら後の列車、そうでなければ動かせる列車を外して、ほかの矛盾を探す
        let drop = c
            .trains
            .iter()
            .filter_map(|id| rest.trains.iter().find(|t| t.id == *id))
            .max_by_key(|t| (!t.pinned, t.dep_ms, t.id))
            .map(|t| t.id);
        out.conflicts.push(c);
        let Some(drop) = drop else { break };
        rest.trains.retain(|t| t.id != drop);
        rest.tracks.retain(|x| x.0 != drop);
    }
    out.rest_ok = d.feasible(&rest);
    out.solvable = out.conflicts.is_empty() && out.rest_ok == Some(true);
    if out.conflicts.is_empty() && !out.solvable {
        let p = &pb.params;
        let mut tries = Vec::new();
        if !p.allow_new_stops {
            tries.push(Action::AllowNewStops);
        }
        if !p.allow_origin_delay {
            tries.push(Action::AllowOriginDelay);
        }
        if !p.allow_track_change {
            tries.push(Action::AllowTrackChange);
        }
        tries.extend(
            [1_200_000, 3_600_000, WAIT_CAP_MS]
                .into_iter()
                .filter(|ms| *ms > p.max_wait_ms)
                .map(|ms| Action::MaxWait { ms }),
        );
        for a in tries {
            let waits = |x: &Action| matches!(x, Action::MaxWait { .. });
            if waits(&a) && out.hints.iter().any(waits) {
                continue; // もっと短い上限で解けた
            }
            let q = d.apply(pb, &a);
            if d.feasible(&q) == Some(true) {
                out.hints.push(a);
            }
        }
    }
    out.checks = d.checks;
    out.elapsed_ms = d.t0.elapsed().as_millis() as u64;
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
