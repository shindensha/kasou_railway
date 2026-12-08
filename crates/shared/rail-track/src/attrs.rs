//! 線路の属性（03章 §9、T-115）：軌間・電化方式・線種・最高速度・デッドセクション。
//!
//! 車両側は [`VehicleCompat`]（対応軌間・対応電源）を持ち、[`TrackAttrs::admits`] で進入できるかを判定する。
//! 経路探索（[`crate::TrackGraph::route_for`]）は進入できない線路を除外する。
//!
//! trace: T-115

use serde::{Deserialize, Serialize};

/// 軌間 [mm]。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Gauge {
    /// 762mm（特殊狭軌）
    G762,
    /// 1067mm（狭軌）
    G1067,
    /// 1435mm（標準軌）
    G1435,
}

impl Gauge {
    pub const fn mm(self) -> u16 {
        match self {
            Gauge::G762 => 762,
            Gauge::G1067 => 1067,
            Gauge::G1435 => 1435,
        }
    }
    const fn bit(self) -> u8 {
        match self {
            Gauge::G762 => 1,
            Gauge::G1067 => 2,
            Gauge::G1435 => 4,
        }
    }
    pub const ALL: [Gauge; 3] = [Gauge::G762, Gauge::G1067, Gauge::G1435];
}

/// 軌間の集合。2つ以上なら三線軌条（デュアルゲージ、TRK-023）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GaugeSet(u8);

impl GaugeSet {
    pub const NARROW: GaugeSet = GaugeSet::one(Gauge::G1067);
    pub const STANDARD: GaugeSet = GaugeSet::one(Gauge::G1435);
    /// 1067mm と 1435mm の三線軌条
    pub const DUAL_1067_1435: GaugeSet = GaugeSet(Gauge::G1067.bit() | Gauge::G1435.bit());

    pub const fn one(g: Gauge) -> Self {
        GaugeSet(g.bit())
    }
    pub fn of(gs: &[Gauge]) -> Self {
        GaugeSet(gs.iter().fold(0, |b, g| b | g.bit()))
    }
    pub fn contains(self, g: Gauge) -> bool {
        self.0 & g.bit() != 0
    }
    pub fn intersects(self, other: GaugeSet) -> bool {
        self.0 & other.0 != 0
    }
    pub fn is_empty(self) -> bool {
        self.0 & 7 == 0
    }
    pub fn is_dual(self) -> bool {
        (self.0 & 7).count_ones() >= 2
    }
    pub fn iter(self) -> impl Iterator<Item = Gauge> {
        Gauge::ALL.into_iter().filter(move |g| self.contains(*g))
    }
}

/// 交流の周波数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum AcHz {
    Hz50,
    Hz60,
}

/// 電化方式（TRK-020）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Electrification {
    /// 非電化
    None,
    /// 直流 [V]（1500・750・600 など）
    Dc { volt: u16 },
    /// 交流 [V]・周波数
    Ac { volt: u32, hz: AcHz },
}

impl Electrification {
    pub const DC1500: Electrification = Electrification::Dc { volt: 1500 };
    pub const AC20K_50: Electrification = Electrification::Ac {
        volt: 20_000,
        hz: AcHz::Hz50,
    };
    pub const AC20K_60: Electrification = Electrification::Ac {
        volt: 20_000,
        hz: AcHz::Hz60,
    };

    pub fn is_electrified(self) -> bool {
        !matches!(self, Electrification::None)
    }
}

/// 線種。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum TrackClass {
    /// 本線
    Main,
    /// 副本線
    SubMain,
    /// 側線（入換・留置）
    Siding,
    /// 車両基地
    Depot,
}

/// デッドセクションの種類（TRK-024）。区間内は惰行で通過する（力行禁止は走行計算で扱う）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum DeadSection {
    /// 交直の切替
    DcAc,
    /// 交流の周波数の切替（50Hz/60Hz）
    AcFrequency,
    /// 交流の異相区分（同じ周波数で変電所の境界）
    AcPhase,
}

/// 線路の属性。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackAttrs {
    pub gauges: GaugeSet,
    pub electrification: Electrification,
    pub track_class: TrackClass,
    /// 最高速度の上書き [km/h]
    pub max_speed_kmh: Option<u16>,
    pub dead_section: Option<DeadSection>,
}

impl Default for TrackAttrs {
    /// 既定は 1067mm・直流1500V・本線（日本の在来線の標準）。
    fn default() -> Self {
        Self {
            gauges: GaugeSet::NARROW,
            electrification: Electrification::DC1500,
            track_class: TrackClass::Main,
            max_speed_kmh: None,
            dead_section: None,
        }
    }
}

