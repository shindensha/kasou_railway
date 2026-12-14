//! 現示体系と信号間隔（04章 §4.3・§5.2、SIG-006、T-208）。
//!
//! - 現示：停止（R）・警戒（YY）・注意（Y）・減速（YG）・進行（G）・高速進行（GG）
//! - 現示体系：3・4・5・6 現示。次の信号の現示から、この信号の現示が決まる
//! - 分岐側の進路は、進路上の制限速度を超えない現示に抑える（例：45 km/h の分岐へは注意）
//! - 信号間隔：制動距離・見通し距離・過走余裕から、閉塞信号の最小間隔を求める
//!
//! trace: T-208

use serde::{Deserialize, Serialize};

/// 現示。順序は制限の強い順（R が最も強い）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Aspect {
    /// 停止
    R,
    /// 警戒（次の停止信号まで短い）
    YY,
    /// 注意（次が停止）
    Y,
    /// 減速（次が注意）
    YG,
    /// 進行
    G,
    /// 高速進行（6現示のみ）
    GG,
}

impl Aspect {
    pub fn label_ja(self) -> &'static str {
        match self {
            Aspect::R => "停止",
            Aspect::YY => "警戒",
            Aspect::Y => "注意",
            Aspect::YG => "減速",
            Aspect::G => "進行",
            Aspect::GG => "高速進行",
        }
    }
}

/// 現示体系（3〜6 現示）。既定は5現示。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AspectSystem {
    #[serde(rename = "3")]
    Three,
    #[serde(rename = "4")]
    Four,
    #[default]
    #[serde(rename = "5")]
    Five,
    #[serde(rename = "6")]
    Six,
}

impl AspectSystem {
    pub fn code(self) -> &'static str {
        match self {
            AspectSystem::Three => "3",
            AspectSystem::Four => "4",
            AspectSystem::Five => "5",
            AspectSystem::Six => "6",
        }
    }
    pub fn from_code(s: &str) -> Option<Self> {
        Some(match s {
            "3" => AspectSystem::Three,
            "4" => AspectSystem::Four,
            "5" => AspectSystem::Five,
            "6" => AspectSystem::Six,
            _ => return None,
        })
    }
    /// 使える現示（制限の強い順）
    pub fn aspects(self) -> &'static [Aspect] {
        match self {
            AspectSystem::Three => &[Aspect::R, Aspect::Y, Aspect::G],
            AspectSystem::Four => &[Aspect::R, Aspect::Y, Aspect::YG, Aspect::G],
            AspectSystem::Five => &[Aspect::R, Aspect::YY, Aspect::Y, Aspect::YG, Aspect::G],
            AspectSystem::Six => &[
                Aspect::R,
                Aspect::YY,
                Aspect::Y,
                Aspect::YG,
                Aspect::G,
                Aspect::GG,
            ],
        }
    }
    pub fn has(self, a: Aspect) -> bool {
        self.aspects().contains(&a)
    }
    /// 線路の最高速度から停止までに使える閉塞区間の数（3現示は1区間、4・5現示は YG→Y→R の2区間、
    /// 6現示は G→YG→Y→R の3区間）
    pub fn braking_sections(self) -> u32 {
        match self {
            AspectSystem::Three => 1,
            AspectSystem::Four | AspectSystem::Five => 2,
            AspectSystem::Six => 3,
        }
    }
}

/// 現示ごとの許容速度の既定値 [km/h]（04章 §4.3）。
pub fn speed_kmh(sys: AspectSystem, a: Aspect, line_kmh: f64) -> f64 {
    match a {
        Aspect::R => 0.0,
        Aspect::YY => 25.0,
        Aspect::Y => 45.0,
        Aspect::YG => 75.0,
        // 6現示の進行は高速進行より一段低い
        Aspect::G if sys == AspectSystem::Six => line_kmh.min(110.0),
        Aspect::G | Aspect::GG => line_kmh,
    }
}

/// 進路が開通しているとき、次の信号の現示 `next` からこの信号の現示を決める。
///
/// - `cap_kmh`：進路上の制限速度（分岐側の制限など）。超えない現示に抑える
/// - `short_overlap`：次の停止信号までが短い（過走余裕が足りない）。警戒（YY）があれば使う
pub fn next_aspect(sys: AspectSystem, next: Aspect, cap_kmh: Option<f64>, short_overlap: bool) -> Aspect {
    let base = match next {
        Aspect::R if short_overlap && sys.has(Aspect::YY) => Aspect::YY,
        Aspect::R | Aspect::YY => Aspect::Y,
        Aspect::Y if sys.has(Aspect::YG) => Aspect::YG,
        Aspect::Y => Aspect::G,
        Aspect::YG => Aspect::G,
        Aspect::G | Aspect::GG if sys.has(Aspect::GG) => Aspect::GG,
        Aspect::G | Aspect::GG => Aspect::G,
    };
    match cap_kmh {
        Some(cap) => base.min(cap_aspect(sys, cap)),
        None => base,
    }
}

/// 制限速度 `cap` を超えない最も高い現示（停止は除く）。どれも超えるなら最も低い進行系の現示。
pub fn cap_aspect(sys: AspectSystem, cap_kmh: f64) -> Aspect {
    let line = f64::INFINITY;
    sys.aspects()
        .iter()
        .rev()
        .copied()
        .filter(|a| *a != Aspect::R)
        .find(|a| speed_kmh(sys, *a, line) <= cap_kmh + 1e-9)
        .or_else(|| sys.aspects().get(1).copied())
        .unwrap_or(Aspect::Y)
}

