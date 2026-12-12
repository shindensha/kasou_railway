//! 車両個体と編成（05章 §1.2、VEH-013〜015、T-307。CR-01、FT-002）。
//!
//! 編成は「車両個体の順序付きリスト」：`slots[0]` が進行方向の先頭。各要素は個体・向き・積載を持つ。
//! 電車の固定編成（4両で1個体）も、機関車・貨車（1両で1個体）も同じ形で扱う。
//!
//! 操作はどれも新しい編成を返す（元は変えない）：
//! - 連結 [`Consist::coupled`]（前に・後ろに）、解結 [`Consist::split_at`]
//! - 向きの反転 [`Consist::turned`]（折返し・機回しの前提）
//! - 並べ替え [`Consist::moved`]（貨車の連結順序、FWAG-004）
//!
//! trace: T-307, FT-002

use crate::vehicle::VehicleType;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// 車両形式の ID（保存データの行 ID）。
pub type TypeId = i64;
/// 車両個体の ID。
pub type InstanceId = i64;

/// 車両個体（VEH-014）：「101F」「タキA 1001」など。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnitInstance {
    pub id: InstanceId,
    /// 番号（編成番号・車番）
    pub code: String,
    pub type_id: TypeId,
    /// 走行距離 [km]
    pub odometer_km: f64,
}

/// 編成の1要素。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Slot {
    pub unit: InstanceId,
    /// 形式の定義と逆向きに連結されている（電車の向き・機関車の運転台の向き）
    pub reversed: bool,
    /// 積載重量 [t]（乗客・貨物）
    pub load_t: f64,
}

impl Slot {
    pub fn new(unit: InstanceId) -> Self {
        Self {
            unit,
            reversed: false,
            load_t: 0.0,
        }
    }
}

/// 編成。`slots[0]` が先頭。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Consist {
    pub slots: Vec<Slot>,
}

/// 形式と個体の参照（計算に渡す）。
#[derive(Debug, Clone, Copy)]
pub struct Stock<'a> {
    pub types: &'a BTreeMap<TypeId, VehicleType>,
    pub units: &'a BTreeMap<InstanceId, UnitInstance>,
}

impl<'a> Stock<'a> {
    pub fn type_of(&self, unit: InstanceId) -> Option<&'a VehicleType> {
        self.types.get(&self.units.get(&unit)?.type_id)
    }
}

/// 編成の誤り。
#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize)]
pub enum ConsistIssue {
    #[error("編成に車両がありません")]
    Empty,
    #[error("{position} 両目の車両（ID {unit}）がありません")]
    UnknownUnit { position: usize, unit: InstanceId },
    #[error("車両 {code} が編成に2回入っています")]
    Duplicate { code: String },
    #[error("{position} 両目と {next} 両目は連結器が合いません（{a} と {b}）", next = position + 1)]
    Coupler { position: usize, a: String, b: String },
    #[error("{position} 両目（{code}）の積載 {load_t} t が上限 {limit_t} t を超えています")]
    Overload {
        position: usize,
        code: String,
        load_t: f64,
        limit_t: f64,
    },
    #[error("{position} 両目（{code}）の積載が正しくありません")]
    BadLoad { position: usize, code: String },
    #[error("動力車がありません（機関車・電車・気動車を1両以上入れてください）")]
    NoPower,
}

impl Consist {
    pub fn of(units: &[InstanceId]) -> Self {
        Self {
            slots: units.iter().map(|&u| Slot::new(u)).collect(),
        }
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }
    pub fn units(&self) -> Vec<InstanceId> {
        self.slots.iter().map(|s| s.unit).collect()
    }

    /// `other` を連結した編成（`at_front` なら前に、そうでなければ後ろに）。
    pub fn coupled(&self, other: &Consist, at_front: bool) -> Consist {
        let slots = if at_front {
            other.slots.iter().chain(&self.slots).copied().collect()
        } else {
            self.slots.iter().chain(&other.slots).copied().collect()
        };
        Consist { slots }
    }

