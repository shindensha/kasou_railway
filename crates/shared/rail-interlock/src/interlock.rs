//! 連動（04章 §7、SIG-005・NFR-001、T-210）：進路の設定・鎖錠・開通・接近鎖錠・区分解錠・取消、
//! 分岐器の転換と鎖錠、過走余裕、側面防護、故障。
//!
//! 状態：待機 → 設定中（分岐器を転換）→ 鎖錠 → 開通（始端信号が進行を示す）→ 接近（列車が接近区間に入った）
//! → 進入（列車が始端信号を越えた）→ 軌道回路ごとに区分解錠 → 待機。接近の後の取消は、接近鎖錠の時間
//! （[`APPROACH_LOCK_MS`]）が過ぎるまで解錠しない。
//!
//! 時刻はゲーム時間のミリ秒（決定論）。列車の位置は軌道回路の在線（[`Interlocking::occupy`]・
//! [`Interlocking::vacate`]）で受け取る。
//!
//! 安全不変条件（04章 §7.2）は [`Interlocking::check`] で確かめる：
//! - INV-1 進行を示す信号の進路は、通る・過走余裕の軌道回路がすべて空き・故障なしで、この進路に予約され、
//!   分岐器が所定の向きで鎖錠されている
//! - INV-2 1つの軌道回路を通る進路として予約するのは、高々1つの進路
//! - INV-3 鎖錠中の分岐器は、鎖錠した向きと違う向きへ転換しない
//! - INV-4 列車のいる軌道回路の分岐器は転換しない（列車がこれから通る、予約済みの軌道回路の分岐器も
//!   転換し始めない）
//! - INV-7 故障中の軌道回路・分岐器を含む進路の信号は進行を示さない
//! - INV-8 接近鎖錠中（取消待ち）の進路は、予約・鎖錠を保つ
//!
//! - INV-5 単線の駅間区間では、同時に一方向の進路しか開かない（閉塞方式、[`crate::block`]。T-211）
//!
//! INV-6（同じ軌道回路に2列車）は列車の動き（安全カーネル）で確かめる。[`crate::fuzz`] はこれらを列車の動きと合わせて確かめる。
//!
//! trace: T-210, T-211

use crate::block::{BlockMethod, BlockSetup};
use crate::route::{Route, SwitchPos};
use rail_track::NodeId;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// 分岐器の転換時間 [ms]
pub const THROW_MS: u64 = 6_000;
/// 接近鎖錠の解錠待ち [ms]（04章 §6.1 の既定 90 秒）
pub const APPROACH_LOCK_MS: u64 = 90_000;
/// 列車が終端信号の手前の軌道回路に入ってから、過走余裕を解錠するまで [ms]
pub const OVERLAP_RELEASE_MS: u64 = 30_000;

/// 進路の状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteState {
    Idle,
    /// 分岐器を転換中
    Setting,
    /// 分岐器が鎖錠された（軌道回路が空くのを待つ）
    Locked,
    /// 始端信号が進行を示せる
    Cleared,
    /// 列車が接近区間に入った（接近鎖錠）
    Approached,
    /// 列車が始端信号を越えた（区分解錠中）
    Occupied,
    /// 接近鎖錠中の取消（時間が過ぎたら解錠）
    CancelPending,
}

impl RouteState {
    pub fn label_ja(self) -> &'static str {
        match self {
            RouteState::Idle => "待機",
            RouteState::Setting => "設定中",
            RouteState::Locked => "鎖錠",
            RouteState::Cleared => "開通",
            RouteState::Approached => "接近",
            RouteState::Occupied => "進入",
            RouteState::CancelPending => "取消待ち",
        }
    }
}

/// 進路の設定を断る理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Refusal {
    /// その進路はもう設定されている
    AlreadyActive,
    /// その進路は設定されていない（取消）
    NotActive,
    /// 列車が進路に入っている（取消できない）
    TrainInRoute,
    /// 競合する進路が設定されている
    Conflict { route: usize },
    /// 軌道回路が別の進路に予約されている
    Reserved { tvd: usize },
    /// 軌道回路が故障・支障
    TvdFailed { tvd: usize },
    /// 分岐器が故障
    SwitchFailed { node: NodeId },
    /// 分岐器が別の向きで鎖錠・転換中
    SwitchLocked { node: NodeId },
    /// 列車のいる軌道回路の分岐器は転換できない
    SwitchOccupied { node: NodeId },
    /// 駅間区間の向きが違う（単線の方向てこ・複線の決まった向き）
    BlockDirection { section: usize },
    /// 駅間に列車がいる・駅間に入る進路が設定されている（駅間1閉塞・票券）
    BlockOccupied { section: usize },
    /// 通票がこちらの駅にない（票券）
    NoToken { section: usize },
}

