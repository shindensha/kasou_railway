//! 連動の性質テスト（04章 §13 AC-04-5、T-210）：ランダムな進路の要求・取消・時刻の進行・列車の移動・
//! 分岐器の単独転換・故障と復旧を決定論の乱数で続け、1手ごとに安全不変条件を確かめる。
//!
//! 列車は信号に従う（進行を示す信号だけを越え、進路の軌道回路を順に進む）。列車は軌道回路を高々2つ
//! 占める（前の軌道回路を出てから次へ進む）。1手ごとに次を確かめる：
//! - 連動の不変条件（[`Interlocking::check`]、INV-1〜4・7・8）
//! - INV-6：1つの軌道回路に2つの列車がいない
//! - 列車のいる軌道回路の、その進路の分岐器が所定の向きで止まっている（転換中でない）
//!
//! trace: T-210

use crate::interlock::{Interlocking, RouteState};
use crate::route::{RouteKind, SignalRef, SwitchPos};
use std::collections::BTreeMap;

/// 決定論の乱数（SplitMix64）。
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// 0..n
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next_u64() % n as u64) as usize
        }
    }
}

#[derive(Debug, Clone)]
struct Train {
    /// 占めている軌道回路（後ろから前へ、1つか2つ）
    occ: Vec<usize>,
    /// 進んでいる進路と、先頭の軌道回路の位置
    on: Option<(usize, usize)>,
    /// 止まっている信号
    at_signal: Option<SignalRef>,
}

/// 同時に出す列車の上限
pub const MAX_TRAINS: usize = 6;
/// 同時に故障させる分岐器・軌道回路の上限（それぞれ）
pub const MAX_FAILED: usize = 2;

/// 実行の記録。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FuzzStats {
    pub steps: usize,
    pub requests_ok: usize,
    pub requests_refused: usize,
    pub cancels: usize,
    /// 列車が始端信号を越えた回数
    pub entries: usize,
    /// 列車が進路を最後まで進んだ回数
    pub completions: usize,
    pub shunt_entries: usize,
    pub failures: usize,
    pub max_trains: usize,
}

/// 性質テストを `steps` 手実行する。違反があればその手と説明を返す。
pub fn fuzz(il: &mut Interlocking, seed: u64, steps: usize) -> Result<FuzzStats, String> {
    let mut rng = Rng::new(seed);
    let mut trains: Vec<Train> = Vec::new();
    let mut st = FuzzStats::default();
    let n_routes = il.routes.len();
    if n_routes == 0 {
        return Err("進路がありません".into());
    }
    let switches: Vec<_> = il.switches().collect();
    let mut now: u64 = 0;
    let mut failed_sw: BTreeMap<rail_track::NodeId, bool> = BTreeMap::new();
    let mut failed_tvd: BTreeMap<usize, bool> = BTreeMap::new();
    let by_entry: BTreeMap<SignalRef, Vec<usize>> = {
        let mut m: BTreeMap<SignalRef, Vec<usize>> = BTreeMap::new();
        for (i, r) in il.routes.iter().enumerate() {
            m.entry(r.entry).or_default().push(i);
        }
        m
    };
    for step in 0..steps {
        st.steps = step + 1;
        let roll = rng.below(100);
        match roll {
            // 進路の要求（でたらめ）
            0..=19 => {
                let r = rng.below(n_routes);
                match il.request(r) {
                    Ok(()) => st.requests_ok += 1,
                    Err(_) => st.requests_refused += 1,
                }
            }
            // 止まっている列車の前の進路を要求
            20..=29 => {
                let waiting: Vec<SignalRef> = trains.iter().filter_map(|t| t.at_signal).collect();
                if !waiting.is_empty() {
                    let s = waiting[rng.below(waiting.len())];
                    if let Some(rs) = by_entry.get(&s) {
                        let r = rs[rng.below(rs.len())];
                        match il.request(r) {
                            Ok(()) => st.requests_ok += 1,
                            Err(_) => st.requests_refused += 1,
                        }
                    }
                }
            }
            // 取消
            30..=34 => {
                let r = rng.below(n_routes);
                if il.cancel(r).is_ok() {
                    st.cancels += 1;
                }
            }
            // 時刻を進める
            35..=49 => {
                now += 500 + rng.below(15_000) as u64;
                il.tick(now);
            }
            // 列車を動かす
            50..=84 => {
                if !trains.is_empty() {
                    let k = rng.below(trains.len());
                    if let Some(done) = move_train(il, &mut trains[k], &by_entry, &mut rng, &mut st)? {
                        if done {
                            for t in trains[k].occ.drain(..) {
                                il.vacate(t);
                            }
                            trains.remove(k);
                        }
                    }
                }
            }
            // 列車を出す（どの進路にも使われていない接近区間に）
            85..=90 if trains.len() < MAX_TRAINS => {
                let r = rng.below(n_routes);
                if let Some(a) = il.routes[r].approach_tvd {
                    let moving = switches
                        .iter()
                        .any(|n| il.switch_moving(*n) && switch_tvd(il, *n) == Some(a));
                    if !il.tvd_busy(a) && il.tvd_free(a) && !moving {
                        il.occupy(a);
                        trains.push(Train {
                            occ: vec![a],
                            on: None,
                            at_signal: Some(il.routes[r].entry),
                        });
                        st.max_trains = st.max_trains.max(trains.len());
                    }
                }
            }
            // 止まっている列車を消す（線路網の外へ出た）
            85..=92 => {
                let waiting: Vec<usize> = (0..trains.len())
                    .filter(|k| trains[*k].at_signal.is_some())
                    .collect();
                if !waiting.is_empty() {
                    let k = waiting[rng.below(waiting.len())];
                    for t in trains[k].occ.drain(..) {
                        il.vacate(t);
                    }
                    trains.remove(k);
                }
            }
            // 分岐器の単独転換
            93..=95 => {
                if !switches.is_empty() {
                    let n = switches[rng.below(switches.len())];
                    let p = if rng.below(2) == 0 {
                        SwitchPos::Normal
                    } else {
                        SwitchPos::Reverse
                    };
                    let _ = il.throw_switch(n, p);
                }
            }
            // 分岐器の故障・復旧（故障は同時に MAX_FAILED まで）
            96..=97 => {
                let down: Vec<_> = failed_sw.iter().filter(|x| *x.1).map(|x| *x.0).collect();
                if down.len() >= MAX_FAILED || (!down.is_empty() && rng.below(2) == 0) {
                    let n = down[rng.below(down.len())];
                    failed_sw.insert(n, false);
                    il.set_switch_failed(n, false);
                } else if !switches.is_empty() {
                    let n = switches[rng.below(switches.len())];
                    failed_sw.insert(n, true);
                    il.set_switch_failed(n, true);
                    st.failures += 1;
                }
            }
            // 軌道回路の故障・復旧
            _ => {
                let down: Vec<_> = failed_tvd.iter().filter(|x| *x.1).map(|x| *x.0).collect();
                if down.len() >= MAX_FAILED || (!down.is_empty() && rng.below(2) == 0) {
                    let t = down[rng.below(down.len())];
                    failed_tvd.insert(t, false);
                    il.set_tvd_failed(t, false);
                } else {
                    let t = rng.below(il.tvd_count());
                    failed_tvd.insert(t, true);
                    il.set_tvd_failed(t, true);
                    st.failures += 1;
                }
            }
        }
        // 1手ごとの検査
        il.check().map_err(|e| format!("{}手目：{e}", step + 1))?;
        let mut count: BTreeMap<usize, usize> = BTreeMap::new();
        for tr in &trains {
            for t in &tr.occ {
                *count.entry(*t).or_default() += 1;
            }
            if let Some((r, _)) = tr.on {
                let route = &il.routes[r];
                for (n, p) in &route.points {
                    if switch_tvd(il, *n).is_some_and(|k| tr.occ.contains(&k))
                        && (il.switch_pos(*n) != Some(*p) || il.switch_moving(*n))
                    {
                        return Err(format!(
                            "{}手目：列車の下の分岐器 {} が進路 {r} の向きにない・転換中",
                            step + 1,
                            n.raw()
                        ));
                    }
                }
            }
        }
        if let Some((t, _)) = count.iter().find(|(_, c)| **c > 1) {
            return Err(format!("{}手目：INV-6 軌道回路 {t} に2つの列車", step + 1));
        }
        for (t, c) in &count {
            if *c > 0 && !il.tvd_occupied(*t) {
                return Err(format!(
                    "{}手目：列車のいる軌道回路 {t} が在線になっていない",
                    step + 1
                ));
            }
        }
    }
    Ok(st)
}

