//! 局所修復（自動調整）：単線交換と急行の追越し（DES-06 §5、T-503・T-504）。
//!
//! 路線を「駅」と「駅間」の並びとしてみる。各駅間で列車が通る順（先後）を決めると、各列車の
//! 最早の時刻が決まる（[`schedule`]）。競合は「先後を決めていない2列車が同じ駅間を重なって使う」
//! こと。最も早い競合から、どちらを先に通すかの2案を時刻にして評価関数 J で比べ、小さい方の
//! 先後を固定して繰り返す（[`auto_adjust`]、DES-06 §5.5）。
//!
//! - 単線の駅間：1閉塞。先の列車が駅間を出てから `h_ms` 後でないと、次の列車は入れない（向きを問わない）
//! - 複線の駅間：逆向きは干渉しない。同じ向きは入る時刻・出る時刻とも `follow_ms` 以上あける
//!   （後の列車は駅間の中で速度を落として続行する）
//! - 待つ列車は駅で止まる。通過予定なら臨時の停車（減速・加速の損失 `stop_loss_ms` ずつ）。
//!   待てるのは2線以上の駅だけ（始発駅は発車を遅らせる）
//! - 停車予定の列車が後の同じ向きの列車に抜かれる（追越し）ときは待避線に入る：番線変更（π）と
//!   進入の損失 `refuge_loss_ms`
//!
//! ```text
//! J = Σ w_k · 終着の遅れ[s] + μ · Σ 延長した停車時間[s] + ν · 臨時停車の数 + π · 番線変更の数
//! （既定 μ = 0.1、ν = 30、π = 10。1回の待機が Wmax = 600 s を超える案は採らない）
//! ```
//!
//! 例題1・2（単線）・例題3（複線の追越し）の数値は DES-06 §8 と
//! `docs/design/trace/single_line_examples.py`（全探索の最適値）に一致する。駅構内の進路・番線の
//! 競合（例題4）は [`station_proposals`]。
//!
//! trace: T-503, T-504

use crate::blocking::Resource;
use crate::time::{round_up, TimeMs, SECOND};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 駅。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RStation {
    pub id: i64,
    /// 着発線の数（2 以上なら交換・待避できる）
    pub tracks: u8,
}

/// 駅間（`stations[i]` と `stations[i+1]` の間）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RSection {
    pub single: bool,
}

/// 調整する列車。駅の添字は路線の並び（下りは増える向き）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RTrain {
    pub id: i64,
    pub weight: f64,
    pub down: bool,
    /// 走る駅（進む順、連続）
    pub stations: Vec<usize>,
    /// 始発の発車時刻
    pub dep_ms: TimeMs,
    /// 駅間ごとの運転時分（前の駅を出てから次の駅に着く・通るまで。計画の停車による加減速を含む）
    pub run_ms: Vec<TimeMs>,
    /// 途中駅ごとの計画の停車時間（None は通過）。長さは駅の数（始発・終着は使わない）
    pub dwell_ms: Vec<Option<TimeMs>>,
    /// 自動調整で変えない
    #[serde(default)]
    pub pinned: bool,
}

impl RTrain {
    /// 通る駅間の添字（進む順）
    pub fn secs(&self) -> Vec<usize> {
        self.stations.windows(2).map(|w| w[0].min(w[1])).collect()
    }
}

/// 調整の設定（DES-06 §5.1・§5.4）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RepairParams {
    /// 単線の交換・続行の最小間隔（先の列車が駅間を出てから次の列車が入るまで）
    pub h_ms: TimeMs,
    /// 複線の続行の最小間隔（入る・出る時刻の差）
    pub follow_ms: TimeMs,
    /// 臨時停車の損失（減速、加速それぞれ）
    pub stop_loss_ms: TimeMs,
    /// 待避線に入る損失（分岐器の制限）
    pub refuge_loss_ms: TimeMs,
    pub mu: f64,
    pub nu: f64,
    pub pi: f64,
    /// 1回の待機（延長した停車）の上限
    pub max_wait_ms: TimeMs,
    pub policy: Policy,
    pub max_iter: usize,
    /// 通過予定の駅に運転停車を足してよい（T-505 の変更の許可）
    #[serde(default = "yes")]
    pub allow_new_stops: bool,
    /// 始発の発車を繰り下げてよい
    #[serde(default = "yes")]
    pub allow_origin_delay: bool,
    /// 番線を変えてよい（だめなら待避線に入る追越しもしない）
    #[serde(default = "yes")]
    pub allow_track_change: bool,
}