/// 停止信号から手前へ並ぶ信号の現示（`n` 個、先頭が停止）。開通している直線の続きを想定。
pub fn chain(sys: AspectSystem, n: usize) -> Vec<Aspect> {
    let mut out: Vec<Aspect> = Vec::with_capacity(n);
    for i in 0..n {
        let a = match out.last() {
            None if i == 0 => Aspect::R,
            Some(prev) => next_aspect(sys, *prev, None, false),
            None => Aspect::R,
        };
        out.push(a);
    }
    out
}

/// 信号間隔を決めるブレーキの条件（04章 §5.2 の既定値）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BrakeSpec {
    /// 設計常用減速度 [m/s²]
    pub decel_mps2: f64,
    /// 見通し・反応の時間 [s]（見通し距離 = 速度 × この時間）
    pub sight_s: f64,
    /// 過走余裕 [m]
    pub overlap_m: f64,
}

impl Default for BrakeSpec {
    fn default() -> Self {
        Self {
            decel_mps2: 0.7,
            sight_s: 3.0,
            overlap_m: 50.0,
        }
    }
}

/// 制動距離 [m]。下り勾配 `downhill_permil`（‰、正の値）は 10‰ ごとに 3% 長くする。
pub fn brake_distance_m(v_kmh: f64, downhill_permil: f64, spec: &BrakeSpec) -> f64 {
    let v = v_kmh / 3.6;
    let d = v * v / (2.0 * spec.decel_mps2.max(1e-6));
    d * (1.0 + 0.03 * downhill_permil.max(0.0) / 10.0)
}

/// 閉塞信号の最小間隔 [m]：`(D_brake + D_sight) / 区間数 + 過走余裕`。
pub fn required_spacing_m(sys: AspectSystem, v_kmh: f64, downhill_permil: f64, spec: &BrakeSpec) -> f64 {
    let sight = v_kmh / 3.6 * spec.sight_s;
    (brake_distance_m(v_kmh, downhill_permil, spec) + sight) / f64::from(sys.braking_sections())
        + spec.overlap_m
}

/// 信号間隔 `spacing_m` で止まれる最高速度 [km/h]（5 km/h 刻みに切り下げ。0 なら走れない）。
pub fn max_speed_for_spacing(
    sys: AspectSystem,
    spacing_m: f64,
    downhill_permil: f64,
    spec: &BrakeSpec,
) -> f64 {
    let mut v = 0.0;
    while v < 400.0 && required_spacing_m(sys, v + 5.0, downhill_permil, spec) <= spacing_m + 1e-9 {
        v += 5.0;
    }
    v
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn spacing_matches_design_example() {
        // 04章 §5.2 の例：120 km/h、0.7 m/s² → 制動 793 m、見通し 100 m、過走余裕 50 m
        let s = BrakeSpec::default();
        assert!((brake_distance_m(120.0, 0.0, &s) - 793.65).abs() < 0.1);
        assert!((required_spacing_m(AspectSystem::Three, 120.0, 0.0, &s) - 943.65).abs() < 0.1);
        assert!((required_spacing_m(AspectSystem::Five, 120.0, 0.0, &s) - 496.8).abs() < 0.1);
        // 下り 10‰ で制動距離が 3% 長い
        assert!((brake_distance_m(120.0, 10.0, &s) / brake_distance_m(120.0, 0.0, &s) - 1.03).abs() < 1e-9);
        // 上り勾配は短くしない
        assert_eq!(
            brake_distance_m(120.0, -10.0, &s),
            brake_distance_m(120.0, 0.0, &s)
        );
        // 逆算：500 m の間隔なら5現示で 120 km/h、3現示では 80 km/h まで
        assert_eq!(max_speed_for_spacing(AspectSystem::Five, 500.0, 0.0, &s), 120.0);
        let v3 = max_speed_for_spacing(AspectSystem::Three, 500.0, 0.0, &s);
        assert!(required_spacing_m(AspectSystem::Three, v3, 0.0, &s) <= 500.0);
        assert!(required_spacing_m(AspectSystem::Three, v3 + 5.0, 0.0, &s) > 500.0);
    }

    #[test]
    fn aspect_chains() {
        use Aspect::*;
        assert_eq!(chain(AspectSystem::Three, 4), vec![R, Y, G, G]);
        assert_eq!(chain(AspectSystem::Four, 5), vec![R, Y, YG, G, G]);
        assert_eq!(chain(AspectSystem::Five, 5), vec![R, Y, YG, G, G]);
        assert_eq!(chain(AspectSystem::Six, 6), vec![R, Y, YG, G, GG, GG]);
        // 過走余裕が短いときの警戒（5・6現示だけ）
        assert_eq!(next_aspect(AspectSystem::Five, R, None, true), YY);
        assert_eq!(next_aspect(AspectSystem::Three, R, None, true), Y);
        assert_eq!(next_aspect(AspectSystem::Five, YY, None, false), Y);
    }

    #[test]
    fn diverging_route_caps_aspect() {
        use Aspect::*;
        // 04章 §4.3 の例：12番分岐（45 km/h）の副本線へ → 注意
        assert_eq!(next_aspect(AspectSystem::Five, G, Some(45.0), false), Y);
        assert_eq!(next_aspect(AspectSystem::Five, G, Some(75.0), false), YG);
        assert_eq!(next_aspect(AspectSystem::Five, G, Some(80.0), false), YG);
        // 制限がどの現示より低ければ、最も低い進行系
        assert_eq!(next_aspect(AspectSystem::Five, G, Some(15.0), false), YY);
        assert_eq!(next_aspect(AspectSystem::Three, G, Some(15.0), false), Y);
        // 制限は現示を上げない
        assert_eq!(next_aspect(AspectSystem::Five, R, Some(120.0), false), Y);
        assert_eq!(speed_kmh(AspectSystem::Six, G, 130.0), 110.0);
        assert_eq!(AspectSystem::from_code("4"), Some(AspectSystem::Four));
    }
}