impl Refusal {
    pub fn message_ja(&self) -> String {
        match self {
            Refusal::AlreadyActive => "その進路はもう設定されています".into(),
            Refusal::NotActive => "その進路は設定されていません".into(),
            Refusal::TrainInRoute => "列車が進路に入っているので取り消せません".into(),
            Refusal::Conflict { route } => format!("競合する進路（{route}）が設定されています"),
            Refusal::Reserved { tvd } => format!("軌道回路 {} が別の進路に使われています", tvd + 1),
            Refusal::TvdFailed { tvd } => format!("軌道回路 {} が故障・支障です", tvd + 1),
            Refusal::SwitchFailed { node } => format!("分岐器 {} が故障しています", node.raw()),
            Refusal::SwitchLocked { node } => {
                format!("分岐器 {} が別の向きで鎖錠・転換中です", node.raw())
            }
            Refusal::SwitchOccupied { node } => {
                format!(
                    "分岐器 {} のある軌道回路に列車がいるので転換できません",
                    node.raw()
                )
            }
            Refusal::BlockDirection { section } => format!(
                "駅間区間 {} の向きが違います（逆向きの進路か列車があります）",
                section + 1
            ),
            Refusal::BlockOccupied { section } => {
                format!("駅間区間 {} に列車がいます（駅間に1列車）", section + 1)
            }
            Refusal::NoToken { section } => {
                format!("駅間区間 {} の通票がこちらの駅にありません", section + 1)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct SwitchSt {
    pos: SwitchPos,
    /// 転換中（向かう向き、終わる時刻）
    moving: Option<(SwitchPos, u64)>,
    /// 鎖錠（進路 → 向き）
    locks: BTreeMap<usize, SwitchPos>,
    failed: bool,
    tvd: Option<usize>,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct TvdSt {
    /// 在線している列車の数
    occupied: u32,
    /// 通る進路として予約した進路
    reserved_by: Option<usize>,
    /// 過走余裕として押さえている進路
    overlap_by: BTreeSet<usize>,
    /// 故障・支障（在線として扱う）
    failed: bool,
}

impl TvdSt {
    fn busy(&self) -> bool {
        self.occupied > 0 || self.failed
    }
}

/// 票券閉塞の通票の場所。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "at", rename_all = "snake_case")]
pub enum TokenAt {
    /// 駅にある（true：区間の順方向の始まりの側、false：終わりの側）
    End { start: bool },
    /// 列車が持って区間を走っている（順方向なら true）
    InSection { forward: bool },
}

#[derive(Debug, Clone, PartialEq)]
struct BlockRt {
    setup: BlockSetup,
    /// 方向てこ（順方向なら Some(true)）
    lever: Option<bool>,
    token: TokenAt,
}

#[derive(Debug, Clone, PartialEq)]
struct RouteRt {
    state: RouteState,
    /// 取消待ちの終わる時刻
    cancel_until: u64,
    /// 区分解錠：通る軌道回路のうち、解錠したものの数（先頭から）
    released: usize,
    /// 列車が入った軌道回路（区分解錠の条件）
    seen: Vec<bool>,
    /// 過走余裕を解錠したか
    overlap_released: bool,
    /// 列車が終端の手前の軌道回路に入った時刻
    last_entered_at: Option<u64>,
}

/// 連動装置（線路網全体で1つ）。
#[derive(Debug, Clone)]
pub struct Interlocking {
    pub routes: Vec<Route>,
    conflicts: Vec<Vec<usize>>,
    rt: Vec<RouteRt>,
    tvd: Vec<TvdSt>,
    sw: BTreeMap<NodeId, SwitchSt>,
    /// 軌道回路 → その中の分岐器
    tvd_switches: Vec<Vec<NodeId>>,
    /// 駅間区間（閉塞方式）
    blocks: Vec<BlockRt>,
    /// 進路 → （駅間区間、順方向か、駅間に入る進路か）
    route_block: Vec<Option<(usize, bool, bool)>>,
    now_ms: u64,
}

impl Interlocking {
    /// `switches`：分岐器とその軌道回路。分岐器はすべて定位から始める。
    pub fn new(routes: Vec<Route>, tvd_count: usize, switches: &[(NodeId, Option<usize>)]) -> Self {
        let table = crate::route::conflict_table(&routes);
        let conflicts = table
            .into_iter()
            .map(|v| v.into_iter().map(|x| x.0).collect())
            .collect();
        let rt = routes
            .iter()
            .map(|r| RouteRt {
                state: RouteState::Idle,
                cancel_until: 0,
                released: 0,
                seen: vec![false; r.tvds.len()],
                overlap_released: false,
                last_entered_at: None,
            })
            .collect();
        let mut tvd_switches = vec![Vec::new(); tvd_count];
        let mut sw = BTreeMap::new();
        for (n, t) in switches {
            if let Some(k) = t.filter(|k| *k < tvd_count) {
                tvd_switches[k].push(*n);
            }
            sw.insert(
                *n,
                SwitchSt {
                    pos: SwitchPos::Normal,
                    moving: None,
                    locks: BTreeMap::new(),
                    failed: false,
                    tvd: *t,
                },
            );
        }
        Self {
            routes,
            conflicts,
            rt,
            tvd: vec![TvdSt::default(); tvd_count],
            sw,
            tvd_switches,
            blocks: Vec::new(),
            route_block: Vec::new(),
            now_ms: 0,
        }
    }

    /// 駅間区間と閉塞方式を設定する（`route_block` は [`crate::block::route_sections`]）。通票は区間の始まりの側に置く。
    pub fn set_blocks(&mut self, setups: Vec<BlockSetup>, route_block: Vec<Option<(usize, bool, bool)>>) {
        self.blocks = setups
            .into_iter()
            .map(|setup| BlockRt {
                setup,
                lever: None,
                token: TokenAt::End { start: true },
            })
            .collect();
        self.route_block = route_block;
        self.route_block.resize(self.routes.len(), None);
    }

    /// 駅間区間の数
    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }
    /// 方向てこ（順方向なら Some(true)）
    pub fn block_lever(&self, s: usize) -> Option<bool> {
        self.blocks.get(s).and_then(|b| b.lever)
    }
    /// 通票の場所
    pub fn token_at(&self, s: usize) -> Option<TokenAt> {
        self.blocks.get(s).map(|b| b.token)
    }
    /// 進路の駅間区間（区間、順方向か、駅間に入る進路か）
    pub fn route_block(&self, r: usize) -> Option<(usize, bool, bool)> {
        self.route_block.get(r).copied().flatten()
    }

    /// 駅間区間に列車がいる（故障の軌道回路も列車がいるものとして扱う）
    fn block_busy(&self, s: usize) -> bool {
        self.blocks[s].setup.tvds.iter().any(|t| self.tvd[*t].busy())
    }

    /// 駅間区間 `s` の、`except` 以外の設定中の進路（向き、駅間に入る進路か）
    fn block_active(&self, s: usize, except: usize) -> impl Iterator<Item = (bool, bool)> + '_ {
        self.route_block
            .iter()
            .enumerate()
            .filter(move |(q, b)| *q != except && b.is_some_and(|x| x.0 == s))
            .filter(|(q, _)| self.rt[*q].state != RouteState::Idle)
            .filter_map(|(_, b)| b.map(|x| (x.1, x.2)))
    }

    /// 閉塞方式による進路の設定の条件（04章 §8）。
    fn block_check(&self, r: usize) -> Result<(), Refusal> {
        let Some((s, fwd, entry)) = self.route_block(r) else {
            return Ok(());
        };
        let b = &self.blocks[s];
        let m = b.setup.method;
        if !m.directional() {
            // 自動閉塞（複線）：決まった向きだけ
            return match b.setup.fixed_forward {
                Some(f) if f != fwd => Err(Refusal::BlockDirection { section: s }),
                _ => Ok(()),
            };
        }
        // 方向てこ：逆向きの進路が設定されていれば断る。向きを変えるのは駅間が空いているときだけ
        if self.block_active(s, r).any(|(d, _)| d != fwd) {
            return Err(Refusal::BlockDirection { section: s });
        }
        if b.lever == Some(!fwd) && self.block_busy(s) {
            return Err(Refusal::BlockDirection { section: s });
        }
        if m.one_train() && entry {
            if self.block_busy(s) || self.block_active(s, r).next().is_some() {
                return Err(Refusal::BlockOccupied { section: s });
            }
            if m == BlockMethod::Token && b.token != (TokenAt::End { start: fwd }) {
                return Err(Refusal::NoToken { section: s });
            }
        }
        Ok(())
    }

    /// 通票の移動：駅間に入る進路に列車が入ったら通票は区間へ、区間が空いたら着いた側の駅へ。
    fn update_tokens(&mut self) {
        for s in 0..self.blocks.len() {
            if self.blocks[s].setup.method != BlockMethod::Token {
                continue;
            }
            match self.blocks[s].token {
                TokenAt::End { .. } => {
                    let entered = self.route_block.iter().enumerate().find_map(|(q, b)| match b {
                        Some((bs, f, true)) if *bs == s && self.rt[q].state == RouteState::Occupied => {
                            Some(*f)
                        }
                        _ => None,
                    });
                    if let Some(f) = entered {
                        self.blocks[s].token = TokenAt::InSection { forward: f };
                    }
                }
                TokenAt::InSection { forward } => {
                    if !self.block_busy(s) && self.block_active(s, usize::MAX).next().is_none() {
                        self.blocks[s].token = TokenAt::End { start: !forward };
                    }
                }
            }
        }
    }

    pub fn now_ms(&self) -> u64 {
        self.now_ms
    }
    pub fn state(&self, r: usize) -> RouteState {
        self.rt.get(r).map(|x| x.state).unwrap_or(RouteState::Idle)
    }
    pub fn conflicts_of(&self, r: usize) -> &[usize] {
        self.conflicts.get(r).map(Vec::as_slice).unwrap_or(&[])
    }
    pub fn switch_pos(&self, n: NodeId) -> Option<SwitchPos> {
        self.sw.get(&n).map(|s| s.pos)
    }
    /// 分岐器のある軌道回路
    pub fn switch_tvd(&self, n: NodeId) -> Option<usize> {
        self.sw.get(&n).and_then(|s| s.tvd)
    }
    pub fn switch_moving(&self, n: NodeId) -> bool {
        self.sw.get(&n).is_some_and(|s| s.moving.is_some())
    }
    pub fn tvd_occupied(&self, t: usize) -> bool {
        self.tvd.get(t).is_some_and(|x| x.occupied > 0)
    }
    pub fn tvd_busy(&self, t: usize) -> bool {
        self.tvd.get(t).is_some_and(TvdSt::busy)
    }
    /// 通る進路として予約している進路
    pub fn reserved_by(&self, t: usize) -> Option<usize> {
        self.tvd.get(t).and_then(|x| x.reserved_by)
    }
    /// どの進路にも予約・過走余裕として押さえられていない
    pub fn tvd_free(&self, t: usize) -> bool {
        self.tvd
            .get(t)
            .is_some_and(|x| x.reserved_by.is_none() && x.overlap_by.is_empty())
    }
    pub fn tvd_count(&self) -> usize {
        self.tvd.len()
    }
    pub fn switches(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.sw.keys().copied()
    }

    /// 分岐器を転換し始めてよいか（`by` の進路のための転換なら、その進路の予約は除く）。
    /// 分岐器のある軌道回路が在線・故障なら SwitchOccupied、別の進路に予約・過走余裕として押さえられて
    /// いるなら SwitchLocked（列車がこれから通る軌道回路の分岐器を動かさない。INV-4）
    fn may_move(&self, n: NodeId, by: Option<usize>) -> Result<(), Refusal> {
        let Some(t) = self.sw.get(&n).and_then(|s| s.tvd) else {
            return Ok(());
        };
        let s = &self.tvd[t];
        if s.busy() {
            return Err(Refusal::SwitchOccupied { node: n });
        }
        if s.reserved_by.is_some_and(|q| Some(q) != by) || s.overlap_by.iter().any(|q| Some(*q) != by) {
            return Err(Refusal::SwitchLocked { node: n });
        }
        Ok(())
    }

    /// 分岐器が所定の向きにあり、転換中でも故障でもない
    fn in_position(&self, n: NodeId, p: SwitchPos) -> bool {
        self.sw
            .get(&n)
            .is_some_and(|s| s.pos == p && s.moving.is_none() && !s.failed)
    }

    /// 始端信号が進行を示せる条件（状態とは別に、いまの線路の状況から）
    fn proceed_ok(&self, r: usize) -> bool {
        let route = &self.routes[r];
        let rt = &self.rt[r];
        let path_ok = route.tvds.iter().all(|t| {
            let s = &self.tvd[*t];
            !s.busy() && s.reserved_by == Some(r)
        });
        let ov_ok = rt.overlap_released
            || route.overlap_tvds.iter().all(|t| {
                let s = &self.tvd[*t];
                !s.busy() && s.overlap_by.contains(&r)
            });
        let pts_ok = route.all_points().all(|(n, p)| self.in_position(n, p));
        // 進路・過走余裕の軌道回路の中で、転換中の分岐器がない
        let still = route
            .all_tvds()
            .flat_map(|t| self.tvd_switches[t].iter())
            .all(|n| self.sw.get(n).is_some_and(|s| s.moving.is_none()));
        path_ok && ov_ok && pts_ok && still
    }

    /// 始端信号が進行を示しているか
    pub fn signal_proceed(&self, r: usize) -> bool {
        matches!(self.state(r), RouteState::Cleared | RouteState::Approached) && self.proceed_ok(r)
    }

    /// 進路を設定する（04章 §7.3）。
    pub fn request(&mut self, r: usize) -> Result<(), Refusal> {
        let Some(route) = self.routes.get(r) else {
            return Err(Refusal::NotActive);
        };
        if self.rt[r].state != RouteState::Idle {
            return Err(Refusal::AlreadyActive);
        }
        if let Some(c) = self.conflicts[r]
            .iter()
            .find(|c| self.rt[**c].state != RouteState::Idle)
        {
            return Err(Refusal::Conflict { route: *c });
        }
        self.block_check(r)?;
        for t in &route.tvds {
            let s = &self.tvd[*t];
            if s.failed {
                return Err(Refusal::TvdFailed { tvd: *t });
            }
            if s.reserved_by.is_some() {
                return Err(Refusal::Reserved { tvd: *t });
            }
            // 過走余裕として押さえているのが、この進路の始端で終わる進路だけなら通ってよい
            if s.overlap_by
                .iter()
                .any(|q| self.routes[*q].exit != Some(route.entry))
            {
                return Err(Refusal::Reserved { tvd: *t });
            }
        }
        for t in &route.overlap_tvds {
            let s = &self.tvd[*t];
            if s.failed {
                return Err(Refusal::TvdFailed { tvd: *t });
            }
            if let Some(q) = s.reserved_by {
                if Some(self.routes[q].entry) != route.exit {
                    return Err(Refusal::Reserved { tvd: *t });
                }
            }
        }
        for (n, p) in route.all_points() {
            let Some(s) = self.sw.get(&n) else { continue };
            if s.failed {
                return Err(Refusal::SwitchFailed { node: n });
            }
            if s.locks.values().any(|q| *q != p) {
                return Err(Refusal::SwitchLocked { node: n });
            }
            match s.moving {
                Some((to, _)) if to != p => return Err(Refusal::SwitchLocked { node: n }),
                None if s.pos != p => self.may_move(n, Some(r))?,
                _ => {}
            }
        }
        // 予約と鎖錠（ここから先は断らない）
        let route = self.routes[r].clone();
        for t in &route.tvds {
            self.tvd[*t].reserved_by = Some(r);
        }
        for t in &route.overlap_tvds {
            self.tvd[*t].overlap_by.insert(r);
        }
        let now = self.now_ms;
        for (n, p) in route.all_points() {
            if let Some(s) = self.sw.get_mut(&n) {
                s.locks.insert(r, p);
                if s.moving.is_none() && s.pos != p {
                    s.moving = Some((p, now.saturating_add(THROW_MS)));
                }
            }
        }
        if let Some((s, fwd, _)) = self.route_block(r) {
            if self.blocks[s].setup.method.directional() {
                self.blocks[s].lever = Some(fwd);
            }
        }
        let rt = &mut self.rt[r];
        rt.state = RouteState::Setting;
        rt.released = 0;
        rt.seen = vec![false; route.tvds.len()];
        rt.overlap_released = false;
        rt.last_entered_at = None;
        self.update_all();
        Ok(())
    }

    /// 進路を取り消す。接近鎖錠中なら取消待ちにする。
    pub fn cancel(&mut self, r: usize) -> Result<(), Refusal> {
        match self.state(r) {
            RouteState::Idle => Err(Refusal::NotActive),
            RouteState::Occupied => Err(Refusal::TrainInRoute),
            RouteState::CancelPending => Ok(()),
            RouteState::Approached => {
                self.rt[r].state = RouteState::CancelPending;
                self.rt[r].cancel_until = self.now_ms.saturating_add(APPROACH_LOCK_MS);
                Ok(())
            }
            RouteState::Setting | RouteState::Locked | RouteState::Cleared => {
                self.release_all(r);
                self.update_all();
                Ok(())
            }
        }
    }

    /// 分岐器を単独で転換する（鎖錠・在線・故障中は断る）。
    pub fn throw_switch(&mut self, n: NodeId, p: SwitchPos) -> Result<(), Refusal> {
        let now = self.now_ms;
        let movable = self.may_move(n, None);
        let Some(s) = self.sw.get_mut(&n) else {
            return Err(Refusal::SwitchFailed { node: n });
        };
        if s.failed {
            return Err(Refusal::SwitchFailed { node: n });
        }
        if !s.locks.is_empty() || s.moving.is_some() {
            return Err(Refusal::SwitchLocked { node: n });
        }
        if s.pos == p {
            return Ok(());
        }
        movable?;
        s.moving = Some((p, now.saturating_add(THROW_MS)));
        Ok(())
    }

    /// 分岐器の故障・復旧。故障中は転換しない（転換中なら途中で止まり、向きは変わらない）。
    pub fn set_switch_failed(&mut self, n: NodeId, failed: bool) {
        if let Some(s) = self.sw.get_mut(&n) {
            s.failed = failed;
            if failed {
                s.moving = None;
            }
        }
        self.update_all();
    }

    /// 軌道回路の故障・支障（在線として扱う）と復旧。
    pub fn set_tvd_failed(&mut self, t: usize, failed: bool) {
        if let Some(s) = self.tvd.get_mut(t) {
            s.failed = failed;
        }
        self.update_all();
    }

    /// 列車が軌道回路に入った。
    pub fn occupy(&mut self, t: usize) {
        if let Some(s) = self.tvd.get_mut(t) {
            s.occupied += 1;
        }
        self.update_all();
    }

    /// 列車が軌道回路から出た。
    pub fn vacate(&mut self, t: usize) {
        if let Some(s) = self.tvd.get_mut(t) {
            s.occupied = s.occupied.saturating_sub(1);
        }
        self.update_all();
    }

    /// 時刻を進める（転換の完了、取消待ち・過走余裕の解錠）。
    pub fn tick(&mut self, now_ms: u64) {
        self.now_ms = self.now_ms.max(now_ms);
        let now = self.now_ms;
        for s in self.sw.values_mut() {
            if let Some((to, at)) = s.moving {
                if at <= now && !s.failed {
                    s.pos = to;
                    s.moving = None;
                }
            }
        }
        self.update_all();
    }

    fn release_overlap(&mut self, r: usize) {
        let route = &self.routes[r];
        for t in &route.overlap_tvds {
            self.tvd[*t].overlap_by.remove(&r);
        }
        for (n, _) in &route.overlap_points {
            if let Some(s) = self.sw.get_mut(n) {
                // 同じ分岐器を通る・側面防護でも鎖錠していれば残す
                let keep = route.points.iter().chain(&route.flank).any(|(m, _)| m == n);
                if !keep {
                    s.locks.remove(&r);
                }
            }
        }
        self.rt[r].overlap_released = true;
    }

    fn release_all(&mut self, r: usize) {
        let route = &self.routes[r];
        for t in &route.tvds {
            if self.tvd[*t].reserved_by == Some(r) {
                self.tvd[*t].reserved_by = None;
            }
        }
        for t in &route.overlap_tvds {
            self.tvd[*t].overlap_by.remove(&r);
        }
        for s in self.sw.values_mut() {
            s.locks.remove(&r);
        }
        let rt = &mut self.rt[r];
        rt.state = RouteState::Idle;
        rt.released = 0;
        rt.overlap_released = false;
        rt.last_entered_at = None;
    }

    fn update_all(&mut self) {
        // 状態の変化が次の変化を生むことがある（解錠 → 別の進路の開通など）。少ない回数で落ち着く
        for _ in 0..4 {
            let mut changed = false;
            for r in 0..self.routes.len() {
                changed |= self.update(r);
            }
            if !changed {
                break;
            }
        }
        self.update_tokens();
    }

    /// 1つの進路の状態を進める。変わったら true。
    fn update(&mut self, r: usize) -> bool {
        let before = self.rt[r].clone();
        let route_len = self.routes[r].tvds.len();
        let now = self.now_ms;
        match self.rt[r].state {
            RouteState::Idle => {}
            RouteState::Setting => {
                let pts: Vec<_> = self.routes[r].all_points().collect();
                // 故障した分岐器が所定の向きにないなら転換失敗
                let stuck = pts
                    .iter()
                    .any(|(n, p)| self.sw.get(n).is_some_and(|s| s.failed && s.pos != *p));
                if stuck {
                    self.release_all(r);
                } else if pts.iter().all(|(n, p)| self.in_position(*n, *p)) {
                    self.rt[r].state = RouteState::Locked;
                }
            }
            RouteState::Locked => {
                if self.proceed_ok(r) {
                    self.rt[r].state = RouteState::Cleared;
                }
            }
            RouteState::Cleared | RouteState::Approached | RouteState::CancelPending => {
                let route = &self.routes[r];
                let entered = route.tvds.first().is_some_and(|t| self.tvd[*t].occupied > 0);
                let approached = route.approach_tvd.is_some_and(|t| self.tvd[t].occupied > 0);
                let st = self.rt[r].state;
                if entered {
                    self.rt[r].state = RouteState::Occupied;
                } else if st == RouteState::CancelPending {
                    if now >= self.rt[r].cancel_until {
                        self.release_all(r);
                    }
                } else if st == RouteState::Cleared && !self.proceed_ok(r) {
                    // 開通した後に線路の状況が変わった（故障など）：信号を停止に戻す
                    self.rt[r].state = RouteState::Locked;
                } else if st == RouteState::Cleared && approached {
                    self.rt[r].state = RouteState::Approached;
                }
            }
            RouteState::Occupied => {}
        }
        if self.rt[r].state == RouteState::Occupied {
            // 区分解錠：列車が入って出た軌道回路を先頭から順に解錠
            for i in 0..route_len {
                let t = self.routes[r].tvds[i];
                if self.tvd[t].occupied > 0 {
                    self.rt[r].seen[i] = true;
                    if i + 1 == route_len && self.rt[r].last_entered_at.is_none() {
                        self.rt[r].last_entered_at = Some(now);
                    }
                }
            }
            while self.rt[r].released < route_len {
                let i = self.rt[r].released;
                let t = self.routes[r].tvds[i];
                if !(self.rt[r].seen[i] && !self.tvd[t].busy()) {
                    break;
                }
                if self.tvd[t].reserved_by == Some(r) {
                    self.tvd[t].reserved_by = None;
                }
                // この軌道回路の中の分岐器の鎖錠を解く（過走余裕の分は過走余裕と一緒に）
                let ov: BTreeSet<NodeId> = if self.rt[r].overlap_released {
                    BTreeSet::new()
                } else {
                    self.routes[r].overlap_points.iter().map(|x| x.0).collect()
                };
                for n in self.tvd_switches[t].clone() {
                    if !ov.contains(&n) {
                        if let Some(s) = self.sw.get_mut(&n) {
                            s.locks.remove(&r);
                        }
                    }
                }
                self.rt[r].released += 1;
            }
            if let Some(at) = self.rt[r].last_entered_at {
                if !self.rt[r].overlap_released && now >= at.saturating_add(OVERLAP_RELEASE_MS) {
                    self.release_overlap(r);
                }
            }
            if self.rt[r].released >= route_len {
                self.release_all(r);
            }
        }
        self.rt[r] != before
    }

    /// 安全不変条件を確かめる（違反があればその説明）。
    pub fn check(&self) -> Result<(), String> {
        for (r, route) in self.routes.iter().enumerate() {
            let rt = &self.rt[r];
            // INV-1・INV-7
            if self.signal_proceed(r) {
                for t in &route.tvds {
                    let s = &self.tvd[*t];
                    if s.busy() || s.reserved_by != Some(r) {
                        return Err(format!(
                            "INV-1：進路 {r} の信号が進行なのに軌道回路 {t} が空いていない・予約されていない"
                        ));
                    }
                }
                if !rt.overlap_released {
                    for t in &route.overlap_tvds {
                        if self.tvd[*t].busy() {
                            return Err(format!("INV-1：進路 {r} の過走余裕 {t} が空いていない"));
                        }
                    }
                }
                for (n, p) in route.all_points() {
                    let locked = self.sw.get(&n).and_then(|s| s.locks.get(&r)) == Some(&p);
                    if !self.in_position(n, p) || !locked {
                        return Err(format!(
                            "INV-1/7：進路 {r} の分岐器 {} が所定の向きで鎖錠されていない",
                            n.raw()
                        ));
                    }
                }
            }
            // INV-2：予約の整合
            if rt.state != RouteState::Idle {
                for (i, t) in route.tvds.iter().enumerate() {
                    if i >= rt.released && self.tvd[*t].reserved_by != Some(r) {
                        return Err(format!(
                            "INV-2：進路 {r} の軌道回路 {t} の予約が他の進路に移っている"
                        ));
                    }
                }
            }
            // INV-8：取消待ちは予約・鎖錠を保つ
            if rt.state == RouteState::CancelPending {
                if route.tvds.iter().any(|t| self.tvd[*t].reserved_by != Some(r)) {
                    return Err(format!("INV-8：取消待ちの進路 {r} の予約が解けている"));
                }
                if route
                    .points
                    .iter()
                    .any(|(n, p)| self.sw.get(n).and_then(|s| s.locks.get(&r)) != Some(p))
                {
                    return Err(format!("INV-8：取消待ちの進路 {r} の鎖錠が解けている"));
                }
            }
        }
        // INV-5：駅間区間の進路の向き
        for (s, b) in self.blocks.iter().enumerate() {
            let dirs: BTreeSet<bool> = self.block_active(s, usize::MAX).map(|x| x.0).collect();
            if b.setup.method.directional() {
                if dirs.len() > 1 {
                    return Err(format!("INV-5：駅間区間 {s} に両方向の進路が設定されている"));
                }
                if let (Some(l), Some(d)) = (b.lever, dirs.first()) {
                    if l != *d {
                        return Err(format!("INV-5：駅間区間 {s} の方向てこと進路の向きが違う"));
                    }
                }
                if b.setup.method.one_train() && self.block_active(s, usize::MAX).filter(|x| x.1).count() > 1
                {
                    return Err(format!(
                        "INV-5：駅間1閉塞の区間 {s} に入る進路が2つ設定されている"
                    ));
                }
            } else if let Some(f) = b.setup.fixed_forward {
                if dirs.iter().any(|d| *d != f) {
                    return Err(format!(
                        "INV-5：複線の区間 {s} に決まった向きと逆の進路が設定されている"
                    ));
                }
            }
        }
        for (t, s) in self.tvd.iter().enumerate() {
            if let Some(r) = s.reserved_by {
                if self.rt[r].state == RouteState::Idle || !self.routes[r].tvds.contains(&t) {
                    return Err(format!(
                        "INV-2：軌道回路 {t} の予約が使われていない進路 {r} に残っている"
                    ));
                }
            }
            for r in &s.overlap_by {
                if self.rt[*r].state == RouteState::Idle {
                    return Err(format!(
                        "INV-2：軌道回路 {t} の過走余裕が使われていない進路 {r} に残っている"
                    ));
                }
            }
        }
        for (n, s) in &self.sw {
            // INV-3：鎖錠の向きはどれも同じで、転換するならその向きへ
            let wants: BTreeSet<SwitchPos> = s.locks.values().copied().collect();
            if wants.len() > 1 {
                return Err(format!("INV-3：分岐器 {} が2つの向きで鎖錠されている", n.raw()));
            }
            if let Some(w) = wants.first() {
                match s.moving {
                    Some((to, _)) if to != *w => {
                        return Err(format!(
                            "INV-3：鎖錠中の分岐器 {} が別の向きへ転換している",
                            n.raw()
                        ))
                    }
                    None if s.pos != *w
                        && s.locks.keys().any(|r| self.rt[*r].state != RouteState::Setting) =>
                    {
                        return Err(format!("INV-3：鎖錠中の分岐器 {} が鎖錠の向きにない", n.raw()))
                    }
                    _ => {}
                }
            }
            for r in s.locks.keys() {
                if self.rt[*r].state == RouteState::Idle {
                    return Err(format!(
                        "INV-3：分岐器 {} の鎖錠が使われていない進路 {r} に残っている",
                        n.raw()
                    ));
                }
            }
            // INV-4
            if s.moving.is_some() && s.tvd.is_some_and(|t| self.tvd[t].occupied > 0) {
                return Err(format!(
                    "INV-4：列車のいる軌道回路の分岐器 {} が転換している",
                    n.raw()
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::route::tests::find;
    use crate::testutil::{interlocking, interlocking_with, layout, two_stations, Layout};

    fn setup() -> (Layout, Interlocking) {
        let (g, st) = two_stations();
        let l = layout(g, &st);
        let il = interlocking(&l);
        (l, il)
    }

    #[test]
    fn set_clear_and_throw() {
        let (l, mut il) = setup();
        let main = find(&l, "場内9", |r| !r.diverging());
        let side = find(&l, "場内9", Route::diverging);
        // 本線へ：分岐器はもう定位なので、すぐ開通
        il.request(main).unwrap();
        assert_eq!(il.state(main), RouteState::Cleared);
        assert!(il.signal_proceed(main));
        assert_eq!(il.request(main), Err(Refusal::AlreadyActive));
        // 競合する進路は断る
        assert_eq!(il.request(side), Err(Refusal::Conflict { route: main }));
        il.cancel(main).unwrap();
        assert_eq!(il.state(main), RouteState::Idle);
        assert!((0..il.tvd_count()).all(|t| il.tvd_free(t)));
        // 副本線へ：分岐器を反位へ転換（6 秒）してから開通
        il.request(side).unwrap();
        assert_eq!(il.state(side), RouteState::Setting);
        assert!(!il.signal_proceed(side));
        let a1 = l.routes[side].points[0].0;
        assert!(il.switch_moving(a1));
        // 鎖錠中の分岐器は単独で転換できない
        assert_eq!(
            il.throw_switch(a1, SwitchPos::Normal),
            Err(Refusal::SwitchLocked { node: a1 })
        );
        il.tick(THROW_MS - 1);
        assert_eq!(il.state(side), RouteState::Setting);
        il.tick(THROW_MS);
        assert_eq!(il.state(side), RouteState::Cleared);
        assert_eq!(il.switch_pos(a1), Some(SwitchPos::Reverse));
        il.check().unwrap();
    }

    #[test]
    fn approach_lock_and_sectional_release() {
        let (l, mut il) = setup();
        let r = find(&l, "場内9", |r| !r.diverging());
        let route = l.routes[r].clone();
        let ap = route.approach_tvd.unwrap();
        il.request(r).unwrap();
        // 接近区間に列車 → 接近。取り消すと取消待ち（信号は停止、予約は保つ）
        il.occupy(ap);
        assert_eq!(il.state(r), RouteState::Approached);
        il.cancel(r).unwrap();
        assert_eq!(il.state(r), RouteState::CancelPending);
        assert!(!il.signal_proceed(r));
        il.tick(APPROACH_LOCK_MS - 1);
        assert_eq!(il.state(r), RouteState::CancelPending);
        assert_eq!(il.reserved_by(route.tvds[0]), Some(r));
        il.check().unwrap();
        il.tick(APPROACH_LOCK_MS);
        assert_eq!(il.state(r), RouteState::Idle);
        // もう一度設定して、列車が進む：軌道回路ごとに解錠（区分解錠）
        il.request(r).unwrap();
        assert_eq!(il.state(r), RouteState::Approached);
        il.occupy(route.tvds[0]);
        assert_eq!(il.state(r), RouteState::Occupied);
        assert!(!il.signal_proceed(r));
        assert_eq!(il.cancel(r), Err(Refusal::TrainInRoute));
        il.vacate(ap);
        let mut prev = route.tvds[0];
        for t in route.tvds.iter().skip(1) {
            il.occupy(*t);
            il.vacate(prev);
            // 通り過ぎた軌道回路は解錠、まだ先は予約のまま
            assert_eq!(il.reserved_by(prev), None);
            assert_eq!(il.reserved_by(*t), Some(r));
            il.check().unwrap();
            prev = *t;
        }
        // 終端の手前に止まって 30 秒で過走余裕を解錠（過走余裕の分岐器を単独で転換できる）
        let (ov_sw, _) = route.overlap_points[0];
        assert_eq!(
            il.throw_switch(ov_sw, SwitchPos::Reverse),
            Err(Refusal::SwitchLocked { node: ov_sw })
        );
        let t0 = il.now_ms();
        il.tick(t0 + OVERLAP_RELEASE_MS);
        assert!(route.overlap_tvds.iter().all(|t| il.tvd_free(*t)));
        il.throw_switch(ov_sw, SwitchPos::Reverse).unwrap();
        il.check().unwrap();
        // 最後の軌道回路を出ると進路は待機に戻る
        il.vacate(prev);
        assert_eq!(il.state(r), RouteState::Idle);
        il.check().unwrap();
    }

    #[test]
    fn failures_and_occupied_switches() {
        let (l, mut il) = setup();
        let r = find(&l, "場内9", |r| !r.diverging());
        let side = find(&l, "場内9", Route::diverging);
        let route = l.routes[r].clone();
        il.request(r).unwrap();
        // 進路の軌道回路の故障：信号は停止に戻り、復旧すると開通に戻る
        il.set_tvd_failed(route.tvds[1], true);
        assert!(!il.signal_proceed(r));
        assert_eq!(il.state(r), RouteState::Locked);
        il.check().unwrap();
        il.set_tvd_failed(route.tvds[1], false);
        assert!(il.signal_proceed(r));
        il.cancel(r).unwrap();
        // 故障した軌道回路・分岐器を含む進路は設定できない
        il.set_tvd_failed(route.tvds[1], true);
        assert_eq!(il.request(r), Err(Refusal::TvdFailed { tvd: route.tvds[1] }));
        il.set_tvd_failed(route.tvds[1], false);
        let a1 = l.routes[side].points[0].0;
        il.set_switch_failed(a1, true);
        assert_eq!(il.request(side), Err(Refusal::SwitchFailed { node: a1 }));
        il.set_switch_failed(a1, false);
        // 転換中に故障 → 転換失敗で進路は解ける
        il.request(side).unwrap();
        il.set_switch_failed(a1, true);
        assert_eq!(il.state(side), RouteState::Idle);
        il.set_switch_failed(a1, false);
        // 列車のいる軌道回路の分岐器は転換できない
        let t = il.switch_tvd(a1).unwrap();
        il.occupy(t);
        assert_eq!(il.request(side), Err(Refusal::SwitchOccupied { node: a1 }));
        assert_eq!(
            il.throw_switch(a1, SwitchPos::Reverse),
            Err(Refusal::SwitchOccupied { node: a1 })
        );
        il.vacate(t);
        il.check().unwrap();
    }

    #[test]
    fn check_detects_broken_state() {
        let (l, mut il) = setup();
        let r = find(&l, "場内9", |r| !r.diverging());
        il.request(r).unwrap();
        assert!(il.check().is_ok());
        // 開通中の進路の分岐器を、わざと（連動を通さず）動かす → INV-1 の違反
        let (n, _) = l.routes[r].points[0];
        il.sw.get_mut(&n).unwrap().pos = SwitchPos::Reverse;
        il.rt[r].state = RouteState::Cleared;
        // signal_proceed は条件を見るので停止に戻る。鎖錠の向きにないのは INV-3
        assert!(il.check().unwrap_err().contains("INV-3"));
        let (_, mut il) = setup();
        il.request(r).unwrap();
        // 予約を消す → INV-2
        il.tvd[l.routes[r].tvds[0]].reserved_by = None;
        assert!(il.check().is_err());
    }

    /// AC-04-5：ランダムな進路の要求・取消・列車の移動など 10 万手で、安全不変条件の違反 0
    #[test]
    fn property_100k_steps_no_violation() {
        // 閉塞方式も入れる（単線自動閉塞）：INV-5 も毎手確かめる
        let (l, _) = setup();
        let mut il = interlocking_with(&l, None);
        assert_eq!(il.block_count(), 3);
        let st = crate::fuzz::fuzz(&mut il, 20_261_215, 100_000).unwrap();
        assert_eq!(st.steps, 100_000);
        // 中身のある試験になっている（列車が進路を何度も通り、取消・故障も起きている）
        assert!(st.entries > 1_000, "{st:?}");
        assert!(st.completions > 1_000, "{st:?}");
        assert!(st.requests_ok > 1_000 && st.requests_refused > 1_000, "{st:?}");
        assert!(st.cancels > 100 && st.failures > 100, "{st:?}");
        assert!(st.max_trains >= 5, "{st:?}");
        // 決定論：同じ種なら同じ記録
        let mut il2 = interlocking_with(&l, None);
        assert_eq!(crate::fuzz::fuzz(&mut il2, 20_261_215, 100_000).unwrap(), st);
    }

    #[test]
    fn property_other_seeds() {
        for seed in 1..=4 {
            let (_, mut il) = setup();
            crate::fuzz::fuzz(&mut il, seed, 20_000).unwrap();
        }
        // 閉塞方式ごと（駅間1閉塞・票券・移動閉塞）
        let (l, _) = setup();
        for m in [
            crate::BlockMethod::SingleOne,
            crate::BlockMethod::Token,
            crate::BlockMethod::Moving,
        ] {
            let mut il = interlocking_with(&l, Some(m));
            let st = crate::fuzz::fuzz(&mut il, 99, 30_000).unwrap_or_else(|e| panic!("{m:?}: {e}"));
            assert!(st.entries > 100, "{m:?}: {st:?}");
        }
    }
}