fn yes() -> bool {
    true
}

impl Default for RepairParams {
    fn default() -> Self {
        Self {
            h_ms: 30 * SECOND,
            follow_ms: 90 * SECOND,
            stop_loss_ms: 20 * SECOND,
            refuge_loss_ms: 10 * SECOND,
            mu: 0.1,
            nu: 30.0,
            pi: 10.0,
            max_wait_ms: 600 * SECOND,
            policy: Policy::ExpressFirst,
            max_iter: 200,
            allow_new_stops: true,
            allow_origin_delay: true,
            allow_track_change: true,
        }
    }
}

/// 優先方針（DES-06 §5.4）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Policy {
    /// 種別の重みどおり（既定）
    ExpressFirst,
    /// 先に来る列車を先に通す（重みはすべて 1、追越しをしない）
    FirstCome,
    /// 全列車の遅れの合計を最小に（重みはすべて 1、追越しも可）
    MinDelay,
}

/// 列車の調整後の時刻。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RTimes {
    /// 駅ごとの着（始発は None）
    pub arr: Vec<Option<TimeMs>>,
    /// 駅ごとの発・通過（終着は None）
    pub dep: Vec<Option<TimeMs>>,
    /// 臨時停車した駅の添字（列車の駅の並びでの位置）
    pub new_stops: Vec<usize>,
    /// 待避線に入った駅の位置
    pub refuge: Vec<usize>,
}

/// 調整の結果。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Schedule {
    pub times: BTreeMap<i64, RTimes>,
    pub j: f64,
    /// 列車ごとの終着の遅れ [ms]
    pub delay_ms: BTreeMap<i64, TimeMs>,
}

/// 先後の決め（駅間 `section` で `first` を `second` より先に通す）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Decision {
    pub section: usize,
    pub first: i64,
    pub second: i64,
}

/// 計画の入る・出る時刻（駅間ごと）。
pub fn planned(t: &RTrain) -> (Vec<TimeMs>, Vec<TimeMs>) {
    let mut enter = Vec::new();
    let mut exit = Vec::new();
    let mut tm = t.dep_ms;
    for k in 0..t.run_ms.len() {
        if k > 0 {
            tm += t.dwell_ms[k].unwrap_or(0);
        }
        enter.push(tm);
        tm += t.run_ms[k];
        exit.push(tm);
    }
    (enter, exit)
}

