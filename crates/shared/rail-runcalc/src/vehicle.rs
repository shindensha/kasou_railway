//! 車両形式（05章 §1.1、VEH-001〜012、T-301）。
//!
//! 1つの形式は「1つの単位」を表す：電車・気動車なら固定編成（`cars` 両）、機関車・貨車・客車なら1両。
//! 編成（[`crate::Consist`]）はこの単位の個体を並べたもの。
//!
//! 質量の考え方：
//! - 空車重量 `empty_mass_t`（単位全体）
//! - 定員乗車の重量 ＝ 空車 ＋ 定員 × 1人あたり重量（旅客）
//! - 積車の重量 ＝ 空車 ＋ 最大積載（貨物）
//! - 加速度の性能曲線は「平坦線・定員乗車（貨車は積車）」の値（05章 §1.3）として、引張力に換算して使う。
//!   乗車率・積載が増えると同じ引張力で加速度が下がる（VEH-016）
//!
//! trace: T-301, T-302, FT-005

use crate::curve::{CurveError, CurveKind, PerfCurve};
use crate::{G, KMH};
use rail_track::{DeadSection, Electrification, GaugeSet, VehicleCompat};
use serde::{Deserialize, Serialize};

/// 車両の区分（05章 §1.1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Category {
    /// 電車
    Emu,
    /// 気動車
    Dmu,
    /// 機関車
    Loco,
    /// 客車
    Coach,
    /// 貨車
    Wagon,
    /// 高速鉄道
    HighSpeed,
}

impl Category {
    pub fn label_ja(self) -> &'static str {
        match self {
            Category::Emu => "電車",
            Category::Dmu => "気動車",
            Category::Loco => "機関車",
            Category::Coach => "客車",
            Category::Wagon => "貨車",
            Category::HighSpeed => "高速鉄道",
        }
    }
    /// 自分で走る区分（引張力が必須）。
    pub fn is_powered(self) -> bool {
        matches!(
            self,
            Category::Emu | Category::Dmu | Category::Loco | Category::HighSpeed
        )
    }
}

/// 走行抵抗の係数（05章 §2.1）：`R = (A + B·v + C·v²) · m·g / 1000` [N]、v は km/h。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Resistance {
    pub a: f64,
    pub b: f64,
    pub c: f64,
}

impl Resistance {
    /// 電車の既定（ゲーム用の初期値、05章 §2.1）
    pub const EMU: Resistance = Resistance {
        a: 1.6,
        b: 0.035,
        c: 0.00028,
    };
    /// 抵抗なし（解析解との比較用）
    pub const ZERO: Resistance = Resistance {
        a: 0.0,
        b: 0.0,
        c: 0.0,
    };

    /// 単位重量あたりの抵抗 [N/kN]。`c_factor` はトンネル内で C 項に掛ける係数。
    pub fn per_kn(&self, v_kmh: f64, c_factor: f64) -> f64 {
        self.a + self.b * v_kmh + self.c * c_factor * v_kmh * v_kmh
    }
}

/// 引張力の与え方。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Traction {
    /// 加速度の曲線 [km/h/s]（平坦線・定員乗車時）。電車・気動車向け
    Accel(PerfCurve),
    /// 引張力の曲線 [kN]。機関車向け（CR-04）
    Force(PerfCurve),
}

/// 牽引定数の表の1行（F06 §4.1）：勾配 [‰] で牽引できる最大の被牽引重量 [t]。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TonnageRating {
    pub grade_permil: f64,
    pub tonnes: f64,
}

