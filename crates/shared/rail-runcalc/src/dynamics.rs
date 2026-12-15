//! 編成の力学的な合成（05章 §2.1、CR-04・FT-005）。
//!
//! - 引張力：動力車（機関車・電車・気動車）の和。電気車はその区間の電化方式に対応しているときだけ、
//!   デッドセクションでは電気車は 0（惰行）
//! - 質量・等価質量：全車の和（積載を含む）
//! - 走行抵抗：車両ごとの式の和（トンネル内は C 項を係数倍）
//! - ブレーキ力：各車のブレーキ力の和（ブレーキの効かない車両は 0）
//! - 牽引定数：機関車の表の和（重連は和 × 0.95、F06 §4.1）
//!
//! trace: T-304, T-307, FT-005

use crate::consist::{Consist, ConsistIssue, Stock};
use crate::vehicle::{Category, VehicleType};
use crate::G;
use rail_track::{DeadSection, Electrification, Gauge, GaugeSet, VehicleCompat};
use serde::Serialize;

/// 重連の牽引定数の係数（F06 §4.1）
pub const MULTI_LOCO_FACTOR: f64 = 0.95;

#[derive(Debug, Clone)]
struct VehDyn {
    ty: VehicleType,
    mass_kg: f64,
    m_eff_kg: f64,
}

/// 走行計算に使う編成の性能。
#[derive(Debug, Clone)]
pub struct TrainDyn {
    vehicles: Vec<VehDyn>,
    /// 編成長 [m]
    pub length_m: f64,
    /// 質量 [kg]（積載を含む）
    pub mass_kg: f64,
    /// 等価質量 [kg]（回転部分を含む）
    pub m_eff_kg: f64,
    /// 最高速度 [km/h]（全車の最低、F06 §5）
    pub max_speed_kmh: f64,
    /// 被牽引重量 [t]（動力のない車両の重量の和、牽引定数の照査用）
    pub hauled_t: f64,
}

/// 編成の概要（画面表示用）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TrainSummary {
    pub length_m: f64,
    pub cars: u32,
    pub mass_t: f64,
    pub hauled_t: f64,
    pub max_speed_kmh: f64,
    /// 起動時の引張力 [kN]（直流1500V・ディーゼルで出せる最大）
    pub start_force_kn: f64,
    /// 平坦線での起動加速度 [km/h/s]
    pub start_accel_kmhps: f64,
    /// 常用最大の減速度 [km/h/s]（低速時）
    pub brake_decel_kmhps: f64,
    pub gauges: Vec<u16>,
}

impl TrainDyn {
    /// 編成から作る。編成に誤りがあれば（動力車がない場合を含む）その一覧を返す。
    pub fn new(consist: &Consist, stock: &Stock<'_>) -> Result<Self, Vec<ConsistIssue>> {
        let issues = consist.validate(stock, true);
        if !issues.is_empty() {
            return Err(issues);
        }
        let mut vehicles = Vec::with_capacity(consist.len());
        for s in &consist.slots {
            // 検証済みなので形式は必ずある
            let Some(ty) = stock.type_of(s.unit).cloned() else {
                continue;
            };
            let mass_kg = (ty.empty_mass_t + s.load_t) * 1000.0;
            let m_eff_kg = mass_kg * (1.0 + ty.gamma);
            vehicles.push(VehDyn {
                ty,
                mass_kg,
                m_eff_kg,
            });
        }
        Ok(Self::from_vehicles(vehicles))
    }

    /// 形式と積載の並びから直接作る（保存データを使わない計算・テスト用）。
    pub fn from_types(list: &[(VehicleType, f64)]) -> Self {
        Self::from_vehicles(
            list.iter()
                .map(|(ty, load_t)| {
                    let mass_kg = (ty.empty_mass_t + load_t) * 1000.0;
                    VehDyn {
                        ty: ty.clone(),
                        mass_kg,
                        m_eff_kg: mass_kg * (1.0 + ty.gamma),
                    }
                })
                .collect(),
        )
    }

    fn from_vehicles(vehicles: Vec<VehDyn>) -> Self {
        let mut length_m = 0.0;
        let mut mass_kg = 0.0;
        let mut m_eff_kg = 0.0;
        let mut hauled = 0.0;
        let mut vmax = f64::INFINITY;
        for v in &vehicles {
            length_m += v.ty.length_m();
            mass_kg += v.mass_kg;
            m_eff_kg += v.m_eff_kg;
            if v.ty.traction.is_none() {
                hauled += v.mass_kg / 1000.0;
            }
            vmax = vmax.min(v.ty.max_speed_kmh);
        }
        Self {
            vehicles,
            length_m,
            mass_kg,
            m_eff_kg,
            max_speed_kmh: vmax,
            hauled_t: hauled,
        }
    }