/// 先後の決め `ds` だけを守る最早の時刻を求める（決めていない2列車は互いに縛らない）。
/// デッドロック・待てない駅での待機・上限を超える待機は None。
pub fn schedule(
    stations: &[RStation],
    sections: &[RSection],
    trains: &[RTrain],
    ds: &[Decision],
    p: &RepairParams,
) -> Option<Schedule> {
    let mut by_id: BTreeMap<i64, &RTrain> = BTreeMap::new();
    for t in trains {
        let n = t.stations.len();
        if n < 2 || t.run_ms.len() + 1 != n || t.dwell_ms.len() != n {
            return None;
        }
        if t.stations.iter().any(|&st| st >= stations.len()) {
            return None;
        }
        if t.secs().iter().any(|&sec| sec >= sections.len()) {
            return None;
        }
        if by_id.insert(t.id, t).is_some() {
            return None;
        }
    }
    // 先後の決めを（駅間, 後の列車）で引く。計画の時刻と駅間の並びも先に求めておく
    let mut before: BTreeMap<(usize, i64), Vec<i64>> = BTreeMap::new();
    for d in ds {
        by_id.get(&d.first)?;
        before.entry((d.section, d.second)).or_default().push(d.first);
    }
    let plan: BTreeMap<i64, (Vec<usize>, Vec<TimeMs>)> =
        trains.iter().map(|t| (t.id, (t.secs(), planned(t).0))).collect();
    let mut enter: BTreeMap<(i64, usize), TimeMs> = BTreeMap::new();
    let mut exit: BTreeMap<(i64, usize), TimeMs> = BTreeMap::new();
    let mut result: BTreeMap<i64, RTimes> = BTreeMap::new();
    for _ in 0..(trains.len() * 10 + 20) {
        let mut changed = false;
        for t in trains {
            let (secs, plan_enter) = &plan[&t.id];
            let n = t.stations.len();
            let mut times = RTimes {
                arr: vec![None; n],
                dep: vec![None; n],
                new_stops: Vec::new(),
                refuge: Vec::new(),
            };
            let mut prev_exit: TimeMs = 0; // 前の駅間を出た（この駅に着く・通る）時刻
            let mut ok = true;
            let mut e_map: BTreeMap<(i64, usize), TimeMs> = BTreeMap::new();
            let mut x_map: BTreeMap<(i64, usize), TimeMs> = BTreeMap::new();
            for (k, &s) in secs.iter().enumerate() {
                // 先に通すと決めた列車からの制約
                let mut req_enter: Option<TimeMs> = None;
                let mut req_exit: Option<TimeMs> = None;
                let mut overtaken = false;
                for first in before.get(&(s, t.id)).into_iter().flatten() {
                    let lead = by_id.get(first)?;
                    let same = lead.down == t.down;
                    let (Some(le), Some(lx)) = (enter.get(&(*first, s)), exit.get(&(*first, s))) else {
                        ok = false;
                        break;
                    };
                    if sections[s].single {
                        req_enter = Some(req_enter.map_or(lx + p.h_ms, |r| r.max(lx + p.h_ms)));
                    } else if same {
                        req_enter = Some(req_enter.map_or(le + p.follow_ms, |r| r.max(le + p.follow_ms)));
                        req_exit = Some(req_exit.map_or(lx + p.follow_ms, |r| r.max(lx + p.follow_ms)));
                    }
                    if same {
                        // 計画では自分が先だった同じ向きの列車に先を譲る＝追越される
                        let (secs_l, pe_l) = &plan[first];
                        if let Some(ks) = secs_l.iter().position(|x| *x == s) {
                            overtaken |= pe_l[ks] > plan_enter[k];
                        }
                    }
                }
                if !ok {
                    break;
                }
                let dep;
                let mut accel = false;
                if k == 0 {
                    dep = req_enter.map_or(t.dep_ms, |r| r.max(t.dep_ms));
                    if dep - t.dep_ms > p.max_wait_ms {
                        return None;
                    }
                    if (t.pinned || !p.allow_origin_delay) && dep > t.dep_ms {
                        return None;
                    }
                } else {
                    let planned_dwell = t.dwell_ms[k];
                    let base = prev_exit + planned_dwell.unwrap_or(0);
                    match req_enter {
                        Some(r) if r > base => {
                            // 駅で待つ
                            if t.pinned || stations[t.stations[k]].tracks < 2 {
                                return None;
                            }
                            if (planned_dwell.is_none() && !p.allow_new_stops)
                                || (planned_dwell.is_some() && overtaken && !p.allow_track_change)
                            {
                                return None;
                            }
                            let arr = if planned_dwell.is_none() {
                                times.new_stops.push(k);
                                accel = true;
                                prev_exit + p.stop_loss_ms
                            } else if overtaken {
                                times.refuge.push(k);
                                prev_exit + p.refuge_loss_ms
                            } else {
                                prev_exit
                            };
                            // 減速・待避線への進入で前の駅間を出る（着く）時刻が遅れる
                            x_map.insert((t.id, secs[k - 1]), arr);
                            let d = r.max(arr + planned_dwell.unwrap_or(0));
                            if d - arr - planned_dwell.unwrap_or(0) > p.max_wait_ms {
                                return None;
                            }
                            times.arr[k] = Some(arr);
                            dep = d;
                        }
                        _ => {
                            times.arr[k] = planned_dwell.map(|_| prev_exit);
                            dep = base;
                        }
                    }
                }
                times.dep[k] = Some(dep);
                e_map.insert((t.id, s), dep);
                let mut x = dep + t.run_ms[k] + if accel { p.stop_loss_ms } else { 0 };
                if let Some(r) = req_exit {
                    x = x.max(r);
                }
                x_map.insert((t.id, s), x);
                prev_exit = x;
            }
            if ok {
                times.arr[n - 1] = Some(prev_exit);
            }
            for (kk, v) in e_map {
                if enter.insert(kk, v) != Some(v) {
                    changed = true;
                }
            }
            for (kk, v) in x_map {
                if exit.insert(kk, v) != Some(v) {
                    changed = true;
                }
            }
            if ok && result.get(&t.id) != Some(&times) {
                result.insert(t.id, times);
                changed = true;
            }
        }
        if !changed {
            for t in trains {
                if t.secs().iter().any(|s| !exit.contains_key(&(t.id, *s))) || !result.contains_key(&t.id) {
                    return None;
                }
            }
            return Some(evaluate(trains, result, p));
        }
    }
    None
}

