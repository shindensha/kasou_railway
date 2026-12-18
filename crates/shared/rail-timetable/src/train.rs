//! 列車モデル（DES-06 §1.1、T-401）と、運転時分・余裕時分からの時刻の計算（§2.1、T-402）。
//!
//! 列車は始発駅・途中駅・終着駅の並び（[`TrainStop`]）と経由（[`crate::path::Via`]）を持つ。
//! 停車・通過は種別の既定（[`StopPattern`]）を当ててから駅ごとに切り替える。
//!
//! trace: T-401, T-402

use crate::path::Via;
use crate::time::{round_up, TimeMs, SECOND};
use serde::{Deserialize, Serialize};

/// 駅での扱い。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopKind {
    Origin,
    Stop,
    Pass,
    /// 運転停車（交換・待避。客扱い・荷扱いなし）
    OperationalStop,
    Terminus,
}

impl StopKind {
    pub fn stops(self) -> bool {
        !matches!(self, StopKind::Pass)
    }
}

/// 駅ごとの時刻。通過は `dep` だけ（通過時刻）。始発は `dep` だけ、終着は `arr` だけ。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrainStop {
    pub station: i64,
    pub kind: StopKind,
    #[serde(default)]
    pub arr: Option<TimeMs>,
    #[serde(default)]
    pub dep: Option<TimeMs>,
    /// 番線（線路 ID）
    #[serde(default)]
    pub track: Option<i64>,
    #[serde(default)]
    pub track_pinned: bool,
    /// 最小停車時間 [s]（None は駅・種別の既定）
    #[serde(default)]
    pub min_dwell_s: Option<u32>,
    #[serde(default)]
    pub time_pinned: bool,
}

impl TrainStop {
    pub fn new(station: i64, kind: StopKind) -> Self {
        Self {
            station,
            kind,
            arr: None,
            dep: None,
            track: None,
            track_pinned: false,
            min_dwell_s: None,
            time_pinned: false,
        }
    }
}

/// 種別の既定の停車駅（「普通＝全駅」など）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "stations", rename_all = "snake_case")]
pub enum StopPattern {
    /// 全駅に停車
    All,
    /// 始発・終着だけ（直行。貨物列車の既定）
    EndsOnly,
    /// 指定の駅に停車（始発・終着は常に停車）
    Listed(Vec<i64>),
}

/// 余裕時分（DES-06 §2.1）：`r`（率）と `c`（固定 [s]）。全体 → 列車 → 区間の順で上書き。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarginSpec {
    /// 余裕率（全体設定。既定 0.05）
    pub rate: f64,
    /// 固定余裕 [s]（既定 0）
    pub fixed_s: f64,
    /// 列車の設定（率・固定余裕）
    #[serde(default)]
    pub train: Option<(f64, f64)>,
    /// 区間（`stops[i]` → `stops[i+1]`）の設定。添字・率・固定余裕
    #[serde(default)]
    pub sections: Vec<(usize, f64, f64)>,
    /// 丸め単位 [ms]（既定 15 秒）
    pub rounding_ms: TimeMs,
}

impl Default for MarginSpec {
    fn default() -> Self {
        Self {
            rate: 0.05,
            fixed_s: 0.0,
            train: None,
            sections: Vec::new(),
            rounding_ms: 15 * SECOND,
        }
    }
}

impl MarginSpec {
    /// 区間 `i` の（率, 固定余裕 [s]）。
    pub fn for_section(&self, i: usize) -> (f64, f64) {
        if let Some((_, r, c)) = self.sections.iter().rev().find(|(j, _, _)| *j == i) {
            return (*r, *c);
        }
        self.train.unwrap_or((self.rate, self.fixed_s))
    }

