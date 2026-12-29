//! 解けない競合の説明（T-507、DES-06 §7・§8 例題5）：[`rail_opt::diagnose`] の結果を、駅名・列車番号・
//! 時刻の言葉にする。
//!
//! trace: T-507, T-508

use crate::adjust::{hm, AdjustSettings, LineProblem, Method};
use crate::proposal::Relax;
use crate::timetable::{TimetableData, TrainRec};
use rail_core::CancelToken;
use rail_opt::diagnose::{diagnose, Action, Cause, Contradiction, DiagnoseLimits, Fix, Late};
use rail_opt::MilpSolver;
use rail_timetable::{format_hms, StopKind, TimeMs};
use serde::Serialize;

/// 診断の時間の上限 [s]（計算時間の上限が短ければそちら）
const LIMIT_S: f64 = 20.0;
/// 固定した時刻を並べる数
const PINS: usize = 3;

#[derive(Debug, Clone, Serialize)]
pub struct TrainRef {
    pub id: i64,
    pub number: String,
}

/// 対策の候補。
#[derive(Debug, Clone, Serialize)]
pub struct FixView {
    pub text: String,
    /// そのときの列車の動き
    pub effect: String,
    pub j: f64,
    /// 線路の工事が要る
    pub builds: bool,
    /// この対策だけで路線全体が解けるか（分からなければ None）
    pub solves_all: Option<bool>,
    /// ボタンで当てられる対策（T-508）。工事が要れば None
    pub apply: Option<Vec<Relax>>,
}

/// 1つの矛盾。
#[derive(Debug, Clone, Serialize)]
pub struct ConflictView {
    pub place: String,
    pub at_ms: Option<TimeMs>,
    pub trains: Vec<TrainRef>,
    pub causes: Vec<String>,
    /// 原因がこれ以上減らせないと確かめた
    pub minimal: bool,
    pub fixes: Vec<FixView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiagnosisView {
    pub conflicts: Vec<ConflictView>,
    pub note: Option<String>,
    pub elapsed_ms: u64,
}

struct Words<'a> {
    d: &'a TimetableData,
    lp: &'a LineProblem,
}

