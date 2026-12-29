//! 変更案の比較・承認・却下（T-508、OPT-012・OPT-013、DES-06 §11）。
//!
//! - 自動調整は計算の結果を書き込まず、変更案としてここに置く（最大 [`MAX`] 件。ファイルには書かない）
//! - 採用（全部か、選んだ列車だけ）したときにはじめて、元に戻せる1つの操作で書き込む。案を作ったときから
//!   ダイヤ・線路・編成が変わっていたら書き込まずに E-TT-508
//! - 却下は案を捨てるだけで、プロジェクトには触らない
//! - 解けない競合の対策（[`crate::diagnosis`]）のうち、工事の要らないもの（[`Relax`]）は、それを当てた
//!   うえでの変更案を作れる
//!
//! trace: T-508

use crate::adjust::{AdjustControl, AdjustReport, AdjustSettings};
use crate::api::ApiResult;
use crate::network::Network;
use crate::stock::StockData;
use crate::timetable::{
    changes, diagram, err, load, ConflictView, DiagramView, Mark, TimetableData, TrainView,
};
use crate::writer::{no_project, WriterState};
use rail_timetable::repair::{evaluate, RTimes, RTrain, RepairParams, Schedule};
use rail_timetable::StopKind;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

/// 並べて比べる案の数の上限
pub const MAX: usize = 5;

const CHANGED: &str =
    "変更案を作ったときからダイヤ・線路・編成が変わったので、使いませんでした。もう一度「自動調整」をしてください";

// ---- 対策 ----

/// 工事の要らない対策：固定を外す、設定をゆるめる。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Relax {
    /// 列車の「自動調整で変えない」と時刻の固定を外す
    Unpin {
        train: i64,
    },
    /// 駅の番線の固定を外す
    UnpinTrack {
        train: i64,
        station: i64,
    },
    /// 待機の上限 [s]
    MaxWait {
        s: i64,
    },
    AllowNewStops,
    AllowOriginDelay,
    AllowTrackChange,
}

/// 対策をダイヤと設定に当てる。
pub(crate) fn relax(d: &mut TimetableData, set: &mut AdjustSettings, list: &[Relax]) -> ApiResult<()> {
    let gone = || {
        err(
            508,
            "対策の対象の列車が変わっています。もう一度「自動調整」をしてください",
        )
    };
    for r in list {
        match *r {
            Relax::Unpin { train } => {
                let t = d.trains.get_mut(&train).ok_or_else(gone)?;
                if !t.no_auto && !t.stops.iter().any(|s| s.time_pinned) {
                    return Err(gone());
                }
                t.no_auto = false;
                for s in &mut t.stops {
                    s.time_pinned = false;
                }
            }
            Relax::UnpinTrack { train, station } => {
                let t = d.trains.get_mut(&train).ok_or_else(gone)?;
                let s = t
                    .stops
                    .iter_mut()
                    .find(|s| s.station == station && s.track_pinned)
                    .ok_or_else(gone)?;
                s.track_pinned = false;
            }
            Relax::MaxWait { s } => set.max_wait_s = set.max_wait_s.max(s),
            Relax::AllowNewStops => set.allow_new_stops = true,
            Relax::AllowOriginDelay => set.allow_origin_delay = true,
            Relax::AllowTrackChange => set.allow_track_change = true,
        }
    }
    Ok(())
}

// ---- 案 ----

/// 案を作ったときのデータ。採用のときに、変わっていないことを確かめる。
pub(crate) struct Base {
    pub(crate) net: Network,
    pub(crate) stock: StockData,
    pub(crate) old: TimetableData,
}

impl Base {
    pub(crate) fn load(st: &WriterState) -> ApiResult<Self> {
        let s = st.store.as_ref().ok_or_else(no_project)?;
        Ok(Self {
            net: crate::network::load(s.conn())?,
            stock: crate::stock::load(s.conn())?,
            old: load(s.conn())?,
        })
    }
    pub(crate) fn same(&self, o: &Self) -> bool {
        self.old == o.old
            && self.stock == o.stock
            && crate::netmodel::to_rows(&self.net) == crate::netmodel::to_rows(&o.net)
    }
}