/// 方針に応じた列車の重み。
pub fn weight(t: &RTrain, p: &RepairParams) -> f64 {
    match p.policy {
        Policy::ExpressFirst => {
            if t.weight.is_finite() {
                t.weight.max(0.0)
            } else {
                1.0
            }
        }
        Policy::FirstCome | Policy::MinDelay => 1.0,
    }
}

/// 時刻から評価関数 J と終着の遅れを求める。
pub fn evaluate(trains: &[RTrain], times: BTreeMap<i64, RTimes>, p: &RepairParams) -> Schedule {
    let mut j = 0.0;
    let mut delay_ms = BTreeMap::new();
    for t in trains {
        let Some(tm) = times.get(&t.id) else { continue };
        let (_, exit) = planned(t);
        let plan_end = exit.last().copied().unwrap_or(t.dep_ms);
        let end = tm.arr.last().copied().flatten().unwrap_or(plan_end);
        let d = (end - plan_end).max(0);
        delay_ms.insert(t.id, d);
        j += weight(t, p) * d as f64 / 1000.0;
        // 延長した停車
        for k in 1..t.stations.len().saturating_sub(1) {
            if let (Some(a), Some(dp)) = (tm.arr[k], tm.dep[k]) {
                let ext = dp - a - t.dwell_ms[k].unwrap_or(0);
                j += p.mu * ext.max(0) as f64 / 1000.0;
            }
        }
        j += p.nu * tm.new_stops.len() as f64 + p.pi * tm.refuge.len() as f64;
    }
    Schedule { times, j, delay_ms }
}

/// 競合：同じ駅間を、先後を決めていない2列車が重なって使う。最も早いもの（入る時刻）を返す。
fn earliest_conflict(
    sections: &[RSection],
    trains: &[RTrain],
    s: &Schedule,
    fixed: &[Decision],
    p: &RepairParams,
) -> Option<(usize, i64, i64)> {
    let mut occ: Vec<Vec<(i64, bool, TimeMs, TimeMs)>> = vec![Vec::new(); sections.len()];
    for t in trains {
        let Some(tm) = s.times.get(&t.id) else { continue };
        let n = t.stations.len();
        for (k, sec) in t.secs().into_iter().enumerate() {
            let e = tm.dep[k].unwrap_or(0);
            let x = if k + 2 == n {
                tm.arr[n - 1].unwrap_or(e)
            } else {
                tm.arr[k + 1].or(tm.dep[k + 1]).unwrap_or(e)
            };
            occ[sec].push((t.id, t.down, e, x));
        }
    }
    let mut best: Option<(TimeMs, usize, i64, i64)> = None;
    for (sec, v) in occ.iter().enumerate() {
        for (i, a) in v.iter().enumerate() {
            for b in &v[i + 1..] {
                if fixed.iter().any(|d| {
                    d.section == sec
                        && ((d.first == a.0 && d.second == b.0) || (d.first == b.0 && d.second == a.0))
                }) {
                    continue;
                }
                let hit = if sections[sec].single {
                    a.2 < b.3 + p.h_ms && b.2 < a.3 + p.h_ms
                } else if a.1 == b.1 {
                    // 入る順と出る順が逆、または間隔が足りない
                    let (f, l) = if a.2 <= b.2 { (a, b) } else { (b, a) };
                    l.2 < f.2 + p.follow_ms || l.3 < f.3 + p.follow_ms
                } else {
                    false
                };
                if hit {
                    let t0 = a.2.min(b.2);
                    if best.is_none_or(|x| t0 < x.0) {
                        best = Some((t0, sec, a.0, b.0));
                    }
                }
            }
        }
    }
    best.map(|(_, s, a, b)| (s, a, b))
}

/// 調整の経過（1件の競合で比べた案）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Step {
    pub section: usize,
    pub trains: [i64; 2],
    /// 採った先後
    pub chosen: Decision,
    /// 比べた案（先に通す列車・J）
    pub options: Vec<(i64, f64)>,
}

/// 調整の結果。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Outcome {
    /// 競合がすべて解けた
    Solved { schedule: Schedule, steps: Vec<Step> },
    /// 局所の案では解けない（固定・待機の上限・デッドロック・反復上限）
    Partial { reason: String, steps: Vec<Step> },
}