    fn powered(&self) -> impl Iterator<Item = &VehDyn> {
        self.vehicles.iter().filter(|v| v.ty.traction.is_some())
    }

    /// 動力車のうち、電化方式 `e` の区間で引張力を出せるものがある。
    pub fn has_traction(&self, e: Electrification) -> bool {
        self.powered().any(|v| v.ty.can_draw(e))
    }

    /// 引張力 [N]。`dead` はデッドセクション内（電気車は惰行）。
    pub fn tractive_n(&self, v_kmh: f64, e: Electrification, dead: bool) -> f64 {
        self.powered()
            .filter(|v| v.ty.can_draw(e) && !(dead && v.ty.is_electric()))
            .map(|v| v.ty.tractive_force_n(v_kmh))
            .sum()
    }

    /// 走行抵抗 [N]（勾配・曲線を除く）。`tunnel_frac` は列車のうちトンネル内にある割合（0〜1）。
    pub fn running_resistance_n(&self, v_kmh: f64, tunnel_frac: f64) -> f64 {
        self.vehicles
            .iter()
            .map(|v| {
                let f = 1.0 + (v.ty.tunnel_factor - 1.0) * tunnel_frac;
                v.ty.resistance.per_kn(v_kmh, f) * v.mass_kg * G / 1000.0
            })
            .sum()
    }

    /// 常用最大ブレーキ力 [N]。
    pub fn brake_n(&self, v_kmh: f64) -> f64 {
        self.vehicles.iter().map(|v| v.ty.brake_force_n(v_kmh)).sum()
    }

    /// 全車が対応する軌間。
    pub fn gauges(&self) -> GaugeSet {
        let gs: Vec<Gauge> = Gauge::ALL
            .into_iter()
            .filter(|g| self.vehicles.iter().all(|v| v.ty.gauges.contains(*g)))
            .collect();
        GaugeSet::of(&gs)
    }

    /// 電気の動力車が全車通過できるデッドセクション。
    pub fn passes_dead_section(&self, d: DeadSection) -> bool {
        self.powered()
            .filter(|v| v.ty.is_electric())
            .all(|v| v.ty.dead_sections.contains(&d))
    }

    /// 経路探索用の適合条件（rail-track の `route_for` に渡す）。
    ///
    /// 軌間は全車の共通部分、電化方式は動力車のどれかが対応すればよい（和集合）、
    /// デッドセクションは電気の動力車すべてが対応するもの。外形の高さ・幅と軸重（積荷を含む）は全車の最大。
    pub fn compat(&self) -> VehicleCompat {
        let mut power: Vec<Electrification> = Vec::new();
        let mut diesel = false;
        for v in self.powered() {
            diesel |= v.ty.diesel;
            for e in &v.ty.power {
                if !power.contains(e) {
                    power.push(*e);
                }
            }
        }
        power.sort();
        let all = [DeadSection::DcAc, DeadSection::AcFrequency, DeadSection::AcPhase];
        VehicleCompat {
            gauges: self.gauges(),
            self_powered: diesel,
            power,
            dead_sections: all.into_iter().filter(|d| self.passes_dead_section(*d)).collect(),
            // 限界・軸重（CR-11）：全車の最大
            height_m: self.vehicles.iter().map(|v| v.ty.height_m).fold(0.0, f64::max),
            width_m: self.vehicles.iter().map(|v| v.ty.width_m).fold(0.0, f64::max),
            axle_load_t: self
                .vehicles
                .iter()
                .map(|v| v.ty.axle_load_t(v.mass_kg / 1000.0 - v.ty.empty_mass_t))
                .fold(0.0, f64::max),
        }
    }

    /// 勾配 `g` [‰] での牽引定数 [t]。動力車がすべて牽引定数の表を持つ機関車のときだけ Some。
    pub fn tonnage_limit(&self, g: f64) -> Option<f64> {
        let mut sum = 0.0;
        let mut n = 0;
        for v in self.powered() {
            if v.ty.category != Category::Loco {
                return None;
            }
            sum += v.ty.tonnage_at(g)?;
            n += 1;
        }
        if n == 0 {
            return None;
        }
        Some(if n >= 2 { sum * MULTI_LOCO_FACTOR } else { sum })
    }

