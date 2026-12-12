//! 建設費モデル（03章 §11、T-114）。
//!
//! 建設費は**評価指標**（ルート候補・計画の比較、シナリオの予算）で、所持金は持たない（OI-04）。
//! 単価はゲーム内の架空の値で、単位は「建設費単位」（現実の金額を主張しない）。同じ入力からは必ず同じ値になる。
//!
//! ```text
//! 費用 = Σ 構造物の単価 × 延長 × 線数係数 ＋ 土工量 × 土工単価 ＋ 用地面積 × 用地単価
//!      ＋ 分岐器数 × 分岐器単価 ＋ 電化延長 × 電化単価
//! ```
//! 駅・信号設備の費用は駅（M3）・信号（M5）ができてから加える。
//!
//! trace: T-114

use crate::structure::{StructureKind, StructureSpan};
use crate::vertical::VerticalProfile;
use serde::{Deserialize, Serialize};

/// 単価表（設定で上書きできる）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnitCosts {
    /// 構造物ごとの線路 1km あたり（単線）：地平・盛土・切土・高架橋・トンネル・橋梁・取付け
    pub at_grade_per_km: f64,
    pub embankment_per_km: f64,
    pub cut_per_km: f64,
    pub viaduct_per_km: f64,
    pub tunnel_per_km: f64,
    pub bridge_per_km: f64,
    pub slope_per_km: f64,
    /// 線数係数：複線・複々線（単線を 1）
    pub double_factor: f64,
    pub quadruple_factor: f64,
    /// 土工 1m³ あたり
    pub earthwork_per_m3: f64,
    /// 用地 1m² あたり
    pub land_per_m2: f64,
    /// 分岐器 1組あたり
    pub switch_each: f64,
    /// 電化 1km あたり（線路1本）
    pub electrification_per_km: f64,
    /// 施工基面の幅（単線）[m] と、のり面の勾配（1:n の n）
    pub formation_width_m: f64,
    pub side_slope: f64,
    /// 用地の両側の余裕 [m]
    pub land_margin_m: f64,
}

impl Default for UnitCosts {
    fn default() -> Self {
        Self {
            at_grade_per_km: 10.0,
            embankment_per_km: 12.0,
            cut_per_km: 14.0,
            viaduct_per_km: 60.0,
            tunnel_per_km: 80.0,
            bridge_per_km: 70.0,
            slope_per_km: 25.0,
            double_factor: 1.7,
            quadruple_factor: 3.0,
            earthwork_per_m3: 0.0004,
            land_per_m2: 0.002,
            switch_each: 1.5,
            electrification_per_km: 3.0,
            formation_width_m: 6.0,
            side_slope: 1.5,
            land_margin_m: 3.0,
        }
    }
}

impl UnitCosts {
    fn per_km(&self, k: StructureKind) -> f64 {
        match k {
            StructureKind::AtGrade => self.at_grade_per_km,
            StructureKind::Embankment => self.embankment_per_km,
            StructureKind::Cut => self.cut_per_km,
            StructureKind::Viaduct => self.viaduct_per_km,
            StructureKind::Tunnel => self.tunnel_per_km,
            StructureKind::Bridge => self.bridge_per_km,
            StructureKind::Slope => self.slope_per_km,
        }
    }
    fn track_factor(&self, n: u8) -> f64 {
        match n {
            0 | 1 => 1.0,
            2 | 3 => self.double_factor,
            _ => self.quadruple_factor,
        }
    }
}

/// 建設費の計算の入力。
#[derive(Debug, Clone, PartialEq)]
pub struct CostInput<'a> {
    pub structures: &'a [StructureSpan],
    /// 土工量・用地の計算に使う（地表がない所は土工なし）
    pub profile: Option<&'a VerticalProfile>,
    pub track_count: u8,
    pub track_spacing_m: f64,
    pub electrified: bool,
    pub switches: usize,
}

