//! 倉庫・消費地の入出庫モデル（F04 §5、FT-204）。
//!
//! - 倉庫：扱う品目を保管能力まで受け入れ、先入れ先出しで出庫する。入庫から出庫までの日数（保管日数）を
//!   重さで平均して記録する（FIND-006）
//! - 消費地・消費する拠点：1日の消費量（人口×原単位、または能力×比率）を在庫から消費し、
//!   目標の在庫日数に足りない分を注文として出す（FIND-009）。消費地は廃棄物などを発生させる
//!
//! trace: FT-204

use crate::calendar::Day;
use crate::catalog::{to_ppm, Recipe, SiteKind, PPM};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

// ---------------------------------------------------------------- 倉庫

/// 倉庫の状態。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct WarehouseState {
    /// 品目ごとの在庫（入庫日と量、古い順）
    pub lots: BTreeMap<String, VecDeque<(Day, i64)>>,
    /// 累計の入庫 [kg]
    pub total_in_kg: i64,
    /// 累計の出庫 [kg]
    pub total_out_kg: i64,
    /// 出庫した量×保管日数の累計 [kg・日]
    pub out_kg_days: i64,
}

impl WarehouseState {
    pub fn stored_kg(&self) -> i64 {
        self.lots.values().flatten().map(|(_, q)| q).sum()
    }

    pub fn stock_of(&self, product: &str) -> i64 {
        self.lots
            .get(product)
            .map_or(0, |l| l.iter().map(|(_, q)| q).sum())
    }

    /// 入庫する。扱わない品目は受け取らず、保管能力を超える分も受け取らない。受け取った量を返す。
    pub fn receive(&mut self, day: Day, stores: &[String], capacity_kg: i64, product: &str, kg: i64) -> i64 {
        if !stores.iter().any(|s| s == product) {
            return 0;
        }
        let take = kg.clamp(0, (capacity_kg - self.stored_kg()).max(0));
        if take > 0 {
            let l = self.lots.entry(product.to_string()).or_default();
            match l.back_mut() {
                Some((d, q)) if *d == day => *q += take,
                _ => l.push_back((day, take)),
            }
            self.total_in_kg += take;
        }
        take
    }

    /// 出庫する（先入れ先出し）。出庫した量を返す。
    pub fn ship(&mut self, day: Day, product: &str, kg: i64) -> i64 {
        let Some(l) = self.lots.get_mut(product) else {
            return 0;
        };
        let mut left = kg.max(0);
        let mut out = 0;
        while left > 0 {
            let Some((d, q)) = l.front_mut() else { break };
            let take = left.min(*q);
            *q -= take;
            left -= take;
            out += take;
            self.out_kg_days += take * (day - *d).max(0);
            if *q == 0 {
                l.pop_front();
            }
        }
        if l.is_empty() {
            self.lots.remove(product);
        }
        self.total_out_kg += out;
        out
    }

    /// 出庫した貨物の平均の保管日数（重さの平均）。出庫がなければ None。
    pub fn avg_storage_days(&self) -> Option<f64> {
        (self.total_out_kg > 0).then(|| self.out_kg_days as f64 / self.total_out_kg as f64)
    }

    /// 今 `day` に在庫している貨物の最も古い入庫からの日数。
    pub fn oldest_age_days(&self, day: Day) -> Option<i64> {
        self.lots
            .values()
            .filter_map(|l| l.front())
            .map(|(d, _)| (day - d).max(0))
            .max()
    }
}

// ---------------------------------------------------------------- 消費地・消費する拠点

/// 消費の仕様（種類と規模から決まる）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConsumerSpec {
    /// 品目ごとの1日の消費量 [kg]（係数を掛ける前）
    pub demand: BTreeMap<String, i64>,
    /// 品目ごとの1日の発生量 [kg]（消費地の廃棄物など）
    pub generation: BTreeMap<String, i64>,
    /// 目標の在庫日数（注文の基準）
    pub target_days: u32,
    /// 発生した品目の在庫の上限（日数）
    pub output_stock_days: u32,
}

impl ConsumerSpec {
    /// 消費地（人口から）。
    pub fn for_city(r: &Recipe, population: u32) -> Option<Self> {
        if r.kind != SiteKind::City {
            return None;
        }
        let per = |m: &BTreeMap<String, f64>| {
            m.iter()
                .map(|(k, v)| (k.clone(), (f64::from(population) * v).round() as i64))
                .collect()
        };
        Some(Self {
            demand: per(&r.per_capita_kg_day),
            generation: per(&r.per_capita_out_kg_day),
            target_days: r.input_stock_days.max(1),
            output_stock_days: r.output_stock_days,
        })
    }