    /// 先頭から `n` 個体目の後ろで切り離す（前・後）。`n` は 1〜len−1。
    pub fn split_at(&self, n: usize) -> Option<(Consist, Consist)> {
        if n == 0 || n >= self.slots.len() {
            return None;
        }
        let (a, b) = self.slots.split_at(n);
        Some((Consist { slots: a.to_vec() }, Consist { slots: b.to_vec() }))
    }

    /// 進行方向を反転した編成（並びが逆になり、各車両の向きも反転する）。
    pub fn turned(&self) -> Consist {
        Consist {
            slots: self
                .slots
                .iter()
                .rev()
                .map(|s| Slot {
                    reversed: !s.reversed,
                    ..*s
                })
                .collect(),
        }
    }

    /// `from` 番目の車両を `to` 番目へ移した編成（0 始まり）。範囲外なら None。
    pub fn moved(&self, from: usize, to: usize) -> Option<Consist> {
        if from >= self.slots.len() || to >= self.slots.len() {
            return None;
        }
        let mut slots = self.slots.clone();
        let s = slots.remove(from);
        slots.insert(to, s);
        Some(Consist { slots })
    }

    /// 編成の検証（空・未登録・重複・連結器・積載）。`need_power` なら動力車がないことも誤り。
    pub fn validate(&self, stock: &Stock<'_>, need_power: bool) -> Vec<ConsistIssue> {
        let mut out = Vec::new();
        if self.slots.is_empty() {
            out.push(ConsistIssue::Empty);
            return out;
        }
        let mut seen = BTreeSet::new();
        let mut prev: Option<&VehicleType> = None;
        let mut powered = false;
        for (i, s) in self.slots.iter().enumerate() {
            let position = i + 1;
            let (Some(u), Some(t)) = (stock.units.get(&s.unit), stock.type_of(s.unit)) else {
                out.push(ConsistIssue::UnknownUnit {
                    position,
                    unit: s.unit,
                });
                prev = None;
                continue;
            };
            if !seen.insert(s.unit) {
                out.push(ConsistIssue::Duplicate { code: u.code.clone() });
            }
            if let Some(p) = prev {
                if p.coupler != t.coupler {
                    out.push(ConsistIssue::Coupler {
                        position: i,
                        a: p.coupler.clone(),
                        b: t.coupler.clone(),
                    });
                }
            }
            if !s.load_t.is_finite() || s.load_t < 0.0 {
                out.push(ConsistIssue::BadLoad {
                    position,
                    code: u.code.clone(),
                });
            } else if s.load_t > t.payload_limit_t() + 1e-9 {
                out.push(ConsistIssue::Overload {
                    position,
                    code: u.code.clone(),
                    load_t: s.load_t,
                    limit_t: t.payload_limit_t(),
                });
            }
            powered |= t.traction.is_some();
            prev = Some(t);
        }
        if need_power && !powered && out.is_empty() {
            out.push(ConsistIssue::NoPower);
        }
        out
    }

    /// 編成の長さ [m]（VEH-008）。未登録の個体は数えない。
    pub fn length_m(&self, stock: &Stock<'_>) -> f64 {
        self.slots
            .iter()
            .filter_map(|s| stock.type_of(s.unit))
            .map(|t| t.length_m())
            .sum()
    }