/// 費用の内訳の1行。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CostItem {
    pub key: &'static str,
    pub label: &'static str,
    pub quantity: f64,
    pub unit: &'static str,
    pub amount: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CostBreakdown {
    pub items: Vec<CostItem>,
    pub total: f64,
    /// 土工量 [m³]（比較表用）
    pub earthwork_m3: f64,
}

/// 土工の断面積 [m²]：施工基面の幅 B、高さ（深さ）h、のり勾配 1:n で `B·|h| + n·h²`
fn earth_area(b: f64, h: f64, n: f64) -> f64 {
    b * h.abs() + n * h * h
}

/// 建設費を計算する。
pub fn estimate(input: &CostInput<'_>, u: &UnitCosts) -> CostBreakdown {
    use StructureKind::*;
    let factor = u.track_factor(input.track_count);
    let width = u.formation_width_m + input.track_spacing_m * (input.track_count.max(1) as f64 - 1.0);
    let order = [AtGrade, Embankment, Cut, Slope, Viaduct, Bridge, Tunnel];
    let mut items = Vec::new();
    let mut total_len = 0.0;
    for k in order {
        let len: f64 = input
            .structures
            .iter()
            .filter(|s| s.kind == k)
            .map(|s| s.len())
            .sum();
        total_len += len;
        if len <= 0.0 {
            continue;
        }
        let km = len / 1000.0;
        items.push(CostItem {
            key: match k {
                AtGrade => "at_grade",
                Embankment => "embankment",
                Cut => "cut",
                Slope => "slope",
                Viaduct => "viaduct",
                Bridge => "bridge",
                Tunnel => "tunnel",
            },
            label: k.label_ja(),
            quantity: km,
            unit: "km",
            amount: km * u.per_km(k) * factor,
        });
    }
    // 土工量と用地：地上の区間（地平・盛土・切土・取付け）は高低差から、高架橋は幅だけの用地
    let mut earth = 0.0;
    let mut land = 0.0;
    if let Some(p) = input.profile {
        for s in input.structures {
            let surface = matches!(s.kind, AtGrade | Embankment | Cut | Slope);
            if !(surface || s.kind == Viaduct) {
                continue;
            }
            let n = ((s.len() / 10.0).ceil() as usize).max(1);
            let ds = s.len() / n as f64;
            for i in 0..n {
                let mid = s.from_m + (i as f64 + 0.5) * ds;
                if s.kind == Viaduct {
                    land += (width + 2.0 * u.land_margin_m) * ds;
                    continue;
                }
                let h = match (p.z_at(mid), p.ground_at(mid)) {
                    (Some(zr), Some(zg)) => zr - zg,
                    _ => 0.0,
                };
                earth += earth_area(width, h, u.side_slope) * ds;
                land += (width + 2.0 * u.side_slope * h.abs() + 2.0 * u.land_margin_m) * ds;
            }
        }
    }
    if earth > 0.0 {
        items.push(CostItem {
            key: "earthwork",
            label: "土工",
            quantity: earth,
            unit: "m³",
            amount: earth * u.earthwork_per_m3,
        });
    }
    if land > 0.0 {
        items.push(CostItem {
            key: "land",
            label: "用地",
            quantity: land,
            unit: "m²",
            amount: land * u.land_per_m2,
        });
    }
    if input.switches > 0 {
        let n = input.switches as f64;
        items.push(CostItem {
            key: "switch",
            label: "分岐器",
            quantity: n,
            unit: "組",
            amount: n * u.switch_each,
        });
    }
    if input.electrified && total_len > 0.0 {
        let km = total_len / 1000.0 * input.track_count.max(1) as f64;
        items.push(CostItem {
            key: "electrification",
            label: "電化",
            quantity: km,
            unit: "km",
            amount: km * u.electrification_per_km,
        });
    }
    let total = items.iter().map(|i| i.amount).sum();
    CostBreakdown {
        items,
        total,
        earthwork_m3: earth,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vertical::{GroundSample, VerticalIp};
    use StructureKind::*;

    fn span(kind: StructureKind, f: f64, t: f64) -> StructureSpan {
        StructureSpan {
            kind,
            from_m: f,
            to_m: t,
            manual: false,
        }
    }

    fn input<'a>(st: &'a [StructureSpan], p: Option<&'a VerticalProfile>, n: u8) -> CostInput<'a> {
        CostInput {
            structures: st,
            profile: p,
            track_count: n,
            track_spacing_m: 4.0,
            electrified: true,
            switches: 2,
        }
    }

    #[test]
    fn breakdown_by_structure() {
        let u = UnitCosts::default();
        let st = [
            span(AtGrade, 0.0, 1000.0),
            span(Tunnel, 1000.0, 1500.0),
            span(Bridge, 1500.0, 1700.0),
        ];
        let c = estimate(&input(&st, None, 1), &u);
        let amount = |k: &str| {
            c.items
                .iter()
                .find(|i| i.key == k)
                .map(|i| i.amount)
                .unwrap_or(0.0)
        };
        assert!((amount("at_grade") - 10.0).abs() < 1e-9);
        assert!((amount("tunnel") - 40.0).abs() < 1e-9);
        assert!((amount("bridge") - 14.0).abs() < 1e-9);
        assert!((amount("switch") - 3.0).abs() < 1e-9);
        assert!((amount("electrification") - 1.7 * 3.0).abs() < 1e-9);
        assert!((c.total - (10.0 + 40.0 + 14.0 + 3.0 + 5.1)).abs() < 1e-9);
        // 複線は構造物に線数係数、電化は線路の本数分
        let d = estimate(&input(&st, None, 2), &u);
        let amount2 = |k: &str| {
            d.items
                .iter()
                .find(|i| i.key == k)
                .map(|i| i.amount)
                .unwrap_or(0.0)
        };
        assert!((amount2("tunnel") - 40.0 * 1.7).abs() < 1e-9);
        assert!((amount2("electrification") - 2.0 * 1.7 * 3.0).abs() < 1e-9);
    }

    #[test]
    fn earthwork_from_heights() {
        // 地表 0m、計画高 4m で 100m の盛土：断面積 6·4 + 1.5·16 = 48m² → 4,800m³
        let p = VerticalProfile {
            ground: vec![
                GroundSample {
                    s_m: 0.0,
                    z_m: Some(0.0),
                },
                GroundSample {
                    s_m: 100.0,
                    z_m: Some(0.0),
                },
            ],
            vips: vec![
                VerticalIp {
                    s_m: 0.0,
                    z_m: 4.0,
                    rv_m: None,
                    locked: false,
                },
                VerticalIp {
                    s_m: 100.0,
                    z_m: 4.0,
                    rv_m: None,
                    locked: false,
                },
            ],
        };
        let st = [span(Embankment, 0.0, 100.0)];
        let c = estimate(
            &CostInput {
                switches: 0,
                electrified: false,
                ..input(&st, Some(&p), 1)
            },
            &UnitCosts::default(),
        );
        assert!((c.earthwork_m3 - 4800.0).abs() < 1e-6, "{}", c.earthwork_m3);
        // 用地：幅 6 + 2·1.5·4 + 2·3 = 24m × 100m
        let land = c
            .items
            .iter()
            .find(|i| i.key == "land")
            .map(|i| i.quantity)
            .unwrap_or(0.0);
        assert!((land - 2400.0).abs() < 1e-6);
        // 同じ入力なら同じ値（再現性）
        let c2 = estimate(
            &CostInput {
                switches: 0,
                electrified: false,
                ..input(&st, Some(&p), 1)
            },
            &UnitCosts::default(),
        );
        assert_eq!(c, c2);
        // 単価表は保存して読み直せる
        let j = serde_json::to_string(&UnitCosts::default()).unwrap_or_default();
        assert_eq!(
            serde_json::from_str::<UnitCosts>(&j).ok(),
            Some(UnitCosts::default())
        );
    }
}
