//! 走行計算（05章 §3〜§5、RUN-001・RUN-003・RUN-004、T-304）。
//!
//! 最速運転（ランカーブの基本形）を求める：
//! 1. 制限速度プロファイル：列車の先頭が `s` にあるとき、列車が占める `[s−L, s]` のどこかにある最も低い
//!    制限（車両の最高速度を含む）。分岐器などの制限は後端が抜けるまで続く（05章 §3）
//! 2. 前進パス：最大の引張力で加速し、制限を超えない
//! 3. 後退パス：常用最大ブレーキ × 余裕率 β（既定 0.85）で、次の制限・停車に間に合わせる
//! 4. 両者の小さい方を速度とし、台形則で時刻を積分する
//!
//! 勾配・曲線・トンネルの抵抗は、列車の長さで平均した値を使う（列車を質点にしない、05章 §2.1）。
//! 結果の時刻はミリ秒に丸める（偶数丸め、05章 §4.5）。
//!
//! trace: T-304, FT-005

use crate::dynamics::TrainDyn;
use crate::path::{interp, Integral, RunPath};
use crate::{G, KMH};
use rail_track::Incompat;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// 停車（駅の停止位置）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StopSpec {
    /// 停止位置（列車の先頭）[m]
    pub at_m: f64,
    /// 停車時間 [s]
    pub dwell_s: f64,
}

/// 計算の設定。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RunOptions {
    /// 距離の刻み [m]（既定 1）
    pub ds_m: f64,
    /// ブレーキの余裕率 β（既定 0.85）
    pub brake_margin: f64,
    /// 曲線抵抗の係数 k_c [N/kN·m]（既定 600：R=600m で 1 N/kN）
    pub curve_k: f64,
    /// 始点の速度 [km/h]（既定 0：停車から発車）
    pub start_kmh: f64,
    /// 終点の速度 [km/h]（既定 0：停車）
    pub end_kmh: f64,
    /// 運転曲線を残す間隔 [m]（既定 10。力行・惰行・制動の切替点は必ず残す）
    pub profile_step_m: f64,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            ds_m: 1.0,
            brake_margin: 0.85,
            curve_k: 600.0,
            start_kmh: 0.0,
            end_kmh: 0.0,
            profile_step_m: 10.0,
        }
    }
}

/// 計算の依頼。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunRequest {
    pub path: RunPath,
    /// 途中の停車（終点の停車は `options.end_kmh` で表す）
    pub stops: Vec<StopSpec>,
    pub options: RunOptions,
}

/// 運転の状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    /// 力行
    Power,
    /// 定速（制限速度に沿って走る）
    Cruise,
    /// 惰行（デッドセクションなど）
    Coast,
    /// 制動
    Brake,
}

/// 運転曲線の1点。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct ProfilePoint {
    pub s_m: f64,
    pub v_kmh: f64,
    pub t_s: f64,
    /// その位置での制限速度（列車長を考慮、車両の最高速度を含む）
    pub vmax_kmh: f64,
    /// 列車長で平均した勾配 [‰]（上り正）
    pub grade_permil: f64,
    /// この点から次の点までの運転の状態
    pub phase: Phase,
}

/// 駅間（停車から次の停車まで）の時分。計算できなかった区間は None。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct SectionTime {
    pub from_m: f64,
    pub to_m: f64,
    /// 基準運転時分 [ms]
    pub run_ms: Option<i64>,
    /// 発車からの到着時刻 [ms]
    pub arrive_ms: Option<i64>,
    /// 発車時刻 [ms]（停車時間を含む、最初の区間は 0）
    pub depart_ms: Option<i64>,
    /// 区間の最高速度 [km/h]
    pub max_kmh: f64,
}

/// 警告（計算は続ける）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub enum RunWarning {
    /// 上り勾配で速度を保てず立ち往生する（車両性能の不足）
    StallOnGrade { at_m: f64, grade_permil: f64 },
    /// 下り勾配でブレーキが足りず、停止・制限に間に合わない
    InsufficientBrake { at_m: f64 },
    /// 牽引定数を超えている（F06 §4.1）
    Tonnage {
        hauled_t: f64,
        limit_t: f64,
        grade_permil: f64,
    },
}

impl RunWarning {
    pub fn message_ja(&self) -> String {
        match *self {
            RunWarning::StallOnGrade { at_m, grade_permil } => format!(
                "{at_m:.0} m 付近の上り勾配（{grade_permil:.1}‰）で速度を保てず、立ち往生します（引張力が足りません）"
            ),
            RunWarning::InsufficientBrake { at_m } => {
                format!("{at_m:.0} m 付近でブレーキが足りず、停止・制限に間に合いません")
            }
            RunWarning::Tonnage {
                hauled_t,
                limit_t,
                grade_permil,
            } => format!(
                "被牽引重量 {hauled_t:.0} t が牽引定数 {limit_t:.0} t（最急勾配 {grade_permil:.1}‰）を超えています"
            ),
        }
    }
}