/// 案の比較に使う数。
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Metrics {
    /// 評価関数 J。並べた案どうしを比べられるよう、最後に実行した方針の重みで計算し直す
    pub j: f64,
    /// 終着の遅れの合計・最大 [s]
    pub delay_s: f64,
    pub max_delay_s: f64,
    /// 計画より延びた停車の合計 [s]
    pub extra_dwell_s: f64,
    /// 足した運転停車・変えた番線の数
    pub new_stops: usize,
    pub track_changes: usize,
    /// 変わる列車の数
    pub changed: usize,
}

/// 画面に出す変更案。
#[derive(Debug, Clone, Serialize)]
pub struct ProposalView {
    pub id: u64,
    pub line_id: i64,
    /// 方針と方法（「急行列車優先・局所修復」など）
    pub title: String,
    /// いま並べた中で最も良い（残る競合が少なく、J が小さい）
    pub recommended: bool,
    /// この案の前提にした対策
    pub relaxed: Vec<String>,
    pub metrics: Metrics,
    /// 列車ごとの終着の遅れ [ms]（遅れる列車だけ）
    pub late: BTreeMap<i64, i64>,
    pub report: AdjustReport,
    /// 採用した後の姿：変わる列車と、交換・追越しの印、残る競合
    pub trains: Vec<TrainView>,
    pub marks: Vec<Mark>,
    pub conflicts: Vec<ConflictView>,
}

struct Stored {
    base: Arc<Base>,
    new: TimetableData,
    /// J の計算し直しに使う、計画と案の時刻
    plan: Vec<RTrain>,
    times: BTreeMap<i64, RTimes>,
    view: ProposalView,
}

/// 作った案。画面から選ばれるまでメモリに置く。
#[derive(Default)]
pub(crate) struct Proposals {
    last: u64,
    list: Vec<Stored>,
}

/// 案の材料。
pub(crate) struct Draft {
    pub(crate) title: String,
    pub(crate) relaxed: Vec<String>,
    pub(crate) new: TimetableData,
    pub(crate) plan: Vec<RTrain>,
    pub(crate) schedule: Schedule,
    pub(crate) report: AdjustReport,
}

fn metrics(old: &TimetableData, x: &Draft) -> Metrics {
    let mut m = Metrics {
        j: x.schedule.j,
        delay_s: x.report.delay_s,
        max_delay_s: x.report.max_delay_s,
        ..Metrics::default()
    };
    for t in &x.plan {
        let Some(tm) = x.schedule.times.get(&t.id) else {
            continue;
        };
        for k in 1..t.stations.len().saturating_sub(1) {
            if let (Some(a), Some(d)) = (tm.arr[k], tm.dep[k]) {
                m.extra_dwell_s += (d - a - t.dwell_ms[k].unwrap_or(0)).max(0) as f64 / 1000.0;
            }
        }
    }
    for (id, n) in &x.new.trains {
        let Some(o) = old.trains.get(id) else { continue };
        if o == n {
            continue;
        }
        m.changed += 1;
        for (a, b) in o.stops.iter().zip(&n.stops) {
            m.new_stops += usize::from(a.kind == StopKind::Pass && b.kind == StopKind::OperationalStop);
            m.track_changes += usize::from(a.track != b.track);
        }
    }
    m
}

impl Proposals {
    /// `base` と違うダイヤ・ほかの路線の案を捨てる。
    pub(crate) fn keep_only(&mut self, base: &Base, line_id: i64) {
        self.list
            .retain(|p| p.view.line_id == line_id && (std::ptr::eq(&*p.base, base) || p.base.same(base)));
    }