/// 車両形式。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VehicleType {
    pub name: String,
    pub category: Category,
    /// 最高速度 [km/h]（VEH-002）
    pub max_speed_kmh: f64,
    /// 両数（VEH-009）。電車の固定編成は 2 以上、機関車・貨車・客車は 1
    pub cars: u32,
    /// 1両の長さ [m]（連結面間、VEH-008）
    pub car_length_m: f64,
    /// 空車重量 [t]（単位全体、VEH-007）
    pub empty_mass_t: f64,
    /// 定員 [人]（単位全体）
    pub capacity: u32,
    /// 1人あたりの重量 [kg]（既定 55）
    pub mass_per_pax_kg: f64,
    /// 最大積載 [t]（貨車）
    pub max_payload_t: f64,
    /// 回転部分の等価質量係数 γ
    pub gamma: f64,
    pub resistance: Resistance,
    /// トンネル内で走行抵抗の C 項に掛ける係数（RUN-005）
    pub tunnel_factor: f64,
    /// 引張力。動力のない車両（客車・貨車）は None
    pub traction: Option<Traction>,
    /// 常用最大減速度の曲線 [km/h/s]（定員乗車・積車時、VEH-004）。ブレーキを使えない車両は 0
    pub brake: PerfCurve,
    /// 非常減速度 [km/h/s]
    pub emergency_decel_kmhps: f64,
    /// 対応軌間（VEH-011）
    pub gauges: GaugeSet,
    /// 対応電化（VEH-010）。電気で動く車両だけ
    pub power: Vec<Electrification>,
    /// 内燃動力（ディーゼル）で、架線なしでも走れる
    pub diesel: bool,
    /// 惰行で通過できるデッドセクション
    pub dead_sections: Vec<DeadSection>,
    /// 牽引定数（機関車、勾配の昇順）
    pub tonnage: Vec<TonnageRating>,
    /// 連結器の種類。同じ文字列どうしだけ連結できる（VEH-013。例：「自連」、電車は形式ごと）
    pub coupler: String,
    /// 外形の高さ（レール面から、車両限界）[m]（CR-11・FWAG-011）
    #[serde(default = "default_height_m")]
    pub height_m: f64,
    /// 外形の幅 [m]
    #[serde(default = "default_width_m")]
    pub width_m: f64,
    /// 1両の軸数
    #[serde(default = "default_axles")]
    pub axles: u32,
}

/// 外形の高さの既定 [m]
pub const DEFAULT_HEIGHT_M: f64 = 3.8;
/// 外形の幅の既定 [m]
pub const DEFAULT_WIDTH_M: f64 = 2.95;
/// 1両の軸数の既定
pub const DEFAULT_AXLES: u32 = 4;

fn default_height_m() -> f64 {
    DEFAULT_HEIGHT_M
}
fn default_width_m() -> f64 {
    DEFAULT_WIDTH_M
}
fn default_axles() -> u32 {
    DEFAULT_AXLES
}

/// 形式の入力の誤り。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VehicleIssue {
    /// 項目名（画面の入力欄と対応）
    pub field: &'static str,
    pub message: String,
}

impl VehicleIssue {
    fn new(field: &'static str, message: impl Into<String>) -> Self {
        Self {
            field,
            message: message.into(),
        }
    }
}

fn range(
    out: &mut Vec<VehicleIssue>,
    field: &'static str,
    label: &str,
    v: f64,
    lo: f64,
    hi: f64,
    unit: &str,
) {
    if !v.is_finite() || v < lo || v > hi {
        out.push(VehicleIssue::new(
            field,
            format!("{label}は {lo}〜{hi}{unit} で指定してください"),
        ));
    }
}

fn curve_issue(field: &'static str, label: &str, e: CurveError) -> VehicleIssue {
    VehicleIssue::new(field, format!("{label}：{e}"))
}

impl VehicleType {
    /// 長さ [m]（単位全体）
    pub fn length_m(&self) -> f64 {
        self.car_length_m * self.cars as f64
    }

    /// 定員乗車・積車の重量 [t]（性能曲線の基準）
    pub fn rated_mass_t(&self) -> f64 {
        self.empty_mass_t + self.capacity as f64 * self.mass_per_pax_kg / 1000.0 + self.max_payload_t
    }