    /// 消費する拠点（発電所など、能力×比率）。
    pub fn for_consumer(r: &Recipe, capacity_kg: i64) -> Option<Self> {
        if r.kind != SiteKind::Consumer {
            return None;
        }
        Some(Self {
            demand: r
                .inputs
                .iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        (i128::from(capacity_kg) * i128::from(to_ppm(*v)) / i128::from(PPM)) as i64,
                    )
                })
                .collect(),
            generation: BTreeMap::new(),
            target_days: r.input_stock_days.max(1),
            output_stock_days: 0,
        })
    }

    /// 品目 `p` の目標の在庫 [kg]。
    pub fn target_kg(&self, p: &str) -> i64 {
        self.demand.get(p).copied().unwrap_or(0) * i64::from(self.target_days)
    }
}

/// 消費地・消費する拠点の状態。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ConsumerState {
    /// 届いた品目の在庫 [kg]
    pub stock: BTreeMap<String, i64>,
    /// 発生した品目の在庫（出荷を待つ）[kg]
    pub out_stock: BTreeMap<String, i64>,
    /// 累計の消費 [kg]
    pub consumed_kg: BTreeMap<String, i64>,
    /// 累計の不足（欲しかったのに在庫がなかった量）[kg]
    pub shortage_kg: BTreeMap<String, i64>,
}

/// 消費地の1日の結果。
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct ConsumeReport {
    pub day: Day,
    /// 品目ごとの (欲しかった量, 消費した量)
    pub consumed: BTreeMap<String, (i64, i64)>,
    /// 品目ごとの発生量
    pub generated: BTreeMap<String, i64>,
}

impl ConsumerState {
    /// 受け入れる（目標の在庫の2倍まで）。受け取った量を返す。
    pub fn receive(&mut self, spec: &ConsumerSpec, product: &str, kg: i64) -> i64 {
        let limit = spec.target_kg(product) * 2;
        let have = self.stock.get(product).copied().unwrap_or(0);
        let take = kg.clamp(0, (limit - have).max(0));
        if take > 0 {
            *self.stock.entry(product.to_string()).or_default() += take;
        }
        take
    }

    /// 1日の消費と発生。`factor(品目)` は季節・曜日の係数。
    pub fn daily_step(
        &mut self,
        spec: &ConsumerSpec,
        day: Day,
        factor: impl Fn(&str) -> f64,
    ) -> ConsumeReport {
        let mut rep = ConsumeReport {
            day,
            ..Default::default()
        };
        for (p, base) in &spec.demand {
            let want = ((*base as f64) * factor(p).max(0.0)).round() as i64;
            let s = self.stock.entry(p.clone()).or_default();
            let used = want.min(*s);
            *s -= used;
            *self.consumed_kg.entry(p.clone()).or_default() += used;
            if want > used {
                *self.shortage_kg.entry(p.clone()).or_default() += want - used;
            }
            rep.consumed.insert(p.clone(), (want, used));
        }
        for (p, base) in &spec.generation {
            let make = ((*base as f64) * factor(p).max(0.0)).round() as i64;
            let limit = base * i64::from(spec.output_stock_days);
            let s = self.out_stock.entry(p.clone()).or_default();
            let add = make.min((limit - *s).max(0));
            *s += add;
            rep.generated.insert(p.clone(), add);
        }
        rep
    }

    /// 発生した品目を出荷する。出荷した量を返す。
    pub fn ship(&mut self, product: &str, kg: i64) -> i64 {
        let Some(s) = self.out_stock.get_mut(product) else {
            return 0;
        };
        let take = kg.clamp(0, *s);
        *s -= take;
        take
    }