    /// 画面表示用の概要。
    pub fn summary(&self) -> TrainSummary {
        let mut f0 = self.tractive_n(0.0, Electrification::None, false);
        for e in self.compat().power {
            f0 = f0.max(self.tractive_n(0.0, e, false));
        }
        let r0 = self.running_resistance_n(0.0, 0.0);
        TrainSummary {
            length_m: self.length_m,
            cars: self.vehicles.iter().map(|v| v.ty.cars).sum(),
            mass_t: self.mass_kg / 1000.0,
            hauled_t: self.hauled_t,
            max_speed_kmh: self.max_speed_kmh,
            start_force_kn: f0 / 1000.0,
            start_accel_kmhps: ((f0 - r0) / self.m_eff_kg * 3.6).max(0.0),
            brake_decel_kmhps: self.brake_n(0.0) / self.m_eff_kg * 3.6,
            gauges: self.gauges().iter().map(|g| g.mm()).collect(),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
pub(crate) mod tests {
    use super::*;
    use crate::curve::PerfCurve;
    use crate::vehicle::testing::emu4;
    use crate::vehicle::{Resistance, TonnageRating, Traction};

    pub(crate) fn loco() -> VehicleType {
        VehicleType {
            name: "電気機関車（試験用）".into(),
            category: Category::Loco,
            max_speed_kmh: 100.0,
            cars: 1,
            car_length_m: 18.0,
            empty_mass_t: 100.0,
            capacity: 0,
            mass_per_pax_kg: 55.0,
            max_payload_t: 0.0,
            gamma: 0.15,
            resistance: Resistance {
                a: 1.6,
                b: 0.035,
                c: 0.0004,
            },
            tunnel_factor: 1.7,
            traction: Some(Traction::Force(PerfCurve::new(&[
                (0.0, 330.0),
                (36.0, 330.0),
                (60.0, 204.0),
                (80.0, 153.0),
                (100.0, 122.0),
            ]))),
            brake: PerfCurve::constant(3.0),
            emergency_decel_kmhps: 4.0,
            gauges: GaugeSet::NARROW,
            power: vec![Electrification::DC1500],
            diesel: false,
            dead_sections: vec![],
            tonnage: vec![
                TonnageRating {
                    grade_permil: 0.0,
                    tonnes: 2000.0,
                },
                TonnageRating {
                    grade_permil: 10.0,
                    tonnes: 1300.0,
                },
            ],
            coupler: "自連".into(),
            height_m: 3.8,
            width_m: 2.95,
            axles: 4,
        }
    }

    pub(crate) fn wagon() -> VehicleType {
        VehicleType {
            name: "貨車（試験用）".into(),
            category: Category::Wagon,
            max_speed_kmh: 95.0,
            cars: 1,
            car_length_m: 15.0,
            empty_mass_t: 20.0,
            capacity: 0,
            mass_per_pax_kg: 55.0,
            max_payload_t: 40.0,
            gamma: 0.05,
            resistance: Resistance {
                a: 1.2,
                b: 0.02,
                c: 0.0003,
            },
            tunnel_factor: 1.5,
            traction: None,
            brake: PerfCurve::constant(2.5),
            emergency_decel_kmhps: 3.5,
            gauges: GaugeSet::DUAL_1067_1435,
            power: vec![],
            diesel: false,
            dead_sections: vec![],
            tonnage: vec![],
            coupler: "自連".into(),
            height_m: 3.8,
            width_m: 2.95,
            axles: 4,
        }
    }

    #[test]
    fn loco_hauled_sums() {
        // 機関車1両＋積車の貨車10両（被牽引 600t）
        let mut list = vec![(loco(), 0.0)];
        list.extend((0..10).map(|_| (wagon(), 40.0)));
        let t = TrainDyn::from_types(&list);
        assert_eq!(t.length_m, 168.0);
        assert!((t.mass_kg - 700e3).abs() < 1e-6);
        assert!((t.hauled_t - 600.0).abs() < 1e-9);
        assert!((t.m_eff_kg - (100e3 * 1.15 + 600e3 * 1.05)).abs() < 1e-6);
        assert_eq!(t.max_speed_kmh, 95.0);
        // 引張力は機関車だけ、電化に対応しないと 0、デッドセクションでも 0
        assert_eq!(t.tractive_n(10.0, Electrification::DC1500, false), 330e3);
        assert_eq!(t.tractive_n(10.0, Electrification::None, false), 0.0);
        assert_eq!(t.tractive_n(10.0, Electrification::DC1500, true), 0.0);
        // ブレーキ力は全車の和（積車基準）
        let b = 100e3 * 1.15 * 3.0 / 3.6 + 10.0 * 60e3 * 1.05 * 2.5 / 3.6;
        assert!((t.brake_n(30.0) - b).abs() < 1e-6);
        // 抵抗は車両ごとの式の和
        let r = (1.6 + 0.035 * 50.0 + 0.0004 * 2500.0) * 100e3 * G / 1000.0
            + (1.2 + 0.02 * 50.0 + 0.0003 * 2500.0) * 600e3 * G / 1000.0;
        assert!((t.running_resistance_n(50.0, 0.0) - r).abs() < 1e-6);
        // 軌間は共通部分（貨車は三線軌条対応でも機関車が 1067 だけ）
        assert_eq!(t.gauges(), GaugeSet::NARROW);
        // 牽引定数
        assert_eq!(t.tonnage_limit(5.0), Some(1650.0));
        let two = TrainDyn::from_types(&[(loco(), 0.0), (loco(), 0.0), (wagon(), 0.0)]);
        assert_eq!(two.tonnage_limit(0.0), Some(4000.0 * MULTI_LOCO_FACTOR));
        // 電車には牽引定数がない
        assert_eq!(TrainDyn::from_types(&[(emu4(), 0.0)]).tonnage_limit(0.0), None);
    }

    #[test]
    fn coupled_units_keep_performance() {
        // T-307：同じ形式の併結は長さ・質量・引張力が倍、加速度は同じ
        let one = TrainDyn::from_types(&[(emu4(), 30.0)]);
        let two = TrainDyn::from_types(&[(emu4(), 30.0), (emu4(), 30.0)]);
        assert_eq!(two.length_m, 2.0 * one.length_m);
        assert!((two.mass_kg - 2.0 * one.mass_kg).abs() < 1e-6);
        let f1 = one.tractive_n(40.0, Electrification::DC1500, false);
        let f2 = two.tractive_n(40.0, Electrification::DC1500, false);
        assert!((f2 - 2.0 * f1).abs() < 1e-6);
        let a = |t: &TrainDyn| {
            (t.tractive_n(40.0, Electrification::DC1500, false) - t.running_resistance_n(40.0, 0.0))
                / t.m_eff_kg
        };
        assert!((a(&one) - a(&two)).abs() < 1e-12);
        // 定員乗車（30.8t）では性能曲線どおりの加速度
        let rated = TrainDyn::from_types(&[(emu4(), emu4().pax_load_t(1.0))]);
        let want = match &emu4().traction {
            Some(Traction::Accel(c)) => c.at(40.0),
            _ => unreachable!(),
        };
        assert!((a(&rated) * 3.6 - want).abs() < 1e-9);
        // 満員（250%）では下がる（VEH-016）
        let crush = TrainDyn::from_types(&[(emu4(), emu4().pax_load_t(2.5))]);
        assert!(a(&crush) * 3.6 < want - 0.2);
    }

    #[test]
    fn compat_union_and_dead_sections() {
        let mut ac = loco();
        ac.power = vec![Electrification::DC1500, Electrification::AC20K_50];
        ac.dead_sections = vec![DeadSection::DcAc];
        let t = TrainDyn::from_types(&[(ac, 0.0), (wagon(), 0.0)]);
        let c = t.compat();
        assert_eq!(c.power, vec![Electrification::DC1500, Electrification::AC20K_50]);
        assert_eq!(c.dead_sections, vec![DeadSection::DcAc]);
        assert!(!c.self_powered);
        assert!(t.has_traction(Electrification::AC20K_50));
        assert!(!t.has_traction(Electrification::None));
        let s = t.summary();
        assert_eq!(s.cars, 2);
        assert_eq!(s.gauges, vec![1067]);
        assert!((s.start_force_kn - 330.0).abs() < 1e-9);
        // 交流専用の機関車でも起動引張力が正しく表示される
        let mut ac_only = loco();
        ac_only.power = vec![Electrification::AC20K_50];
        let s_ac = TrainDyn::from_types(&[(ac_only, 0.0)]).summary();
        assert!((s_ac.start_force_kn - 330.0).abs() < 1e-9);
    }
}