fn switch_tvd(il: &Interlocking, n: rail_track::NodeId) -> Option<usize> {
    il.switch_tvd(n)
}

/// 列車を1つ動かす。進路の終わりが車止めで、そこまで進み終えたら Some(true)（消す）。
fn move_train(
    il: &mut Interlocking,
    tr: &mut Train,
    by_entry: &BTreeMap<SignalRef, Vec<usize>>,
    rng: &mut Rng,
    st: &mut FuzzStats,
) -> Result<Option<bool>, String> {
    // 後ろの軌道回路を出る
    if tr.occ.len() > 1 {
        let t = tr.occ.remove(0);
        il.vacate(t);
        return Ok(Some(false));
    }
    match (tr.on, tr.at_signal) {
        (None, Some(sig)) => {
            // 進行を示す信号を越えて進路に入る
            let Some(rs) = by_entry.get(&sig) else {
                return Ok(None);
            };
            let open: Vec<usize> = rs.iter().copied().filter(|r| il.signal_proceed(*r)).collect();
            if open.is_empty() {
                return Ok(None);
            }
            let r = open[rng.below(open.len())];
            let Some(&first) = il.routes[r].tvds.first() else {
                return Ok(None);
            };
            if il.tvd_occupied(first) {
                return Err(format!("進行を示す信号の先の軌道回路 {first} に列車がいる"));
            }
            il.occupy(first);
            tr.occ.push(first);
            tr.on = Some((r, 0));
            tr.at_signal = None;
            st.entries += 1;
            if il.routes[r].kind == RouteKind::Shunt {
                st.shunt_entries += 1;
            }
            if il.state(r) != RouteState::Occupied {
                return Err(format!("列車が入ったのに進路 {r} が進入の状態でない"));
            }
            Ok(Some(false))
        }
        (Some((r, i)), _) => {
            let len = il.routes[r].tvds.len();
            if i + 1 < len {
                let next = il.routes[r].tvds[i + 1];
                if il.tvd_busy(next) {
                    // 故障した軌道回路の手前では止まる。列車がいるのは誤り
                    if il.tvd_occupied(next) {
                        return Err(format!("進路 {r} の先の軌道回路 {next} に別の列車がいる"));
                    }
                    return Ok(None);
                }
                il.occupy(next);
                tr.occ.push(next);
                tr.on = Some((r, i + 1));
                Ok(Some(false))
            } else {
                st.completions += 1;
                match il.routes[r].exit {
                    Some(x) => {
                        tr.on = None;
                        tr.at_signal = Some(x);
                        Ok(Some(false))
                    }
                    None => Ok(Some(true)),
                }
            }
        }
        _ => Ok(None),
    }
}