/// 局所修復の全体ループ（DES-06 §5.5）。
pub fn auto_adjust(
    stations: &[RStation],
    sections: &[RSection],
    trains: &[RTrain],
    p: &RepairParams,
) -> Outcome {
    let mut fixed: Vec<Decision> = Vec::new();
    let mut steps = Vec::new();
    for _ in 0..p.max_iter {
        let Some(cur) = schedule(stations, sections, trains, &fixed, p) else {
            return Outcome::Partial {
                reason: "決めた先後で時刻を作れません".into(),
                steps,
            };
        };
        let Some((sec, a, b)) = earliest_conflict(sections, trains, &cur, &fixed, p) else {
            return Outcome::Solved { schedule: cur, steps };
        };
        let by_id = |id: i64| trains.iter().find(|t| t.id == id);
        let mut opts: Vec<(f64, TimeMs, Decision)> = Vec::new();
        for (first, second) in [(a, b), (b, a)] {
            let (Some(tf), Some(ts)) = (by_id(first), by_id(second)) else {
                continue;
            };
            // 固定の列車は待たせない（後に回さない）
            if ts.pinned {
                continue;
            }
            let (pf, _) = planned(tf);
            let (ps, _) = planned(ts);
            let (Some(kf), Some(ks)) = (
                tf.secs().iter().position(|x| *x == sec),
                ts.secs().iter().position(|x| *x == sec),
            ) else {
                continue;
            };
            // 先着優先では、同じ向きの追越し（計画で後の列車を先に通す）を作らない
            if p.policy == Policy::FirstCome && tf.down == ts.down && pf[kf] > ps[ks] {
                continue;
            }
            let d = Decision {
                section: sec,
                first,
                second,
            };
            let mut trial = fixed.clone();
            trial.push(d);
            if let Some(s2) = schedule(stations, sections, trains, &trial, p) {
                opts.push((s2.j, pf[kf], d));
            }
        }
        if p.policy == Policy::FirstCome {
            // 先着優先：競合駅間に計画上早く到達する列車を先に通す（同着なら J の小さい方）
            opts.sort_by(|x, y| {
                x.1.cmp(&y.1)
                    .then_with(|| x.0.total_cmp(&y.0))
                    .then(x.2.first.cmp(&y.2.first))
            });
        } else {
            opts.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.2.first.cmp(&y.2.first)));
        }
        let Some(&(_, _, chosen)) = opts.first() else {
            return Outcome::Partial {
                reason: format!(
                    "列車 #{a} と #{b} の競合を局所の案で解けません（固定・待機の上限・待てる駅がない）"
                ),
                steps,
            };
        };
        steps.push(Step {
            section: sec,
            trains: [a, b],
            chosen,
            options: opts.iter().map(|(j, _, d)| (d.first, *j)).collect(),
        });
        fixed.push(chosen);
    }
    Outcome::Partial {
        reason: "反復の上限に達しました".into(),
        steps,
    }
}

// ---- 駅構内の進路・番線の競合（例題4） ----

/// 番線の候補。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackChoice {
    pub track: i64,
    /// その番線への進路が使う資源
    pub resources: Vec<Resource>,
    /// 空いていて有効長が足りる
    pub available: bool,
}

/// 駅構内の競合：`mover` の番線を変えるか、`delayer` の発車を繰り下げるか。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StationCase {
    pub resource: Resource,
    pub overlap_ms: TimeMs,
    pub mover: i64,
    pub mover_track: i64,
    pub mover_track_pinned: bool,
    pub alternatives: Vec<TrackChoice>,
    pub delayer: i64,
    pub delayer_weight: f64,
    pub delayer_time_pinned: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StationFix {
    ChangeTrack { train: i64, from: i64, to: i64 },
    Delay { train: i64, by_ms: TimeMs },
}