impl Words<'_> {
    fn between(&self, section: usize) -> String {
        format!("{}–{} 間", self.lp.station(section), self.lp.station(section + 1))
    }
    fn train(&self, id: i64) -> Option<&TrainRec> {
        self.d.trains.get(&id)
    }
    /// 番線の固定：（駅名, 番線名）
    fn track(&self, id: i64, at: usize) -> (String, String) {
        let s = self.train(id).and_then(|t| t.stops.get(at));
        let st = s.and_then(|s| self.lp.ls.iter().find(|x| x.id == s.station));
        let name = st.and_then(|x| {
            let tr = s?.track?;
            x.tracks.iter().find(|y| y.0 == tr).map(|y| y.1.clone())
        });
        (
            st.map(|x| x.name.clone()).unwrap_or_default(),
            name.unwrap_or_else(|| "番線".into()),
        )
    }
    fn pins(&self, id: i64) -> Vec<String> {
        let Some(t) = self.train(id) else {
            return Vec::new();
        };
        let last = t.stops.len().saturating_sub(1);
        t.stops
            .iter()
            .enumerate()
            .filter(|(_, s)| s.time_pinned)
            .filter_map(|(k, s)| {
                let name = self.lp.ls.iter().find(|x| x.id == s.station)?.name.clone();
                Some(match (k == last, s.kind) {
                    (true, _) => format!("{name} {} 着", format_hms(s.arr?)),
                    (_, StopKind::Pass) => format!("{name} {} 通過", format_hms(s.dep?)),
                    _ => format!("{name} {} 発", format_hms(s.dep?)),
                })
            })
            .collect()
    }

    fn cause(&self, c: &Cause, set: &AdjustSettings) -> String {
        match *c {
            Cause::Pinned { train } => {
                let n = self.lp.number(train);
                let pins = self.pins(train);
                if pins.is_empty() || self.train(train).is_some_and(|t| t.no_auto) {
                    return format!("列車 {n} は「自動調整で変えない」");
                }
                let more = if pins.len() > PINS { " など" } else { "" };
                let list: Vec<&str> = pins.iter().take(PINS).map(String::as_str).collect();
                format!("列車 {n} の時刻の固定（{}{more}）", list.join("、"))
            }
            Cause::TrackPinned { train, at } => {
                let (st, tr) = self.track(train, at);
                format!("列車 {} の番線の固定（{st}の{tr}）", self.lp.number(train))
            }
            Cause::MaxWait => format!("待機の上限 {}", hm(set.max_wait_s * 1000)),
            Cause::NoNewStops => "運転停車を足さない設定".into(),
            Cause::NoOriginDelay => "始発の発車を遅らせない設定".into(),
            Cause::NoTrackChange => "番線を変えない設定".into(),
            Cause::Tracks { station } => {
                let n = self.lp.pb.stations.get(station).map_or(0, |s| s.tracks);
                let name = self.lp.station(station);
                if n < 2 {
                    format!("{name}には交換・待避できる線路がない")
                } else {
                    format!("{name}の着発線は {n} 本")
                }
            }
            Cause::Single { section } => {
                format!("{}は単線で、途中に交換できる所がない", self.between(section))
            }
        }
    }

    /// 変更の説明。`end` なら言い切り、そうでなければ次に続く形
    fn action(&self, a: &Action, end: bool) -> String {
        let tail = |done: &str, on: &str| if end { done.to_string() } else { on.to_string() };
        match a {
            Action::Unpin { train } => format!(
                "列車 {} の{}を外{}",
                self.lp.number(*train),
                self.pin_word(*train),
                tail("す", "し")
            ),
            Action::UnpinTrack { train, at } => {
                let (st, tr) = self.track(*train, *at);
                format!(
                    "列車 {} の番線の固定（{st}の{tr}）を外{}",
                    self.lp.number(*train),
                    tail("す", "し")
                )
            }
            Action::MaxWait { ms } => format!("待機の上限を {} に{}", hm(*ms), tail("する", "し")),
            Action::AllowNewStops => {
                format!("運転停車を足{}", tail("してよいことにする", "してよいことにし"))
            }
            Action::AllowOriginDelay => {
                format!("始発の発車を遅らせてよいことに{}", tail("する", "し"))
            }
            Action::AllowTrackChange => format!("番線を変えてよいことに{}", tail("する", "し")),
            Action::AddTracks { station, count } => format!(
                "{}に交換・待避用の線路を {count} 本足{}",
                self.lp.station(*station),
                tail("す", "し")
            ),
            Action::Double { section } => {
                format!("{}を複線に{}", self.between(*section), tail("する", "し"))
            }
            Action::PassingLoop { section, at, unpin } => {
                let km = |i: usize| self.lp.ls.get(i).map_or(0.0, |s| s.km);
                let from = (km(section + 1) - km(*section)).abs() * at;
                let place = format!(
                    "{}の、{}から {from:.1} km 付近に信号場（交換設備）を作",
                    self.between(*section),
                    self.lp.station(*section)
                );
                if unpin.is_empty() {
                    return format!("{place}{}", tail("る", "り"));
                }
                let names: Vec<String> = unpin
                    .iter()
                    .map(|t| format!("列車 {} の{}", self.lp.number(*t), self.pin_word(*t)))
                    .collect();
                format!("{place}り、{}も外{}", names.join("と"), tail("す", "し"))
            }
        }
    }

    fn pin_word(&self, id: i64) -> &'static str {
        let t = self.train(id);
        match (
            t.is_some_and(|t| t.no_auto),
            t.is_some_and(|t| t.stops.iter().any(|s| s.time_pinned)),
        ) {
            (true, true) => "「自動調整で変えない」と時刻の固定",
            (true, false) => "「自動調整で変えない」",
            _ => "時刻の固定",
        }
    }

    fn late(&self, l: &Late) -> String {
        let st = l
            .station
            .map_or_else(|| "信号場".to_string(), |j| self.lp.station(j));
        if l.dep_delay_ms == 0 {
            return format!(
                "列車 {} が{st}に {} 着（{} 遅れ）",
                self.lp.number(l.train),
                format_hms(l.dep_ms),
                hm(l.end_delay_ms)
            );
        }
        let end = if l.end_delay_ms == l.dep_delay_ms {
            String::new()
        } else {
            format!("、終着は {} 遅れ", hm(l.end_delay_ms))
        };
        format!(
            "列車 {} が{st}を {} 発（{} 遅れ{end}）",
            self.lp.number(l.train),
            format_hms(l.dep_ms),
            hm(l.dep_delay_ms)
        )
    }

    fn fix(&self, f: &Fix) -> FixView {
        let n = f.actions.len();
        let text: Vec<String> = f
            .actions
            .iter()
            .enumerate()
            .map(|(i, a)| self.action(a, i + 1 == n))
            .collect();
        let late: Vec<String> = f.late.iter().map(|l| self.late(l)).collect();
        FixView {
            text: text.join("、"),
            effect: if late.is_empty() {
                "遅れる列車はありません".into()
            } else {
                late.join("、")
            },
            j: f.j,
            builds: f.actions.iter().any(Action::builds),
            solves_all: f.solves_all,
            apply: f.actions.iter().map(|a| self.relax(a)).collect(),
        }
    }

    /// 工事の要らない対策なら、当てられる形にする。
    fn relax(&self, a: &Action) -> Option<Relax> {
        Some(match a {
            Action::Unpin { train } => Relax::Unpin { train: *train },
            Action::UnpinTrack { train, at } => Relax::UnpinTrack {
                train: *train,
                station: self.train(*train)?.stops.get(*at)?.station,
            },
            Action::MaxWait { ms } => Relax::MaxWait {
                s: (ms + 999).div_euclid(1000),
            },
            Action::AllowNewStops => Relax::AllowNewStops,
            Action::AllowOriginDelay => Relax::AllowOriginDelay,
            Action::AllowTrackChange => Relax::AllowTrackChange,
            Action::AddTracks { .. } | Action::Double { .. } | Action::PassingLoop { .. } => return None,
        })
    }

    fn relax_text(&self, r: &Relax) -> Option<String> {
        let a = match *r {
            Relax::Unpin { train } => Action::Unpin { train },
            Relax::UnpinTrack { train, station } => Action::UnpinTrack {
                train,
                at: self
                    .train(train)?
                    .stops
                    .iter()
                    .position(|s| s.station == station)?,
            },
            Relax::MaxWait { s } => Action::MaxWait { ms: s * 1000 },
            Relax::AllowNewStops => Action::AllowNewStops,
            Relax::AllowOriginDelay => Action::AllowOriginDelay,
            Relax::AllowTrackChange => Action::AllowTrackChange,
        };
        Some(self.action(&a, true))
    }

    fn conflict(&self, c: &Contradiction, set: &AdjustSettings) -> ConflictView {
        let single = |s: usize| self.lp.pb.sections.get(s).is_some_and(|x| x.single);
        let in_section = c.causes.iter().any(|x| matches!(x, Cause::Single { .. }));
        let station = c
            .causes
            .iter()
            .find_map(|x| match x {
                Cause::Tracks { station } => Some(self.lp.station(*station)),
                _ => None,
            })
            .or_else(|| {
                c.causes.iter().find_map(|x| match x {
                    Cause::TrackPinned { train, at } => {
                        let st = self.track(*train, *at).0;
                        (!st.is_empty()).then_some(st)
                    }
                    _ => None,
                })
            });
        // 場所：単線が原因ならその駅間、駅の線路の数が原因ならその駅
        let place = match (c.section, station) {
            (Some(s), None) => format!("{}{}", self.between(s), if single(s) { "（単線）" } else { "" }),
            (Some(s), Some(_)) if in_section => format!("{}（単線）", self.between(s)),
            (_, Some(name)) => name,
            (None, None) => "この路線".into(),
        };
        ConflictView {
            place,
            at_ms: c.at_ms,
            trains: c
                .trains
                .iter()
                .map(|&id| TrainRef {
                    id,
                    number: self.lp.number(id),
                })
                .collect(),
            causes: c.causes.iter().map(|x| self.cause(x, set)).collect(),
            minimal: c.minimal,
            fixes: c.fixes.iter().map(|f| self.fix(f)).collect(),
        }
    }
}