/// 車両（列車の編成全体）の、線路への適合条件（ROS-010）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VehicleCompat {
    /// 走れる軌間
    pub gauges: GaugeSet,
    /// 架線なしで走れる（ディーゼル機関車・気動車。電気機関車にけん引される貨車だけの編成は対象外）
    pub self_powered: bool,
    /// 走れる電化方式（電気車）
    pub power: Vec<Electrification>,
    /// 通過できるデッドセクション
    pub dead_sections: Vec<DeadSection>,
}

impl VehicleCompat {
    /// 1067mm のディーゼル機関車（電化方式・デッドセクションを問わない）
    pub fn diesel_narrow() -> Self {
        Self {
            gauges: GaugeSet::NARROW,
            self_powered: true,
            power: vec![],
            dead_sections: vec![],
        }
    }
    /// 1067mm の直流1500V 電気機関車
    pub fn dc_electric_narrow() -> Self {
        Self {
            gauges: GaugeSet::NARROW,
            self_powered: false,
            power: vec![Electrification::DC1500],
            dead_sections: vec![],
        }
    }
}

/// 進入できない理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Incompat {
    Gauge,
    Power,
    DeadSection,
}

impl Incompat {
    pub fn message_ja(self) -> &'static str {
        match self {
            Incompat::Gauge => "軌間が合いません",
            Incompat::Power => "電化方式に対応していません",
            Incompat::DeadSection => "デッドセクションを通過できません",
        }
    }
}

impl TrackAttrs {
    /// 車両がこの線路に進入できるか。できなければ最初の理由を返す。
    pub fn check(&self, v: &VehicleCompat) -> Result<(), Incompat> {
        if !self.gauges.intersects(v.gauges) {
            return Err(Incompat::Gauge);
        }
        if !v.self_powered
            && !(self.electrification.is_electrified() && v.power.contains(&self.electrification))
        {
            return Err(Incompat::Power);
        }
        if let Some(d) = self.dead_section {
            if !v.self_powered && !v.dead_sections.contains(&d) {
                return Err(Incompat::DeadSection);
            }
        }
        Ok(())
    }

    pub fn admits(&self, v: &VehicleCompat) -> bool {
        self.check(v).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gauge_sets() {
        let d = GaugeSet::DUAL_1067_1435;
        assert!(
            d.is_dual() && d.contains(Gauge::G1067) && d.contains(Gauge::G1435) && !d.contains(Gauge::G762)
        );
        assert_eq!(d.iter().map(Gauge::mm).collect::<Vec<_>>(), vec![1067, 1435]);
        assert!(GaugeSet::NARROW.intersects(d) && !GaugeSet::NARROW.intersects(GaugeSet::STANDARD));
        assert!(GaugeSet::of(&[]).is_empty());
    }

    #[test]
    fn admission() {
        let dc = TrackAttrs::default();
        let ac = TrackAttrs {
            electrification: Electrification::AC20K_50,
            ..TrackAttrs::default()
        };
        let none = TrackAttrs {
            electrification: Electrification::None,
            ..TrackAttrs::default()
        };
        let std = TrackAttrs {
            gauges: GaugeSet::STANDARD,
            ..TrackAttrs::default()
        };
        let dual = TrackAttrs {
            gauges: GaugeSet::DUAL_1067_1435,
            ..TrackAttrs::default()
        };
        let dead = TrackAttrs {
            dead_section: Some(DeadSection::DcAc),
            ..ac.clone()
        };

        let el = VehicleCompat::dc_electric_narrow();
        assert_eq!(dc.check(&el), Ok(()));
        assert_eq!(ac.check(&el), Err(Incompat::Power));
        assert_eq!(none.check(&el), Err(Incompat::Power));
        assert_eq!(std.check(&el), Err(Incompat::Gauge));
        assert!(dual.admits(&el), "三線軌条は 1067mm の車両も通れる");

        let dsl = VehicleCompat::diesel_narrow();
        assert!(none.admits(&dsl) && ac.admits(&dsl) && dead.admits(&dsl));
        assert_eq!(std.check(&dsl), Err(Incompat::Gauge));

        // 交直両用の電気機関車（例：EH500 相当）
        let dual_sys = VehicleCompat {
            power: vec![Electrification::DC1500, Electrification::AC20K_50],
            dead_sections: vec![DeadSection::DcAc],
            ..VehicleCompat::dc_electric_narrow()
        };
        assert!(dead.admits(&dual_sys) && ac.admits(&dual_sys));
        let ac_only = VehicleCompat {
            power: vec![Electrification::AC20K_50],
            ..VehicleCompat::dc_electric_narrow()
        };
        assert_eq!(dead.check(&ac_only), Err(Incompat::DeadSection));
    }
}