    /// 計画運転時分 = round_up(T_base × (1 + r) + c, 丸め単位)
    pub fn planned_run_ms(&self, i: usize, base_ms: TimeMs) -> TimeMs {
        let (r, c) = self.for_section(i);
        // ミリ秒未満は浮動小数点の誤差なので四捨五入してから切り上げる
        let raw = ((base_ms as f64 * (1.0 + r) + c * 1000.0).round() as TimeMs).max(0);
        round_up(raw, self.rounding_ms)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Train {
    pub id: i64,
    /// 列車番号
    pub number: String,
    /// 種別（普通・急行・高速貨物 など）
    pub kind: String,
    #[serde(default)]
    pub name: Option<String>,
    /// 編成（編成 ID。共有スキーマの consist）
    #[serde(default)]
    pub consist: Option<i64>,
    pub via: Vec<Via>,
    pub stops: Vec<TrainStop>,
    #[serde(default)]
    pub margins: MarginSpec,
    #[serde(default)]
    pub priority: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize)]
pub enum TrainError {
    #[error("駅が2つ以上必要です")]
    TooFewStops,
    #[error("始発・終着の扱いが正しくありません")]
    BadEnds,
    #[error("{0} 番目の駅の時刻がありません")]
    MissingTime(usize),
    #[error("{0} 番目の駅で時刻が逆になっています")]
    TimeOrder(usize),
    #[error("区間の数が合いません（{expected} 区間に {got} 個）")]
    SectionCount { expected: usize, got: usize },
    #[error("{0} 番目の駅は時刻が固定されていて、計算した時刻と合いません")]
    Pinned(usize),
}

impl Train {
    /// 始発・終着だけを決めた列車（途中駅はあとで足す）。
    pub fn new(id: i64, number: impl Into<String>, kind: impl Into<String>, stations: &[i64]) -> Self {
        let n = stations.len();
        let stops = stations
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let k = if i == 0 {
                    StopKind::Origin
                } else if i + 1 == n {
                    StopKind::Terminus
                } else {
                    StopKind::Stop
                };
                TrainStop::new(*s, k)
            })
            .collect();
        Self {
            id,
            number: number.into(),
            kind: kind.into(),
            name: None,
            consist: None,
            via: Vec::new(),
            stops,
            margins: MarginSpec::default(),
            priority: None,
        }
    }

    /// 種別の既定の停車駅を当てる（途中駅の停車・通過を決め直す。運転停車はそのまま）。
    pub fn apply_pattern(&mut self, p: &StopPattern) {
        let n = self.stops.len();
        for (i, s) in self.stops.iter_mut().enumerate() {
            if i == 0 || i + 1 == n || s.kind == StopKind::OperationalStop {
                continue;
            }
            let stop = match p {
                StopPattern::All => true,
                StopPattern::EndsOnly => false,
                StopPattern::Listed(v) => v.contains(&s.station),
            };
            s.kind = if stop { StopKind::Stop } else { StopKind::Pass };
        }
    }

    /// 途中駅 `i` の停車・通過を切り替える。始発・終着は変えない。
    pub fn set_stop(&mut self, i: usize, stop: bool) -> bool {
        let n = self.stops.len();
        if i == 0 || i + 1 >= n {
            return false;
        }
        match self.stops.get_mut(i) {
            Some(s) => {
                s.kind = if stop { StopKind::Stop } else { StopKind::Pass };
                true
            }
            None => false,
        }
    }

    /// 形の検査：始発・終着、時刻の順（入っている時刻だけ）。
    pub fn validate(&self) -> Result<(), TrainError> {
        let n = self.stops.len();
        if n < 2 {
            return Err(TrainError::TooFewStops);
        }
        let ends_ok = self.stops[0].kind == StopKind::Origin
            && self.stops[n - 1].kind == StopKind::Terminus
            && self.stops[1..n - 1]
                .iter()
                .all(|s| !matches!(s.kind, StopKind::Origin | StopKind::Terminus));
        if !ends_ok {
            return Err(TrainError::BadEnds);
        }
        let mut last: Option<TimeMs> = None;
        for (i, s) in self.stops.iter().enumerate() {
            for t in [s.arr, s.dep].into_iter().flatten() {
                if last.is_some_and(|l| t < l) {
                    return Err(TrainError::TimeOrder(i));
                }
                last = Some(t);
            }
        }
        Ok(())
    }

    /// 始発の発車時刻と、駅間ごとの基準運転時分 [ms]（最速運転、通過・停車の別を含む）から、
    /// 余裕時分と停車時間を入れて各駅の時刻を決める（DES-06 §2.1）。
    ///
    /// `default_dwell_s` は停車駅の既定の停車時間。運転停車は `min_dwell_s`（既定 0）。
    /// 時刻固定の駅で計算結果と合わなければエラー（固定は動かさない）。
    pub fn plan_times(&mut self, base_ms: &[TimeMs], default_dwell_s: u32) -> Result<(), TrainError> {
        let n = self.stops.len();
        if n < 2 {
            return Err(TrainError::TooFewStops);
        }
        let ends_ok = self.stops[0].kind == StopKind::Origin
            && self.stops[n - 1].kind == StopKind::Terminus
            && self.stops[1..n - 1]
                .iter()
                .all(|s| !matches!(s.kind, StopKind::Origin | StopKind::Terminus));
        if !ends_ok {
            return Err(TrainError::BadEnds);
        }
        if base_ms.len() != n - 1 {
            return Err(TrainError::SectionCount {
                expected: n - 1,
                got: base_ms.len(),
            });
        }
        let mut t = self.stops[0].dep.ok_or(TrainError::MissingTime(0))?;
        let mut planned: Vec<(Option<TimeMs>, Option<TimeMs>)> = vec![(None, Some(t))];
        for i in 1..n {
            let arr = t + self.margins.planned_run_ms(i - 1, base_ms[i - 1]);
            let s = &self.stops[i];
            let (a, d) = match s.kind {
                StopKind::Pass => (None, Some(arr)),
                StopKind::Terminus => (Some(arr), None),
                StopKind::OperationalStop => (
                    Some(arr),
                    Some(arr + TimeMs::from(s.min_dwell_s.unwrap_or(0)) * SECOND),
                ),
                _ => (
                    Some(arr),
                    Some(arr + TimeMs::from(s.min_dwell_s.unwrap_or(default_dwell_s)) * SECOND),
                ),
            };
            // 時刻固定の駅：発車は固定の時刻より早めない（遅くなるならエラー）
            let d = match (s.time_pinned, s.dep, d) {
                (true, Some(fixed), Some(calc)) if calc > fixed => return Err(TrainError::Pinned(i)),
                (true, Some(fixed), Some(_)) => Some(fixed),
                _ => d,
            };
            // 終着駅の着時刻固定も同様に維持する（遅くなるならエラー）
            let a = match (s.time_pinned && s.kind == StopKind::Terminus, s.arr, a) {
                (true, Some(fixed), Some(calc)) if calc > fixed => return Err(TrainError::Pinned(i)),
                (true, Some(fixed), Some(_)) => Some(fixed),
                _ => a,
            };
            planned.push((a, d));
            t = d.unwrap_or(a.unwrap_or(arr));
        }
        for (s, (a, d)) in self.stops.iter_mut().zip(planned).skip(1) {
            s.arr = a;
            s.dep = d;
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::time::{parse_hms, MINUTE};

    #[test]
    fn margin_rounding_rules() {
        let m = MarginSpec::default();
        // 基準 4分30秒 × 1.05 = 283.5s → 15秒単位で切り上げ 285s
        assert_eq!(m.planned_run_ms(0, 270_000), 285_000);
        // ちょうど割り切れるときは足さない：200s×1.05=210s
        assert_eq!(m.planned_run_ms(0, 200_000), 210_000);
        // 列車設定 → 区間設定の順に上書き
        let m = MarginSpec {
            train: Some((0.10, 0.0)),
            sections: vec![(1, 0.0, 30.0)],
            ..MarginSpec::default()
        };
        assert_eq!(m.planned_run_ms(0, 270_000), 300_000);
        assert_eq!(m.planned_run_ms(1, 270_000), 300_000);
        assert_eq!(m.for_section(1), (0.0, 30.0));
        let m = MarginSpec {
            rounding_ms: 5 * SECOND,
            ..MarginSpec::default()
        };
        assert_eq!(m.planned_run_ms(0, 270_000), 285_000);
        assert_eq!(m.planned_run_ms(0, 100_000), 105_000);
    }

    #[test]
    fn pattern_and_plan() {
        let mut tr = Train::new(1, "101", "普通", &[10, 11, 12, 13]);
        tr.apply_pattern(&StopPattern::Listed(vec![12]));
        assert_eq!(tr.stops[1].kind, StopKind::Pass);
        assert_eq!(tr.stops[2].kind, StopKind::Stop);
        assert!(tr.set_stop(1, true));
        assert!(!tr.set_stop(0, false));
        tr.apply_pattern(&StopPattern::EndsOnly);
        assert!(tr.stops[1..3].iter().all(|s| s.kind == StopKind::Pass));
        tr.apply_pattern(&StopPattern::All);
        tr.stops[0].dep = parse_hms("10:00:00");
        tr.plan_times(&[270_000, 270_000, 120_000], 30).unwrap();
        // 285s 走って停車 30s
        assert_eq!(tr.stops[1].arr, parse_hms("10:04:45"));
        assert_eq!(tr.stops[1].dep, parse_hms("10:05:15"));
        assert_eq!(tr.stops[2].arr, parse_hms("10:10:00"));
        // 126s → 135s
        assert_eq!(tr.stops[3].arr, parse_hms("10:12:45"));
        assert_eq!(tr.stops[3].dep, None);
        tr.validate().unwrap();
        // 通過駅は通過時刻だけ
        tr.set_stop(2, false);
        tr.plan_times(&[270_000, 270_000, 120_000], 30).unwrap();
        assert_eq!(tr.stops[2].arr, None);
        assert_eq!(tr.stops[2].dep, parse_hms("10:10:00"));
    }

    #[test]
    fn pinned_and_errors() {
        let mut tr = Train::new(1, "5071", "高速貨物", &[1, 2, 3]);
        tr.stops[0].dep = Some(0);
        tr.stops[1].time_pinned = true;
        tr.stops[1].dep = Some(10 * MINUTE);
        tr.plan_times(&[5 * MINUTE, 5 * MINUTE], 60).unwrap();
        // 固定の発車時刻まで停車が延びる
        assert_eq!(tr.stops[1].dep, Some(10 * MINUTE));
        assert_eq!(tr.stops[2].arr, Some(10 * MINUTE + 315_000));
        tr.stops[1].dep = Some(5 * MINUTE);
        assert_eq!(
            tr.plan_times(&[5 * MINUTE, 5 * MINUTE], 60),
            Err(TrainError::Pinned(1))
        );
        assert_eq!(
            tr.plan_times(&[5 * MINUTE], 60),
            Err(TrainError::SectionCount { expected: 2, got: 1 })
        );
        let mut bad = Train::new(1, "1", "普通", &[1, 2]);
        bad.stops[1].kind = StopKind::Stop;
        assert_eq!(bad.validate(), Err(TrainError::BadEnds));
        let mut rev = Train::new(1, "1", "普通", &[1, 2]);
        rev.stops[0].dep = Some(100);
        rev.stops[1].arr = Some(50);
        assert_eq!(rev.validate(), Err(TrainError::TimeOrder(1)));
        assert_eq!(
            Train::new(1, "1", "x", &[1]).validate(),
            Err(TrainError::TooFewStops)
        );
        // 終着駅の着時刻固定：早着時は固定時刻を維持、遅着時は Pinned エラー
        let mut term = Train::new(2, "5072", "高速貨物", &[1, 2]);
        term.stops[0].dep = Some(0);
        term.stops[1].time_pinned = true;
        term.stops[1].arr = Some(10 * MINUTE);
        term.plan_times(&[5 * MINUTE], 60).unwrap();
        assert_eq!(term.stops[1].arr, Some(10 * MINUTE));
        term.stops[1].arr = Some(4 * MINUTE);
        assert_eq!(term.plan_times(&[5 * MINUTE], 60), Err(TrainError::Pinned(1)));
        // 始発・終着不正は plan_times でも BadEnds
        assert_eq!(bad.plan_times(&[5 * MINUTE], 30), Err(TrainError::BadEnds));
    }
}