    /// 案を足して番号を返す。同じ中身の案があればその番号を返し、変わる列車がなければ None。
    pub(crate) fn add(&mut self, base: &Arc<Base>, line_id: i64, x: Draft) -> Option<u64> {
        if x.new == base.old {
            return None;
        }
        if let Some(p) = self.list.iter().find(|p| p.new == x.new) {
            return Some(p.view.id);
        }
        let v: DiagramView = diagram(&base.net, &base.stock, &x.new, Some(line_id));
        self.last += 1;
        let id = self.last;
        let view = ProposalView {
            id,
            line_id,
            metrics: metrics(&base.old, &x),
            title: x.title,
            recommended: false,
            relaxed: x.relaxed,
            late: x
                .schedule
                .delay_ms
                .iter()
                .filter(|(_, d)| **d > 0)
                .map(|(i, d)| (*i, *d))
                .collect(),
            report: x.report,
            trains: v
                .trains
                .into_iter()
                .filter(|t| base.old.trains.get(&t.id) != x.new.trains.get(&t.id))
                .collect(),
            marks: v.marks,
            conflicts: v.conflicts,
        };
        self.list.push(Stored {
            base: base.clone(),
            new: x.new,
            plan: x.plan,
            times: x.schedule.times,
            view,
        });
        Some(id)
    }

    /// 同じ重みで J を計算し直し、良い順に並べる。多すぎれば、`keep` を残して悪いものから捨てる。
    pub(crate) fn rank(&mut self, p: &RepairParams, keep: Option<u64>) {
        for x in &mut self.list {
            x.view.metrics.j = evaluate(&x.plan, x.times.clone(), p).j;
        }
        self.list.sort_by(|a, b| {
            (a.view.conflicts.len().cmp(&b.view.conflicts.len()))
                .then(a.view.metrics.j.total_cmp(&b.view.metrics.j))
                .then(a.view.id.cmp(&b.view.id))
        });
        while self.list.len() > MAX {
            let Some(at) = self.list.iter().rposition(|x| Some(x.view.id) != keep) else {
                break;
            };
            self.list.remove(at);
        }
        self.mark();
    }

    fn mark(&mut self) {
        for (i, x) in self.list.iter_mut().enumerate() {
            x.view.recommended = i == 0;
        }
    }

    pub(crate) fn views(&self) -> Vec<ProposalView> {
        self.list.iter().map(|p| p.view.clone()).collect()
    }
}

// ---- 採用と却下 ----

#[derive(Debug, Clone, Deserialize)]
pub struct AcceptInput {
    pub id: u64,
    /// 採用する列車。None なら案の全部
    #[serde(default)]
    pub trains: Option<Vec<i64>>,
}

/// 案を採用する：元に戻せる1つの操作で書き込み、競合を検出し直した図表を返す。
pub fn run_accept(w: &crate::Writer, ctl: &AdjustControl, i: AcceptInput) -> ApiResult<DiagramView> {
    let (base, line_id, new, n) = {
        let g = ctl.proposals();
        let p = (g.list.iter().find(|p| p.view.id == i.id)).ok_or_else(|| {
            err(
                508,
                "この変更案はもうありません。もう一度「自動調整」をしてください",
            )
        })?;
        let (new, n) = match &i.trains {
            None => (p.new.clone(), p.view.metrics.changed),
            Some(ids) => {
                let mut d = p.base.old.clone();
                let mut n = 0;
                for t in &p.view.trains {
                    if let (true, Some(x)) = (ids.contains(&t.id), p.new.trains.get(&t.id)) {
                        d.trains.insert(t.id, x.clone());
                        n += 1;
                    }
                }
                (d, n)
            }
        };
        (p.base.clone(), p.view.line_id, new, n)
    };
    if n == 0 {
        return Err(err(501, "採用する列車を選んでください"));
    }
    let v = w.call(move |st| {
        let now = Base::load(st)?;
        if !now.same(&base) {
            return Err(err(508, CHANGED));
        }
        let e = changes(format!("変更案の採用（列車 {n} 本）"), &now.old, &new);
        let s = st.store.as_mut().ok_or_else(no_project)?;
        st.history.execute(s, Box::new(e))?;
        Ok(diagram(&now.net, &now.stock, &new, Some(line_id)))
    })??;
    // 残りの案は、採用する前のダイヤに対するもの
    ctl.proposals().list.clear();
    Ok(v)
}

/// 案を却下する（None なら全部）。プロジェクトには触らない。残りの案を返す。
pub fn run_reject(ctl: &AdjustControl, id: Option<u64>) -> Vec<ProposalView> {
    let mut g = ctl.proposals();
    g.list.retain(|p| id.is_some_and(|x| x != p.view.id));
    g.mark();
    g.views()
}