    /// 積める重量の上限 [t]（旅客は定員の 250%、貨車は最大積載）
    pub fn payload_limit_t(&self) -> f64 {
        self.capacity as f64 * self.mass_per_pax_kg / 1000.0 * 2.5 + self.max_payload_t
    }

    /// 乗車率から積載重量 [t] を求める（旅客、0.0〜2.5）。
    pub fn pax_load_t(&self, load_factor: f64) -> f64 {
        self.capacity as f64 * load_factor.clamp(0.0, 2.5) * self.mass_per_pax_kg / 1000.0
    }

    /// 速度 v [km/h] での引張力 [N]（平坦線・明かり区間）。動力のない車両は 0。
    ///
    /// 加速度の曲線は定員乗車・積車の重量で `F = m_eff·a + R_run(v)` に換算する（05章 §2.1）。
    pub fn tractive_force_n(&self, v_kmh: f64) -> f64 {
        match &self.traction {
            None => 0.0,
            Some(Traction::Force(c)) => c.at(v_kmh) * 1000.0,
            Some(Traction::Accel(c)) => {
                let m = self.rated_mass_t() * 1000.0;
                let m_eff = m * (1.0 + self.gamma);
                m_eff * c.at(v_kmh) * KMH + self.resistance.per_kn(v_kmh, 1.0) * m * G / 1000.0
            }
        }
    }

    /// 速度 v [km/h] での常用最大ブレーキ力 [N]（定員乗車・積車の重量での減速度から）。
    pub fn brake_force_n(&self, v_kmh: f64) -> f64 {
        let m_eff = self.rated_mass_t() * 1000.0 * (1.0 + self.gamma);
        m_eff * self.brake.at(v_kmh) * KMH
    }

    /// 架線から電気を受けて走る車両。
    pub fn is_electric(&self) -> bool {
        self.traction.is_some() && !self.diesel
    }

    /// 電化方式 `e` の区間で引張力を出せる。
    pub fn can_draw(&self, e: Electrification) -> bool {
        self.traction.is_some() && (self.diesel || self.power.contains(&e))
    }

    /// 経路探索用の適合条件（rail-track の [`VehicleCompat`]）。軸重は空車。
    pub fn compat(&self) -> VehicleCompat {
        VehicleCompat {
            gauges: self.gauges,
            self_powered: self.diesel,
            power: self.power.clone(),
            dead_sections: self.dead_sections.clone(),
            height_m: self.height_m,
            width_m: self.width_m,
            axle_load_t: self.axle_load_t(0.0),
        }
    }

    /// 積載 `load_t`（形式全体）のときの軸重 [t]：重量を全部の軸で割る。
    pub fn axle_load_t(&self, load_t: f64) -> f64 {
        (self.empty_mass_t + load_t) / f64::from((self.cars * self.axles).max(1))
    }

    /// 勾配 `g` [‰] での牽引定数 [t]（表を線形補間、表の外は端の値）。表がなければ None。
    pub fn tonnage_at(&self, g: f64) -> Option<f64> {
        let t = &self.tonnage;
        let first = t.first()?;
        if g <= first.grade_permil {
            return Some(first.tonnes);
        }
        for w in t.windows(2) {
            if g <= w[1].grade_permil {
                let r = (g - w[0].grade_permil) / (w[1].grade_permil - w[0].grade_permil);
                return Some(w[0].tonnes + (w[1].tonnes - w[0].tonnes) * r);
            }
        }
        Some(t[t.len() - 1].tonnes)
    }