/// 駅構内の競合の案を J の小さい順に（番線変更は π、繰下げは重み×遅れ＋μ×延長、15 秒単位）。
pub fn station_proposals(c: &StationCase, p: &RepairParams) -> Vec<(f64, StationFix)> {
    let mut out = Vec::new();
    if !c.mover_track_pinned && p.allow_track_change {
        for a in &c.alternatives {
            if a.track != c.mover_track && a.available && !a.resources.contains(&c.resource) {
                out.push((
                    p.pi,
                    StationFix::ChangeTrack {
                        train: c.mover,
                        from: c.mover_track,
                        to: a.track,
                    },
                ));
            }
        }
    }
    if !c.delayer_time_pinned {
        let by = round_up(c.overlap_ms.max(1), 15 * SECOND);
        let s = by as f64 / 1000.0;
        let w = match p.policy {
            Policy::ExpressFirst => {
                if c.delayer_weight.is_finite() {
                    c.delayer_weight.max(0.0)
                } else {
                    1.0
                }
            }
            Policy::FirstCome | Policy::MinDelay => 1.0,
        };
        out.push((
            w * s + p.mu * s,
            StationFix::Delay {
                train: c.delayer,
                by_ms: by,
            },
        ));
    }
    out.sort_by(|x, y| x.0.total_cmp(&y.0));
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::time::parse_hms;

    fn t(s: &str) -> TimeMs {
        parse_hms(s).unwrap()
    }

    fn line(n: usize) -> (Vec<RStation>, Vec<RSection>) {
        (
            (0..n)
                .map(|i| RStation {
                    id: i as i64,
                    tracks: 2,
                })
                .collect(),
            vec![RSection { single: true }; n - 1],
        )
    }

    /// 例題1・2の列車：駅間 270 s、全駅通過
    fn sl_train(id: i64, down: bool, dep: &str, n: usize) -> RTrain {
        let stations: Vec<usize> = if down {
            (0..n).collect()
        } else {
            (0..n).rev().collect()
        };
        RTrain {
            id,
            weight: 1.0,
            down,
            stations,
            dep_ms: t(dep),
            run_ms: vec![270_000; n - 1],
            dwell_ms: vec![None; n],
            pinned: false,
        }
    }

    fn solved(o: Outcome) -> (Schedule, Vec<Step>) {
        match o {
            Outcome::Solved { schedule, steps } => (schedule, steps),
            Outcome::Partial { reason, .. } => panic!("{reason}"),
        }
    }

    #[test]
    fn example1_crossing_at_b() {
        let (st, sec) = line(3);
        let trains = [
            sl_train(101, true, "10:00:00", 3),
            sl_train(102, false, "10:02:00", 3),
        ];
        let (s, steps) = solved(auto_adjust(&st, &sec, &trains, &RepairParams::default()));
        let a = &s.times[&101];
        // 101：B 着 10:04:50 発 10:07:00、C 着 10:11:50
        assert_eq!(
            (a.arr[1], a.dep[1], a.arr[2]),
            (Some(t("10:04:50")), Some(t("10:07:00")), Some(t("10:11:50")))
        );
        assert_eq!(a.new_stops, vec![1]);
        // 102 は B を 10:06:30 に通過、遅れなし
        assert_eq!(s.times[&102].dep[1], Some(t("10:06:30")));
        assert_eq!(s.delay_ms[&101], 170_000);
        assert_eq!(s.delay_ms[&102], 0);
        // J：① 170 + 0.1×130 + 30 = 213、② 102 を C で待たせる 450
        assert!((s.j - 213.0).abs() < 1e-9, "{}", s.j);
        assert_eq!(steps.len(), 1);
        let mut js: Vec<f64> = steps[0].options.iter().map(|o| o.1).collect();
        js.sort_by(f64::total_cmp);
        assert!(
            (js[0] - 213.0).abs() < 1e-9 && (js[1] - 450.0).abs() < 1e-9,
            "{js:?}"
        );
    }

    #[test]
    fn example2_chain_matches_exhaustive_optimum() {
        let (st, sec) = line(4);
        let trains = [
            sl_train(101, true, "10:00:00", 4),
            sl_train(103, true, "10:12:00", 4),
            sl_train(102, false, "10:05:00", 4),
            sl_train(104, false, "10:12:00", 4),
        ];
        let (s, steps) = solved(auto_adjust(&st, &sec, &trains, &RepairParams::default()));
        let d: Vec<TimeMs> = [101, 103, 102, 104]
            .iter()
            .map(|id| s.delay_ms[id] / 1000)
            .collect();
        assert_eq!(d, vec![100, 0, 200, 320], "{steps:?}");
        // 104 は D 発 10:15:40、C で交換（着 10:20:30 発 10:21:30）
        let x = &s.times[&104];
        assert_eq!(x.dep[0], Some(t("10:15:40")));
        assert_eq!((x.arr[1], x.dep[1]), (Some(t("10:20:30")), Some(t("10:21:30"))));
        // 102 は B で交換（着 10:15:00 発 10:17:00）、A 着 10:21:50
        let y = &s.times[&102];
        assert_eq!(
            (y.arr[2], y.dep[2], y.arr[3]),
            (Some(t("10:15:00")), Some(t("10:17:00")), Some(t("10:21:50")))
        );
        // 101 は C で 1 分停車、D 着 10:15:10
        assert_eq!(s.times[&101].arr[3], Some(t("10:15:10")));
        assert!(steps.len() >= 4);
    }

    fn ex3() -> (Vec<RStation>, Vec<RSection>, [RTrain; 2]) {
        let st = vec![
            RStation { id: 0, tracks: 2 },
            RStation { id: 1, tracks: 4 },
            RStation { id: 2, tracks: 2 },
        ];
        let sec = vec![RSection { single: false }; 2];
        let local = RTrain {
            id: 201,
            weight: 1.0,
            down: true,
            stations: vec![0, 1, 2],
            dep_ms: t("10:00:00"),
            run_ms: vec![240_000, 600_000],
            dwell_ms: vec![None, Some(30_000), None],
            pinned: false,
        };
        let express = RTrain {
            id: 1001,
            weight: 3.0,
            down: true,
            stations: vec![0, 1, 2],
            dep_ms: t("10:04:00"),
            run_ms: vec![180_000, 420_000],
            dwell_ms: vec![None, None, None],
            pinned: false,
        };
        (st, sec, [local, express])
    }

    #[test]
    fn example3_overtake_with_express_priority() {
        let (st, sec, trains) = ex3();
        let (s, steps) = solved(auto_adjust(&st, &sec, &trains, &RepairParams::default()));
        let l = &s.times[&201];
        // 201 は Q の待避線へ（着 10:04:10）、1001 の通過 10:07:00 から 90 s 後の 10:08:30 発、R 着 10:18:30
        assert_eq!(
            (l.arr[1], l.dep[1], l.arr[2]),
            (Some(t("10:04:10")), Some(t("10:08:30")), Some(t("10:18:30")))
        );
        assert_eq!(l.refuge, vec![1]);
        assert_eq!(s.delay_ms[&1001], 0);
        assert!((s.j - 273.0).abs() < 1e-9, "{}", s.j);
        // 比べた案：続行（J = 3 × 120 = 360）
        assert!(
            steps[0].options.iter().any(|o| (o.1 - 360.0).abs() < 1e-9),
            "{steps:?}"
        );
    }

    #[test]
    fn example3_first_come_follows() {
        let (st, sec, trains) = ex3();
        let p = RepairParams {
            policy: Policy::FirstCome,
            ..RepairParams::default()
        };
        let (s, steps) = solved(auto_adjust(&st, &sec, &trains, &p));
        // 追越しを作らず、1001 が続行して R 着 10:16:00（+120 s）
        assert_eq!(s.times[&1001].arr[2], Some(t("10:16:00")));
        assert_eq!(s.delay_ms[&201], 0);
        assert!((s.j - 120.0).abs() < 1e-9);
        assert_eq!(steps[0].options.len(), 1);
    }

    #[test]
    fn example4_track_change_or_delay() {
        let x = Resource::RouteElement(1);
        let mut c = StationCase {
            resource: x,
            overlap_ms: 5_000,
            mover: 301,
            mover_track: 2,
            mover_track_pinned: false,
            alternatives: vec![
                TrackChoice {
                    track: 2,
                    resources: vec![x],
                    available: true,
                },
                TrackChoice {
                    track: 3,
                    resources: vec![Resource::RouteElement(2)],
                    available: true,
                },
            ],
            delayer: 302,
            delayer_weight: 1.0,
            delayer_time_pinned: false,
        };
        let p = RepairParams::default();
        let props = station_proposals(&c, &p);
        // ① 301 を 3 番線へ（J = 10）、② 302 を 15 s 繰下げ（J = 16.5）
        assert_eq!(
            props[0].1,
            StationFix::ChangeTrack {
                train: 301,
                from: 2,
                to: 3
            }
        );
        assert!((props[0].0 - 10.0).abs() < 1e-9);
        assert_eq!(
            props[1].1,
            StationFix::Delay {
                train: 302,
                by_ms: 15_000
            }
        );
        assert!((props[1].0 - 16.5).abs() < 1e-9);
        // 3 番線が使用中・番線固定なら ② を採る
        c.alternatives[1].available = false;
        assert_eq!(
            station_proposals(&c, &p)[0].1,
            StationFix::Delay {
                train: 302,
                by_ms: 15_000
            }
        );
        c.alternatives[1].available = true;
        c.mover_track_pinned = true;
        assert_eq!(
            station_proposals(&c, &p)[0].1,
            StationFix::Delay {
                train: 302,
                by_ms: 15_000
            }
        );
        c.delayer_time_pinned = true;
        assert!(station_proposals(&c, &p).is_empty());
    }

    #[test]
    fn limits_and_pins() {
        // 交換できない駅（1線）では待てない → 102 を始発で待たせる案になる
        let (mut st, sec) = line(3);
        st[1].tracks = 1;
        let trains = [
            sl_train(101, true, "10:00:00", 3),
            sl_train(102, false, "10:02:00", 3),
        ];
        let (s, _) = solved(auto_adjust(&st, &sec, &trains, &RepairParams::default()));
        assert_eq!(s.delay_ms[&101], 0);
        assert_eq!(s.times[&102].dep[0], Some(t("10:09:30")));
        // 待機の上限 2 分では始発で 450 s 待てない、B でも 1 線 → 解けない
        let p = RepairParams {
            max_wait_ms: 120_000,
            ..RepairParams::default()
        };
        let trains2 = [
            sl_train(101, true, "10:00:00", 3),
            RTrain {
                pinned: true,
                ..sl_train(102, false, "10:02:00", 3)
            },
        ];
        let (mut st2, _) = line(3);
        st2[1].tracks = 1;
        assert!(matches!(
            auto_adjust(&st2, &sec, &trains2, &p),
            Outcome::Partial { .. }
        ));
        // 固定の列車は待たせない：102 を固定すると 101 が B で待つ（2 線）
        let (st3, _) = line(3);
        let (s, _) = solved(auto_adjust(&st3, &sec, &trains2, &RepairParams::default()));
        assert_eq!(s.delay_ms[&102], 0);
        // 競合がなければそのまま
        let far = [
            sl_train(101, true, "10:00:00", 3),
            sl_train(102, false, "11:00:00", 3),
        ];
        let (s, steps) = solved(auto_adjust(&st3, &sec, &far, &RepairParams::default()));
        assert!(steps.is_empty());
        assert!(s.j.abs() < 1e-9);
        // pinned=false でも始発の待機（450 s）が max_wait_ms（120 s）を超えると解けない
        assert!(matches!(
            auto_adjust(&st2, &sec, &trains, &p),
            Outcome::Partial { .. }
        ));
        // 対向競合での先着優先：先に駅間へ入る遅い列車（10:00、10分）と後の速い列車（10:01、3分）
        let (st1, sec1) = line(2);
        let slow_first = RTrain {
            id: 1,
            weight: 1.0,
            down: true,
            stations: vec![0, 1],
            dep_ms: t("10:00:00"),
            run_ms: vec![600_000],
            dwell_ms: vec![None, None],
            pinned: false,
        };
        let fast_second = RTrain {
            id: 2,
            weight: 1.0,
            down: false,
            stations: vec![1, 0],
            dep_ms: t("10:01:00"),
            run_ms: vec![180_000],
            dwell_ms: vec![None, None],
            pinned: false,
        };
        let p_min = RepairParams {
            policy: Policy::MinDelay,
            ..RepairParams::default()
        };
        let (_, steps_min) = solved(auto_adjust(
            &st1,
            &sec1,
            &[slow_first.clone(), fast_second.clone()],
            &p_min,
        ));
        assert_eq!(steps_min[0].chosen.first, 2);
        let p_fc = RepairParams {
            policy: Policy::FirstCome,
            ..RepairParams::default()
        };
        let (_, steps_fc) = solved(auto_adjust(&st1, &sec1, &[slow_first, fast_second], &p_fc));
        assert_eq!(steps_fc[0].chosen.first, 1);
        // 不正入力（駅数不足・範囲外添字）でもパニックせず None
        let bad = RTrain {
            id: 9,
            weight: 1.0,
            down: true,
            stations: vec![0],
            dep_ms: 0,
            run_ms: vec![],
            dwell_ms: vec![None],
            pinned: false,
        };
        assert!(schedule(&st1, &sec1, &[bad], &[], &RepairParams::default()).is_none());
    }
}