/// 計算の結果。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RunResult {
    pub sections: Vec<SectionTime>,
    /// 運転曲線（間引き済み）
    pub profile: Vec<ProfilePoint>,
    pub warnings: Vec<RunWarning>,
    /// 終点の到着時刻 [ms]（停車時間を含む）。計算できなければ None
    pub total_ms: Option<i64>,
    pub length_m: f64,
    /// 列車長で平均した最急の上り勾配 [‰]
    pub max_grade_permil: f64,
    pub train_length_m: f64,
}

/// 計算できない入力。
#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize)]
pub enum RunError {
    #[error("経路が正しくありません：{0}")]
    Path(String),
    #[error("停車位置が正しくありません：{0}")]
    Stops(String),
    #[error("設定が正しくありません：{0}")]
    Options(String),
    #[error("{at_m:.0} m の所に入れません：{}", reason.message_ja())]
    Incompatible { at_m: f64, reason: Incompat },
}

/// ミリ秒に丸める（偶数丸め）。
fn ms(t_s: f64) -> i64 {
    (t_s * 1000.0).round_ties_even() as i64
}

/// 区間 `[from, to)` と `[a, b)` の重なりの長さ。
fn overlap(a: f64, b: f64, from: f64, to: f64) -> f64 {
    (b.min(to) - a.max(from)).max(0.0)
}