    /// 両数（VEH-009）。
    pub fn cars(&self, stock: &Stock<'_>) -> u32 {
        self.slots
            .iter()
            .filter_map(|s| stock.type_of(s.unit))
            .map(|t| t.cars)
            .sum()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::vehicle::testing::emu4;
    use crate::vehicle::Category;

    fn stock() -> (BTreeMap<TypeId, VehicleType>, BTreeMap<InstanceId, UnitInstance>) {
        let mut types = BTreeMap::new();
        types.insert(1, emu4());
        let mut w = emu4();
        w.name = "貨車".into();
        w.category = Category::Wagon;
        w.cars = 1;
        w.car_length_m = 15.0;
        w.traction = None;
        w.power.clear();
        w.capacity = 0;
        w.max_payload_t = 40.0;
        w.coupler = "自連".into();
        types.insert(2, w);
        let mut units = BTreeMap::new();
        for (id, ty, code) in [(101, 1, "101F"), (102, 1, "102F")] {
            units.insert(
                id,
                UnitInstance {
                    id,
                    code: code.into(),
                    type_id: ty,
                    odometer_km: 0.0,
                },
            );
        }
        for i in 0..10 {
            let id = 1000 + i;
            units.insert(
                id,
                UnitInstance {
                    id,
                    code: format!("W{}", i + 1),
                    type_id: 2,
                    odometer_km: 0.0,
                },
            );
        }
        (types, units)
    }

    #[test]
    fn couple_split_turn() {
        let (types, units) = stock();
        let st = Stock {
            types: &types,
            units: &units,
        };
        let a = Consist::of(&[101]);
        let b = Consist::of(&[102]);
        let ab = a.coupled(&b, false);
        assert_eq!(ab.units(), vec![101, 102]);
        assert_eq!(a.coupled(&b, true).units(), vec![102, 101]);
        // 併結編成の長さ・両数（T-307）
        assert_eq!(ab.length_m(&st), 160.0);
        assert_eq!(ab.cars(&st), 8);
        assert!(ab.validate(&st, true).is_empty());
        let (x, y) = ab.split_at(1).unwrap();
        assert_eq!((x.units(), y.units()), (vec![101], vec![102]));
        assert!(ab.split_at(0).is_none() && ab.split_at(2).is_none());
        let t = ab.turned();
        assert_eq!(t.units(), vec![102, 101]);
        assert!(t.slots.iter().all(|s| s.reversed));
        assert_eq!(t.turned(), ab);
    }

    #[test]
    fn reorder_ten_wagons() {
        // FT-002 の受け入れ条件：貨車10両の並び替え
        let (types, units) = stock();
        let st = Stock {
            types: &types,
            units: &units,
        };
        let ids: Vec<_> = (1000..1010).collect();
        let mut c = Consist::of(&ids);
        for (i, s) in c.slots.iter_mut().enumerate() {
            s.load_t = i as f64; // 積載も一緒に動くことを確かめる
        }
        // 最後尾を先頭へ、先頭を最後尾へ
        let c2 = c.moved(9, 0).unwrap().moved(1, 9).unwrap();
        assert_eq!(
            c2.units(),
            vec![1009, 1001, 1002, 1003, 1004, 1005, 1006, 1007, 1008, 1000]
        );
        assert_eq!(c2.slots[0].load_t, 9.0);
        assert_eq!(c2.slots[9].load_t, 0.0);
        // 行先ごとに並べ替え（偶数番号を前に）：安定な並べ替えで個体はすべて残る
        let mut slots = c.slots.clone();
        slots.sort_by_key(|s| s.unit % 2);
        let sorted = Consist { slots };
        assert_eq!(
            sorted.units(),
            vec![1000, 1002, 1004, 1006, 1008, 1001, 1003, 1005, 1007, 1009]
        );
        let mut all = sorted.units();
        all.sort();
        assert_eq!(all, ids);
        assert_eq!(sorted.length_m(&st), 150.0);
        assert!(c.moved(10, 0).is_none());
        // 動力車のない貨車だけの編成は、走らせるときは誤り
        assert_eq!(sorted.validate(&st, true), vec![ConsistIssue::NoPower]);
        assert!(sorted.validate(&st, false).is_empty());
    }

    #[test]
    fn validation_errors() {
        let (types, units) = stock();
        let st = Stock {
            types: &types,
            units: &units,
        };
        assert_eq!(Consist::default().validate(&st, true), vec![ConsistIssue::Empty]);
        let mut c = Consist::of(&[101, 1000, 1000, 9]);
        c.slots[1].load_t = 50.0;
        let issues = c.validate(&st, true);
        assert!(matches!(issues[0], ConsistIssue::Coupler { position: 1, .. }));
        assert!(matches!(issues[1], ConsistIssue::Overload { position: 2, .. }));
        assert!(matches!(issues[2], ConsistIssue::Duplicate { .. }));
        assert!(matches!(
            issues[3],
            ConsistIssue::UnknownUnit { position: 4, unit: 9 }
        ));
        assert_eq!(
            issues[0].to_string(),
            "1 両目と 2 両目は連結器が合いません（通勤形 と 自連）"
        );
    }
}