/// 当てた対策の説明（`d` は当てる前のダイヤ）。
pub(crate) fn relax_texts(d: &TimetableData, lp: &LineProblem, list: &[Relax]) -> Vec<String> {
    let w = Words { d, lp };
    list.iter().filter_map(|r| w.relax_text(r)).collect()
}

/// 解けなかった問題の原因と対策を調べる。中断されたら None。
pub(crate) fn explain(
    d: &TimetableData,
    lp: &LineProblem,
    set: &AdjustSettings,
    unplaced: &[i64],
    solver: &dyn MilpSolver,
    cancel: &CancelToken,
) -> Option<DiagnosisView> {
    let limits = DiagnoseLimits {
        time_limit_s: set.time_limit_s.min(LIMIT_S),
        ..DiagnoseLimits::default()
    };
    let r = diagnose(&lp.pb, &lp.hard, unplaced, solver, limits, cancel);
    if cancel.is_cancelled() {
        return None;
    }
    let w = Words { d, lp };
    let note = if r.solvable {
        Some(if set.method == Method::Local {
            "全体最適化なら解けます。「調整の設定」の「方法」を「自動」か「全体最適化」にしてください。"
                .into()
        } else {
            "競合のないダイヤはあります。「計算時間の上限」を延ばして、もう一度実行してください。".into()
        })
    } else if r.conflicts.is_empty() {
        let hints: Vec<String> = r
            .hints
            .iter()
            .map(|a| format!("「{}」", w.action(a, true)))
            .collect();
        Some(if hints.is_empty() {
            "決めた時間では、原因を絞り込めませんでした。「計算時間の上限」を延ばすか、列車の本数や時刻の固定を減らしてください。".into()
        } else {
            format!(
                "決めた時間では、原因を絞り込めませんでした。{} と、競合のないダイヤが作れます。",
                hints.join("か")
            )
        })
    } else if r.rest_ok != Some(true) {
        Some("ここに出したもののほかにも、解けない所があるかもしれません。".into())
    } else {
        None
    };
    Some(DiagnosisView {
        conflicts: r.conflicts.iter().map(|c| w.conflict(c, set)).collect(),
        note,
        elapsed_ms: r.elapsed_ms,
    })
}