    /// 注文する量：目標の在庫 −（在庫＋輸送中）、0 未満は 0（F04 §6.2 の必要量）。
    pub fn order_need(&self, spec: &ConsumerSpec, product: &str, in_transit_kg: i64) -> i64 {
        let have = self.stock.get(product).copied().unwrap_or(0);
        (spec.target_kg(product) - have - in_transit_kg).max(0)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::catalog::Catalog;

    const T: i64 = 1000;

    /// 倉庫の計算例（M4.md に載せる表）：保管能力 5,000 t
    #[test]
    fn warehouse_in_out_and_storage_days() {
        let c = Catalog::builtin().unwrap();
        let r = &c.recipes["warehouse"];
        let cap = r.storage_kg(5_000.0, 1);
        assert_eq!(cap, 5_000 * T);
        let st = &r.stores;
        let mut w = WarehouseState::default();
        // 0日目：紙 2,000t 入庫
        assert_eq!(w.receive(0, st, cap, "paper", 2_000 * T), 2_000 * T);
        // 1日目：食料 1,500t 入庫、セメントは扱わない
        assert_eq!(w.receive(1, st, cap, "food", 1_500 * T), 1_500 * T);
        assert_eq!(w.receive(1, st, cap, "cement", 100 * T), 0);
        // 2日目：紙 2,000t 入庫 → 空きは 1,500t だけ
        assert_eq!(w.receive(2, st, cap, "paper", 2_000 * T), 1_500 * T);
        assert_eq!(w.stored_kg(), 5_000 * T);
        // 3日目：紙 2,500t 出庫（0日目の 2,000t は3日、2日目の 500t は1日）
        assert_eq!(w.ship(3, "paper", 2_500 * T), 2_500 * T);
        // 5日目：食料 1,500t 出庫（4日）、紙 2,000t 出庫 → 残りの 1,000t（3日）だけ
        assert_eq!(w.ship(5, "food", 1_500 * T), 1_500 * T);
        assert_eq!(w.ship(5, "paper", 2_000 * T), 1_000 * T);
        assert_eq!(w.stored_kg(), 0);
        assert_eq!(w.total_in_kg, 5_000 * T);
        assert_eq!(w.total_out_kg, 5_000 * T);
        // 保管日数：(2000×3 + 500×1 + 1500×4 + 1000×3) / 5000 = 15,500 / 5,000 = 3.1 日
        assert_eq!(w.out_kg_days, 15_500 * T);
        assert!((w.avg_storage_days().unwrap() - 3.1).abs() < 1e-12);
        assert_eq!(w.ship(6, "paper", 1), 0);
        assert!(w.lots.is_empty());
        // 古い在庫の日数
        w.receive(10, st, cap, "paper", 10 * T);
        w.receive(12, st, cap, "food", 10 * T);
        assert_eq!(w.oldest_age_days(15), Some(5));
    }

    /// 消費地の計算例：人口 10万人、目標の在庫 7 日分
    #[test]
    fn city_consumes_orders_and_generates() {
        let c = Catalog::builtin().unwrap();
        let spec = ConsumerSpec::for_city(&c.recipes["city"], 100_000).unwrap();
        // 日用品 1.0 kg/人/日 → 100t/日、目標 700t
        assert_eq!(spec.demand["consumer"], 100 * T);
        assert_eq!(spec.target_kg("consumer"), 700 * T);
        assert_eq!(spec.generation["waste"], 80 * T);
        let mut s = ConsumerState::default();
        assert_eq!(s.order_need(&spec, "consumer", 0), 700 * T);
        assert_eq!(s.receive(&spec, "consumer", 250 * T), 250 * T);
        assert_eq!(s.order_need(&spec, "consumer", 300 * T), 150 * T);
        // 1日目：100t 消費（係数 1.0）
        let r = s.daily_step(&spec, 0, |_| 1.0);
        assert_eq!(r.consumed["consumer"], (100 * T, 100 * T));
        // 2日目：年末（日用品 1.3 × 都市の連休 1.2 ＝ 1.56）→ 156t 欲しいが在庫 150t
        let r = s.daily_step(&spec, 1, |p| if p == "consumer" { 1.56 } else { 1.0 });
        assert_eq!(r.consumed["consumer"], (156 * T, 150 * T));
        assert_eq!(s.shortage_kg["consumer"], 6 * T);
        assert_eq!(s.consumed_kg["consumer"], 250 * T);
        // 届いていない品目はすべて不足
        assert_eq!(s.shortage_kg["petroleum"], 600 * T);
        // 廃棄物は 80t/日 発生し、7 日分（560t）でいっぱい
        for d in 2..10 {
            s.daily_step(&spec, d, |_| 1.0);
        }
        assert_eq!(s.out_stock["waste"], 560 * T);
        assert_eq!(s.ship("waste", 100 * T), 100 * T);
        assert_eq!(s.out_stock["waste"], 460 * T);
        // 受け入れは目標の2倍まで
        assert_eq!(s.receive(&spec, "paper", 10_000 * T), 700 * T);
    }

    #[test]
    fn power_plant_demand_from_capacity() {
        let c = Catalog::builtin().unwrap();
        let r = &c.recipes["power_plant"];
        let cap = r.capacity_kg_day(1_000_000.0, 1.0);
        let spec = ConsumerSpec::for_consumer(r, cap).unwrap();
        assert_eq!(spec.demand["coal"], 6_000 * T);
        assert_eq!(spec.target_kg("coal"), 120_000 * T);
        assert!(ConsumerSpec::for_city(r, 10).is_none());
        assert!(ConsumerSpec::for_consumer(&c.recipes["city"], 10).is_none());
        let mut s = ConsumerState::default();
        s.receive(&spec, "coal", 10_000 * T);
        s.daily_step(&spec, 0, |_| 1.1);
        assert_eq!(s.stock["coal"], 3_400 * T);
    }
}