    /// 入力の検証（T-301）。誤りがなければ空。
    pub fn validate(&self) -> Vec<VehicleIssue> {
        let mut out = Vec::new();
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > 60 {
            out.push(VehicleIssue::new("name", "形式名は 1〜60 文字にしてください"));
        }
        range(
            &mut out,
            "max_speed_kmh",
            "最高速度",
            self.max_speed_kmh,
            5.0,
            400.0,
            " km/h",
        );
        if self.cars == 0 || self.cars > 32 {
            out.push(VehicleIssue::new("cars", "両数は 1〜32 で指定してください"));
        }
        if self.cars > 1 && matches!(self.category, Category::Loco | Category::Wagon) {
            out.push(VehicleIssue::new(
                "cars",
                "機関車・貨車は1両ずつの形式にしてください（編成で並べます）",
            ));
        }
        range(
            &mut out,
            "car_length_m",
            "1両の長さ",
            self.car_length_m,
            2.0,
            50.0,
            " m",
        );
        range(
            &mut out,
            "empty_mass_t",
            "空車重量",
            self.empty_mass_t,
            0.1,
            2000.0,
            " t",
        );
        range(
            &mut out,
            "mass_per_pax_kg",
            "1人あたりの重量",
            self.mass_per_pax_kg,
            30.0,
            150.0,
            " kg",
        );
        range(
            &mut out,
            "max_payload_t",
            "最大積載",
            self.max_payload_t,
            0.0,
            500.0,
            " t",
        );
        if self.capacity > 10_000 {
            out.push(VehicleIssue::new(
                "capacity",
                "定員は 0〜10000 人で指定してください",
            ));
        }
        range(&mut out, "gamma", "回転部分の係数 γ", self.gamma, 0.0, 0.5, "");
        let r = self.resistance;
        range(&mut out, "resistance", "走行抵抗 A", r.a, 0.0, 20.0, "");
        range(&mut out, "resistance", "走行抵抗 B", r.b, 0.0, 1.0, "");
        range(&mut out, "resistance", "走行抵抗 C", r.c, 0.0, 0.05, "");
        range(
            &mut out,
            "tunnel_factor",
            "トンネル係数",
            self.tunnel_factor,
            1.0,
            5.0,
            "",
        );
        match &self.traction {
            None if self.category.is_powered() => out.push(VehicleIssue::new(
                "traction",
                format!("{}には加速性能（引張力）が必要です", self.category.label_ja()),
            )),
            None => {}
            Some(Traction::Accel(c)) => {
                if let Err(e) = c.validate(CurveKind::Accel) {
                    out.push(curve_issue("traction", "加速性能", e));
                }
            }
            Some(Traction::Force(c)) => {
                if let Err(e) = c.validate(CurveKind::Force) {
                    out.push(curve_issue("traction", "引張力", e));
                }
            }
        }
        if self.traction.is_some() && !self.diesel && self.power.is_empty() {
            out.push(VehicleIssue::new(
                "power",
                "動力車は対応する電化方式を1つ以上選ぶか、ディーゼルにしてください",
            ));
        }
        if self.traction.is_none() && (self.diesel || !self.power.is_empty()) {
            out.push(VehicleIssue::new(
                "power",
                "動力のない車両には電化方式・ディーゼルを指定しません",
            ));
        }
        // ブレーキの効かない車両（回送の貨車など）は全点 0 を許す（速度の並びなどは検証する）
        match self.brake.validate(CurveKind::Decel) {
            Ok(()) => {}
            Err(CurveError::ZeroAtStart) if self.brake.points.iter().all(|p| p.y == 0.0) => {}
            Err(e) => out.push(curve_issue("brake", "減速性能", e)),
        }
        range(
            &mut out,
            "emergency_decel_kmhps",
            "非常減速度",
            self.emergency_decel_kmhps,
            0.0,
            20.0,
            " km/h/s",
        );
        if self.emergency_decel_kmhps < self.brake.max() {
            out.push(VehicleIssue::new(
                "emergency_decel_kmhps",
                "非常減速度は常用最大減速度以上にしてください",
            ));
        }
        if self.gauges.is_empty() {
            out.push(VehicleIssue::new("gauges", "対応軌間を1つ以上選んでください"));
        }
        for (i, t) in self.tonnage.iter().enumerate() {
            if !t.grade_permil.is_finite()
                || !t.tonnes.is_finite()
                || t.tonnes < 0.0
                || !(0.0..=100.0).contains(&t.grade_permil)
                || (i > 0 && t.grade_permil <= self.tonnage[i - 1].grade_permil)
            {
                out.push(VehicleIssue::new(
                    "tonnage",
                    format!(
                        "牽引定数の {} 行目が正しくありません（勾配は 0〜100‰ の昇順、重量は 0 以上）",
                        i + 1
                    ),
                ));
                break;
            }
        }
        if !self.tonnage.is_empty() && self.category != Category::Loco {
            out.push(VehicleIssue::new("tonnage", "牽引定数は機関車だけに指定します"));
        }
        if self.coupler.trim().is_empty() || self.coupler.chars().count() > 30 {
            out.push(VehicleIssue::new(
                "coupler",
                "連結器の種類は 1〜30 文字にしてください",
            ));
        }
        if !(2.0..=6.0).contains(&self.height_m) {
            out.push(VehicleIssue::new(
                "height_m",
                "外形の高さは 2〜6 m にしてください",
            ));
        }
        if !(2.0..=4.0).contains(&self.width_m) {
            out.push(VehicleIssue::new("width_m", "外形の幅は 2〜4 m にしてください"));
        }
        if !(2..=16).contains(&self.axles) {
            out.push(VehicleIssue::new("axles", "1両の軸数は 2〜16 にしてください"));
        }
        out
    }
}