/// 走行計算（05章 §4）。
pub fn compute_run(train: &TrainDyn, req: &RunRequest) -> Result<RunResult, RunError> {
    let path = &req.path;
    let o = &req.options;
    path.validate().map_err(RunError::Path)?;
    if !(o.ds_m.is_finite() && (0.1..=10.0).contains(&o.ds_m)) {
        return Err(RunError::Options("距離の刻みは 0.1〜10 m".into()));
    }
    if !(o.brake_margin.is_finite() && (0.3..=1.0).contains(&o.brake_margin)) {
        return Err(RunError::Options("ブレーキの余裕率は 0.3〜1.0".into()));
    }
    if !(o.curve_k.is_finite() && (0.0..=2000.0).contains(&o.curve_k)) {
        return Err(RunError::Options("曲線抵抗の係数は 0〜2000".into()));
    }
    if !(o.start_kmh >= 0.0 && o.end_kmh >= 0.0 && o.start_kmh <= 400.0 && o.end_kmh <= 400.0) {
        return Err(RunError::Options("始点・終点の速度は 0〜400 km/h".into()));
    }
    if !(o.profile_step_m.is_finite() && o.profile_step_m >= o.ds_m) {
        return Err(RunError::Options("運転曲線の間隔は刻み以上".into()));
    }

    // 線路と車両の適合（軌間・電化・デッドセクション）
    let gauges = train.gauges();
    for p in &path.power {
        let reason = if !gauges.intersects(p.gauges) {
            Some(Incompat::Gauge)
        } else if let Some(d) = p.dead {
            (!train.passes_dead_section(d)).then_some(Incompat::DeadSection)
        } else {
            (!train.has_traction(p.electrification)).then_some(Incompat::Power)
        };
        if let Some(reason) = reason {
            return Err(RunError::Incompatible {
                at_m: p.from_m,
                reason,
            });
        }
    }

    // 格子
    let len = path.length_m;
    let n = (len / o.ds_m).ceil().max(1.0) as usize;
    let h = len / n as f64;
    let s_at = |i: usize| i as f64 * h;
    let l = train.length_m.max(h);

    // 停車位置 → 格子の番号（区間の境界）
    let mut bounds = vec![0usize];
    let mut dwell = Vec::new();
    let mut stops = req.stops.clone();
    stops.sort_by(|a, b| a.at_m.total_cmp(&b.at_m));
    for st in &stops {
        if !(st.at_m.is_finite() && st.dwell_s.is_finite() && st.dwell_s >= 0.0) {
            return Err(RunError::Stops("位置・停車時間が数ではありません".into()));
        }
        let i = (st.at_m / h).round() as i64;
        let prev = bounds.last().copied().unwrap_or(0) as i64;
        if i <= prev || i >= n as i64 {
            return Err(RunError::Stops(format!(
                "{:.1} m の停車が始点・終点・前の停車と重なっています",
                st.at_m
            )));
        }
        bounds.push(i as usize);
        dwell.push(st.dwell_s);
    }
    bounds.push(n);

    // 各点の量（速度によらないもの）
    let vtrain = train.max_speed_kmh * KMH;
    let mut base = vec![vtrain; n + 1];
    for lim in &path.limits {
        if lim.to_m < 0.0 || lim.from_m > len {
            continue;
        }
        let v = lim.v_kmh * KMH;
        let i0 = (lim.from_m / h).ceil().max(0.0) as usize;
        let i1 = ((lim.to_m / h).floor().max(0.0) as usize).min(n);
        for b in base.iter_mut().take(i1 + 1).skip(i0) {
            if v < *b {
                *b = v;
            }
        }
    }
    // 列車長の窓 [s−L, s] での最小（単調な両端キュー）
    let k = (l / h).ceil() as usize;
    let mut vmax = vec![0.0; n + 1];
    let mut dq: VecDeque<usize> = VecDeque::new();
    for i in 0..=n {
        while dq.back().is_some_and(|&j| base[j] >= base[i]) {
            dq.pop_back();
        }
        dq.push_back(i);
        while dq.front().is_some_and(|&j| j + k < i) {
            dq.pop_front();
        }
        vmax[i] = dq.front().map_or(base[i], |&j| base[j]);
    }

    let curv = Integral::new(&path.curvature);
    let mut grade = vec![0.0; n + 1]; // 小数（上り正）
    let mut fixed = vec![0.0; n + 1]; // 勾配・曲線の抵抗 [N]
    let mut tunnel = vec![0.0; n + 1];
    let mut elec = Vec::with_capacity(n + 1);
    let mut dead = Vec::with_capacity(n + 1);
    let mut max_grade = f64::NEG_INFINITY;
    let mut tunnels = path.tunnels.clone();
    tunnels.sort_by(|a, b| a.0.total_cmp(&b.0));
    let z0 = interp(&path.elevation, 0.0);
    for i in 0..=n {
        let s = s_at(i);
        let tail = (s - l).max(0.0);
        // 始点より後ろにはみ出した部分は平坦とみなす
        let g = (interp(&path.elevation, s) - if s >= l { interp(&path.elevation, tail) } else { z0 }) / l;
        let kappa = (curv.at(s) - curv.at(tail)) / l;
        grade[i] = g;
        max_grade = max_grade.max(g);
        fixed[i] = train.mass_kg * G * (g + o.curve_k * kappa / 1000.0);
        tunnel[i] = tunnels.iter().map(|&(a, b)| overlap(tail, s, a, b)).sum::<f64>() / l;
        let p = path.power_at(s);
        elec.push(p.electrification);
        dead.push(p.dead.is_some());
    }
    let max_grade = max_grade * 1000.0;

    let mut warnings = Vec::new();
    if let Some(limit) = train.tonnage_limit(max_grade.max(0.0)) {
        if train.hauled_t > limit + 1e-9 {
            warnings.push(RunWarning::Tonnage {
                hauled_t: train.hauled_t,
                limit_t: limit,
                grade_permil: max_grade,
            });
        }
    }

    let m_eff = train.m_eff_kg;
    let accel = |i: usize, v: f64| {
        let vk = v / KMH;
        (train.tractive_n(vk, elec[i], dead[i]) - train.running_resistance_n(vk, tunnel[i]) - fixed[i])
            / m_eff
    };
    let decel = |i: usize, v: f64| {
        let vk = v / KMH;
        (o.brake_margin * train.brake_n(vk) + train.running_resistance_n(vk, tunnel[i]) + fixed[i]) / m_eff
    };

    let mut v = vec![0.0; n + 1];
    let mut t = vec![0.0; n + 1];
    let mut phase = vec![Phase::Power; n + 1];
    let mut sections = Vec::new();
    let mut depart_ms = 0i64;
    let mut failed_at: Option<usize> = None;
    let nsec = bounds.len() - 1;
    for sec in 0..nsec {
        let (i0, i1) = (bounds[sec], bounds[sec + 1]);
        let from_m = s_at(i0);
        let to_m = s_at(i1);
        let empty = SectionTime {
            from_m,
            to_m,
            run_ms: None,
            arrive_ms: None,
            depart_ms: None,
            max_kmh: 0.0,
        };
        if failed_at.is_some() {
            sections.push(empty);
            continue;
        }
        let start = if sec == 0 { o.start_kmh * KMH } else { 0.0 };
        let end = if sec + 1 == nsec { o.end_kmh * KMH } else { 0.0 };
        // 前進パス
        let mut vf = vec![0.0; i1 - i0 + 1];
        vf[0] = start.min(vmax[i0]);
        let mut low_from: Option<usize> = None;
        let mut stall = None;
        for i in i0..i1 {
            let cur = vf[i - i0];
            let v2 = cur * cur + 2.0 * accel(i, cur) * h;
            if v2 <= 0.0 {
                stall = Some(i);
                break;
            }
            let nv = v2.sqrt().min(vmax[i + 1]);
            vf[i + 1 - i0] = nv;
            // 0.5 m/s 未満が 100 m 続いたら立ち往生（05章 §4.2）
            if nv < 0.5 {
                let from = *low_from.get_or_insert(i);
                if s_at(i + 1) - s_at(from) >= 100.0 && i + 1 < i1 {
                    stall = Some(i);
                    break;
                }
            } else {
                low_from = None;
            }
        }
        if let Some(i) = stall {
            // 立ち往生の手前までの運転曲線は残す
            for j in i0..=i {
                v[j] = vf[j - i0];
                if j > i0 {
                    let sum = v[j - 1] + v[j];
                    t[j] = if sum > 0.0 {
                        t[j - 1] + 2.0 * h / sum
                    } else {
                        t[j - 1]
                    };
                }
                phase[j] = Phase::Power;
            }
            warnings.push(RunWarning::StallOnGrade {
                at_m: s_at(i),
                grade_permil: grade[i] * 1000.0,
            });
            failed_at = Some(i);
            sections.push(empty);
            continue;
        }
        // 後退パス
        let mut vb = vec![0.0; i1 - i0 + 1];
        vb[i1 - i0] = end.min(vmax[i1]);
        for i in (i0 + 1..=i1).rev() {
            let cur = vb[i - i0];
            let v2 = cur * cur + 2.0 * decel(i, cur) * h;
            vb[i - 1 - i0] = v2.max(0.0).sqrt().min(vmax[i - 1]);
        }
        // 合成と時刻
        let mut brake_fail = None;
        for i in i0..=i1 {
            let (a, b) = (vf[i - i0], vb[i - i0]);
            v[i] = a.min(b);
            if i > i0 && i < i1 && v[i] <= 0.0 {
                brake_fail = Some(i);
                break;
            }
        }
        if brake_fail.is_none() && (i0..i1).any(|i| v[i] + v[i + 1] <= 0.0) {
            brake_fail = Some(i1);
        }
        if let Some(i) = brake_fail {
            for j in (i0 + 1)..=i {
                let sum = v[j - 1] + v[j];
                t[j] = if sum > 0.0 {
                    t[j - 1] + 2.0 * h / sum
                } else {
                    t[j - 1]
                };
                phase[j - 1] = Phase::Brake;
            }
            warnings.push(RunWarning::InsufficientBrake { at_m: s_at(i) });
            failed_at = Some(i);
            sections.push(empty);
            continue;
        }
        let t0 = t[i0];
        let mut vmx: f64 = 0.0;
        for i in i0..i1 {
            let sum = v[i] + v[i + 1];
            t[i + 1] = t[i] + 2.0 * h / sum;
            vmx = vmx.max(v[i + 1]);
            phase[i] = if vb[i + 1 - i0] < vf[i + 1 - i0] - 1e-9 {
                Phase::Brake
            } else if v[i + 1] >= vmax[i + 1] - 1e-9 && v[i] >= vmax[i] - 1e-9 {
                Phase::Cruise
            } else if train.tractive_n(v[i] / KMH, elec[i], dead[i]) <= 0.0 {
                Phase::Coast
            } else {
                Phase::Power
            };
        }
        phase[i1] = phase[i1.saturating_sub(1)];
        let run_ms = ms(t[i1] - t0);
        let arrive = depart_ms + run_ms;
        sections.push(SectionTime {
            from_m,
            to_m,
            run_ms: Some(run_ms),
            arrive_ms: Some(arrive),
            depart_ms: Some(depart_ms),
            max_kmh: vmx / KMH,
        });
        let d = dwell.get(sec).copied().unwrap_or(0.0);
        depart_ms = arrive + ms(d);
        // 次の区間の時刻は停車時間の後から
        if sec + 1 < nsec {
            t[i1] += d;
        }
    }

    // 運転曲線の間引き（状態の切替点と一定間隔、区間の端）
    let last = failed_at.unwrap_or(n);
    let mut profile = Vec::new();
    let mut last_s = f64::NEG_INFINITY;
    let mut is_bound = vec![false; n + 1];
    for &b in &bounds {
        is_bound[b] = true;
    }
    for i in 0..=last {
        let keep = i == 0
            || i == last
            || is_bound[i]
            || phase[i] != phase[i - 1]
            || s_at(i) - last_s >= o.profile_step_m - 1e-9;
        if keep {
            profile.push(ProfilePoint {
                s_m: s_at(i),
                v_kmh: v[i] / KMH,
                t_s: t[i],
                vmax_kmh: vmax[i] / KMH,
                grade_permil: grade[i] * 1000.0,
                phase: phase[i],
            });
            last_s = s_at(i);
        }
    }

    let total_ms = if failed_at.is_none() {
        sections.last().and_then(|s| s.arrive_ms)
    } else {
        None
    };
    Ok(RunResult {
        sections,
        profile,
        warnings,
        total_ms,
        length_m: len,
        max_grade_permil: max_grade,
        train_length_m: train.length_m,
    })
}