#[cfg(test)]
pub(crate) mod testing {
    //! テスト用の形式（実在の形式ではない）。
    use super::*;

    pub fn emu4() -> VehicleType {
        VehicleType {
            name: "通勤形 4両（試験用）".into(),
            category: Category::Emu,
            max_speed_kmh: 110.0,
            cars: 4,
            car_length_m: 20.0,
            empty_mass_t: 128.0,
            capacity: 560,
            mass_per_pax_kg: 55.0,
            max_payload_t: 0.0,
            gamma: 0.08,
            resistance: Resistance::EMU,
            tunnel_factor: 1.7,
            traction: Some(Traction::Accel(PerfCurve::new(&[
                (0.0, 3.0),
                (35.0, 3.0),
                (50.0, 2.2),
                (70.0, 1.5),
                (90.0, 1.0),
                (110.0, 0.6),
            ]))),
            brake: PerfCurve::constant(4.0),
            emergency_decel_kmhps: 4.5,
            gauges: GaugeSet::NARROW,
            power: vec![Electrification::DC1500],
            diesel: false,
            dead_sections: vec![],
            tonnage: vec![],
            coupler: "通勤形".into(),
            height_m: 3.8,
            width_m: 2.95,
            axles: 4,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::testing::emu4;
    use super::*;

    #[test]
    fn masses_and_lengths() {
        let t = emu4();
        assert_eq!(t.length_m(), 80.0);
        assert!((t.rated_mass_t() - 158.8).abs() < 1e-9);
        assert!((t.pax_load_t(1.0) - 30.8).abs() < 1e-9);
        assert!((t.pax_load_t(9.0) - 77.0).abs() < 1e-9); // 250% で頭打ち
        assert!(t.validate().is_empty(), "{:?}", t.validate());
    }

    #[test]
    fn accel_curve_converts_to_force_at_rated_mass() {
        // ゴールデン：v=0 で F = m_eff·a + A·m·g/1000
        let t = emu4();
        let m = 158.8e3;
        let expect = m * 1.08 * 3.0 / 3.6 + 1.6 * m * G / 1000.0;
        assert!((t.tractive_force_n(0.0) - expect).abs() < 1e-6);
        // v=100 では A+B·v+C·v² = 1.6+3.5+2.8 = 7.9 N/kN
        let a100 = 0.8;
        let expect = m * 1.08 * a100 / 3.6 + 7.9 * m * G / 1000.0;
        assert!((t.tractive_force_n(100.0) - expect).abs() < 1e-6);
        // ブレーキ力：m_eff·b
        assert!((t.brake_force_n(50.0) - m * 1.08 * 4.0 / 3.6).abs() < 1e-6);
    }

    #[test]
    fn resistance_formula_golden() {
        // R = (A + B·v + C·v²)、トンネルでは C 項だけ係数倍
        let r = Resistance::EMU;
        assert!((r.per_kn(0.0, 1.0) - 1.6).abs() < 1e-12);
        assert!((r.per_kn(80.0, 1.0) - (1.6 + 2.8 + 1.792)).abs() < 1e-12);
        assert!((r.per_kn(80.0, 1.7) - (1.6 + 2.8 + 1.792 * 1.7)).abs() < 1e-12);
    }

    #[test]
    fn validation_reports_each_field() {
        let mut t = emu4();
        t.name = " ".into();
        t.max_speed_kmh = 0.0;
        t.cars = 0;
        t.traction = None;
        t.gauges = GaugeSet::of(&[]);
        t.emergency_decel_kmhps = 1.0;
        t.coupler.clear();
        let f: Vec<_> = t.validate().iter().map(|i| i.field).collect();
        for want in [
            "name",
            "max_speed_kmh",
            "cars",
            "traction",
            "power",
            "gauges",
            "emergency_decel_kmhps",
            "coupler",
        ] {
            assert!(f.contains(&want), "{want} がない：{f:?}");
        }
        // 電気車は電化方式が必要、動力のない車両は電化方式を持たない
        let mut e = emu4();
        e.power.clear();
        assert!(e.validate().iter().any(|i| i.field == "power"));
        let mut w = emu4();
        w.category = Category::Wagon;
        w.cars = 1;
        w.traction = None;
        assert!(w.validate().iter().any(|i| i.field == "power"));
        w.power.clear();
        assert!(w.validate().is_empty(), "{:?}", w.validate());
        // ブレーキの効かない貨車は可
        w.brake = PerfCurve::constant(0.0);
        assert!(w.validate().is_empty());
    }

    #[test]
    fn tonnage_interpolation() {
        let mut l = emu4();
        l.category = Category::Loco;
        l.cars = 1;
        l.tonnage = vec![
            TonnageRating {
                grade_permil: 0.0,
                tonnes: 2000.0,
            },
            TonnageRating {
                grade_permil: 10.0,
                tonnes: 1300.0,
            },
            TonnageRating {
                grade_permil: 25.0,
                tonnes: 650.0,
            },
        ];
        assert_eq!(l.tonnage_at(-3.0), Some(2000.0));
        assert_eq!(l.tonnage_at(5.0), Some(1650.0));
        assert_eq!(l.tonnage_at(40.0), Some(650.0));
        assert!(l.validate().is_empty(), "{:?}", l.validate());
        assert_eq!(emu4().tonnage_at(5.0), None);
    }

    #[test]
    fn compat_and_power() {
        let t = emu4();
        assert!(t.can_draw(Electrification::DC1500));
        assert!(!t.can_draw(Electrification::None));
        assert!(!t.can_draw(Electrification::AC20K_50));
        assert!(t.is_electric());
        let c = t.compat();
        assert!(!c.self_powered);
        assert_eq!(c.power, vec![Electrification::DC1500]);
    }

    #[test]
    fn axle_load_and_outline() {
        // FT-009：128 t ÷（4両×4軸）＝ 8 t、積載 32 t で 10 t
        let t = emu4();
        assert!((t.axle_load_t(0.0) - 8.0).abs() < 1e-9);
        assert!((t.axle_load_t(32.0) - 10.0).abs() < 1e-9);
        let c = t.compat();
        assert_eq!((c.height_m, c.width_m), (3.8, 2.95));
        assert!((c.axle_load_t - 8.0).abs() < 1e-9);
        let bad = VehicleType {
            height_m: 7.0,
            axles: 1,
            ..emu4()
        };
        let fields: Vec<_> = bad.validate().iter().map(|i| i.field).collect();
        assert!(
            fields.contains(&"height_m") && fields.contains(&"axles"),
            "{fields:?}"
        );
    }
}
