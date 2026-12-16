//! 生産エンジン（F04 §4、FT-203）：原料拠点と加工工場の1日の処理。
//!
//! - 原料拠点：入力なしで生産し、製品在庫の空きがなければ止まる（FIND-001、AC-F04-2）
//! - 加工工場：原料が届いてからリードタイムの後に出荷できる（FIND-002）。
//!   生産量は原料に応じ、能力で頭打ち（FIND-003）。製品在庫が満杯なら生産を減らす（FIND-007）
//!
//! 重さは kg の整数、比率は100万分率の整数で計算し、同じ入力から同じ結果になる（決定論）。
//!
//! trace: FT-203

use crate::calendar::Day;
use crate::catalog::{to_ppm, Ppm, Recipe, SiteKind, PPM};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

/// 生産の仕様（種類と規模から決まる、変わらない値）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProductionSpec {
    /// 1日の能力 [kg]（季節・イベントの係数を掛ける前）
    pub capacity_kg: i64,
    /// 製品1kgあたりの原料（100万分率、品目の ID 順）
    pub inputs: Vec<(String, Ppm)>,
    /// 製品の割合（100万分率、合計 1_000_000）
    pub outputs: Vec<(String, Ppm)>,
    pub lead_time_days: u32,
    pub input_stock_days: u32,
    pub output_stock_days: u32,
}

impl ProductionSpec {
    /// 原料拠点か加工工場の種類から作る。それ以外は None。
    pub fn from_recipe(r: &Recipe, capacity_kg: i64) -> Option<Self> {
        if !matches!(r.kind, SiteKind::Raw | SiteKind::Processor) {
            return None;
        }
        Some(Self {
            capacity_kg,
            inputs: r.inputs.iter().map(|(k, v)| (k.clone(), to_ppm(*v))).collect(),
            outputs: r.outputs.iter().map(|(k, v)| (k.clone(), to_ppm(*v))).collect(),
            lead_time_days: r.lead_time_days,
            input_stock_days: r.input_stock_days,
            output_stock_days: r.output_stock_days,
        })
    }

    pub fn is_raw(&self) -> bool {
        self.inputs.is_empty()
    }

    /// 製品在庫の上限 [kg]（能力×日数）。
    pub fn output_limit_kg(&self) -> i64 {
        self.capacity_kg * i64::from(self.output_stock_days)
    }

    /// 原料 `p` の在庫の上限 [kg]（能力×比率×日数）。原料でなければ 0。
    pub fn input_limit_kg(&self, p: &str) -> i64 {
        self.inputs.iter().find(|(k, _)| k == p).map_or(0, |(_, r)| {
            mul_ppm_floor(self.capacity_kg, *r) * i64::from(self.input_stock_days)
        })
    }
}

fn mul_ppm_floor(kg: i64, r: Ppm) -> i64 {
    (i128::from(kg) * i128::from(r) / i128::from(PPM)) as i64
}

fn mul_ppm_ceil(kg: i64, r: Ppm) -> i64 {
    let n = i128::from(kg) * i128::from(r);
    let d = i128::from(PPM);
    ((n + d - 1) / d) as i64
}

/// 加工中のバッチ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Batch {
    pub start_day: Day,
    pub ready_day: Day,
    /// 品目ごとの量 [kg]
    pub outputs: BTreeMap<String, i64>,
}

impl Batch {
    pub fn total(&self) -> i64 {
        self.outputs.values().sum()
    }
}

/// 稼働の状態。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", content = "product", rename_all = "snake_case")]
pub enum Status {
    /// まだ動いていない
    #[default]
    Idle,
    /// 能力いっぱい
    Running,
    /// 原料が足りない（最も足りない原料）
    StarvedInput(String),
    /// 製品在庫がいっぱい
    OutputFull,
    /// 止まっている（操業停止）
    Stopped,
}

impl Status {
    pub fn label(&self) -> String {
        match self {
            Self::Idle => "待機".into(),
            Self::Running => "稼働".into(),
            Self::StarvedInput(p) => format!("原料不足（{p}）"),
            Self::OutputFull => "製品在庫が満杯".into(),
            Self::Stopped => "操業停止".into(),
        }
    }
}

/// 工場の状態（保存する値）。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SiteState {
    /// 原料在庫（到着済み）[kg]
    pub input_stock: BTreeMap<String, i64>,
    /// 加工中のバッチ
    pub pipeline: VecDeque<Batch>,
    /// 出荷できる製品在庫 [kg]
    pub output_stock: BTreeMap<String, i64>,
    pub status: Status,
}

/// 1日の処理の結果。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DayReport {
    pub day: Day,
    /// 今日の能力 [kg]（係数を掛けた後）
    pub capacity_kg: i64,
    /// 原料から作れる量 [kg]（原料拠点は None）
    pub by_input_kg: Option<i64>,
    /// 製品在庫の空き [kg]
    pub room_kg: i64,
    /// 投入した量 [kg]
    pub produced_kg: i64,
    /// 今日完成して出荷できるようになった量 [kg]
    pub completed_kg: i64,
    pub status: Status,
}

impl SiteState {
    /// 原料を受け入れる。在庫の上限を超える分は受け取らない。受け取った量を返す。
    pub fn receive(&mut self, spec: &ProductionSpec, product: &str, kg: i64) -> i64 {
        let limit = spec.input_limit_kg(product);
        let have = self.input_stock.get(product).copied().unwrap_or(0);
        let take = kg.clamp(0, (limit - have).max(0));
        if take > 0 {
            *self.input_stock.entry(product.to_string()).or_default() += take;
        }
        take
    }

    /// 製品を出荷する（在庫から引く）。出荷した量を返す。
    pub fn ship(&mut self, product: &str, kg: i64) -> i64 {
        let Some(have) = self.output_stock.get_mut(product) else {
            return 0;
        };
        let take = kg.clamp(0, *have);
        *have -= take;
        take
    }

    pub fn output_total(&self) -> i64 {
        self.output_stock.values().sum()
    }

    pub fn pipeline_total(&self) -> i64 {
        self.pipeline.iter().map(Batch::total).sum()
    }

    fn complete(&mut self, day: Day) -> i64 {
        let mut done = 0;
        let mut rest = VecDeque::with_capacity(self.pipeline.len());
        while let Some(b) = self.pipeline.pop_front() {
            if b.ready_day <= day {
                for (p, q) in b.outputs {
                    done += q;
                    *self.output_stock.entry(p).or_default() += q;
                }
            } else {
                rest.push_back(b);
            }
        }
        self.pipeline = rest;
        done
    }

    /// 1日の処理（F04 §4.2）。`factor` は季節・イベントの係数（1.0 で能力どおり）。
    /// 操業停止中は `factor` に 0 ではなく [`Self::stop`] を使う。
    pub fn daily_step(&mut self, spec: &ProductionSpec, day: Day, factor: f64) -> DayReport {
        // 1) 完成したバッチを製品在庫へ
        let mut completed = self.complete(day);
        // 2) 今日開始できる量
        let cap = ((spec.capacity_kg as f64) * factor.max(0.0)).round() as i64;
        let room = (spec.output_limit_kg() - self.output_total() - self.pipeline_total()).max(0);
        let mut by_input: Option<(i64, Option<&str>)> = None;
        for (p, r) in &spec.inputs {
            let have = self.input_stock.get(p).copied().unwrap_or(0);
            let can = if *r <= 0 {
                i64::MAX
            } else {
                (i128::from(have) * i128::from(PPM) / i128::from(*r)) as i64
            };
            if by_input.is_none_or(|(b, _)| can < b) {
                by_input = Some((can, Some(p.as_str())));
            }
        }
        let q = match by_input {
            Some((b, _)) => cap.min(b).min(room),
            None => cap.min(room),
        }
        .max(0);
        // 3) 原料を消費してバッチを投入
        if q > 0 {
            for (p, r) in &spec.inputs {
                let use_kg = mul_ppm_ceil(q, *r);
                let s = self.input_stock.entry(p.clone()).or_default();
                *s = (*s - use_kg).max(0);
            }
            let mut outputs = BTreeMap::new();
            let mut left = q;
            for (i, (p, share)) in spec.outputs.iter().enumerate() {
                let kg = if i + 1 == spec.outputs.len() {
                    left
                } else {
                    mul_ppm_floor(q, *share).min(left)
                };
                left -= kg;
                outputs.insert(p.clone(), kg);
            }
            self.pipeline.push_back(Batch {
                start_day: day,
                ready_day: day + i64::from(spec.lead_time_days),
                outputs,
            });
            // リードタイム 0 は今日のうちに出荷できる
            completed += self.complete(day);
        }
        self.status = if cap == 0 {
            Status::Idle
        } else if q == cap {
            Status::Running
        } else if let Some((b, Some(p))) = by_input.filter(|(b, _)| q == *b) {
            let _ = b;
            Status::StarvedInput(p.to_string())
        } else {
            Status::OutputFull
        };
        DayReport {
            day,
            capacity_kg: cap,
            by_input_kg: by_input.map(|(b, _)| b),
            room_kg: room,
            produced_kg: q,
            completed_kg: completed,
            status: self.status.clone(),
        }
    }

    /// 操業停止の日（加工中のバッチは進むが、新しく投入しない）。
    pub fn stop(&mut self, day: Day) -> DayReport {
        let completed = self.complete(day);
        self.status = Status::Stopped;
        DayReport {
            day,
            capacity_kg: 0,
            by_input_kg: None,
            room_kg: 0,
            produced_kg: 0,
            completed_kg: completed,
            status: Status::Stopped,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::catalog::Catalog;

    const T: i64 = 1000;

    fn cement() -> ProductionSpec {
        let c = Catalog::builtin().unwrap();
        // 能力 2,000 t/日（50 ha）、製品在庫の上限 14,000 t
        ProductionSpec::from_recipe(&c.recipes["cement_plant"], 2_000 * T).unwrap()
    }

    /// 計算例の1行：到着（石灰石・石炭）、開始時の原料在庫（石灰石・石炭）、by_input、投入量、完成 [t] と状態
    type Row = ([i64; 7], Status);

    /// F04 §4.3 の計算例（AC-F04-1）
    #[test]
    fn cement_plant_reproduces_the_worked_example() {
        let spec = cement();
        assert_eq!(spec.output_limit_kg(), 14_000 * T);
        let mut s = SiteState::default();
        let starved = || Status::StarvedInput("coal".into());
        let table: [Row; 5] = [
            ([1_300, 120, 1_300, 120, 1_000, 1_000, 0], starved()),
            ([3_900, 240, 3_900, 240, 2_000, 2_000, 0], Status::Running),
            ([0, 0, 1_300, 0, 0, 0, 0], starved()),
            ([2_600, 360, 3_900, 360, 3_000, 2_000, 1_000], Status::Running),
            ([0, 0, 1_300, 120, 1_000, 1_000, 2_000], starved()),
        ];
        for (day, ([ls, co, ls0, co0, by, q, done], st)) in table.into_iter().enumerate() {
            assert_eq!(s.receive(&spec, "limestone", ls * T), ls * T);
            assert_eq!(s.receive(&spec, "coal", co * T), co * T);
            assert_eq!(s.input_stock["limestone"], ls0 * T, "{day}日目の石灰石");
            assert_eq!(s.input_stock["coal"], co0 * T, "{day}日目の石炭");
            let r = s.daily_step(&spec, day as Day, 1.0);
            assert_eq!(r.by_input_kg, Some(by * T), "{day}日目の by_input");
            assert_eq!(r.produced_kg, q * T, "{day}日目の投入量");
            assert_eq!(r.completed_kg, done * T, "{day}日目の完成");
            assert_eq!(r.status, st, "{day}日目の状態");
        }
        // 出荷できるのは投入の3日後：0日目の 1,000t と 1日目の 2,000t
        assert_eq!(s.output_stock["cement"], 3_000 * T);
        assert_eq!(s.ship("cement", 5_000 * T), 3_000 * T);
        assert_eq!(s.output_total(), 0);
        // 加工中：2日目 0、3日目 2,000、4日目 1,000
        assert_eq!(s.pipeline_total(), 3_000 * T);
    }

    #[test]
    fn raw_site_stops_when_output_stock_is_full() {
        // AC-F04-2：運ばなければ止まる
        let c = Catalog::builtin().unwrap();
        let r = &c.recipes["limestone_quarry"];
        let spec = ProductionSpec::from_recipe(r, r.capacity_kg_day(100_000.0, 1.0)).unwrap();
        assert_eq!(spec.capacity_kg, 1_000 * T);
        assert!(spec.is_raw());
        let mut s = SiteState::default();
        let mut made = Vec::new();
        for day in 0..9 {
            made.push(s.daily_step(&spec, day, 1.0).produced_kg / T);
        }
        // 製品在庫の上限 7 日分：7日で満杯、その後は 0
        assert_eq!(made, [1000, 1000, 1000, 1000, 1000, 1000, 1000, 0, 0]);
        assert_eq!(s.status, Status::OutputFull);
        assert_eq!(
            s.output_stock["limestone"],
            7_000 * T,
            "リードタイム 0 はその日に出荷できる"
        );
        // 2,500t 運ぶと、その分だけまた作る
        s.ship("limestone", 2_500 * T);
        assert_eq!(s.daily_step(&spec, 9, 1.0).produced_kg, 1_000 * T);
        assert_eq!(s.daily_step(&spec, 10, 1.0).produced_kg, 1_000 * T);
        assert_eq!(s.daily_step(&spec, 11, 1.0).produced_kg, 500 * T);
        assert_eq!(s.status, Status::OutputFull);
        // 係数（日曜 0.3）
        s.ship("limestone", 7_000 * T);
        let r = s.daily_step(&spec, 12, 0.3);
        assert_eq!((r.capacity_kg, r.produced_kg), (300 * T, 300 * T));
        assert_eq!(r.status, Status::Running);
    }

    #[test]
    fn inputs_are_limited_and_multi_output_is_conserved() {
        let c = Catalog::builtin().unwrap();
        let spec = ProductionSpec::from_recipe(&c.recipes["refinery"], 10_000 * T).unwrap();
        // 原油の在庫の上限：10,000 × 1.02 × 15 日
        assert_eq!(spec.input_limit_kg("crude_oil"), 153_000 * T);
        assert_eq!(spec.input_limit_kg("coal"), 0);
        let mut s = SiteState::default();
        assert_eq!(s.receive(&spec, "crude_oil", 200_000 * T), 153_000 * T);
        assert_eq!(
            s.receive(&spec, "coal", 10 * T),
            0,
            "原料でない品目は受け取らない"
        );
        let r = s.daily_step(&spec, 0, 1.0);
        assert_eq!(r.produced_kg, 10_000 * T);
        let b = s.pipeline.back().unwrap();
        assert_eq!(b.outputs["petroleum"], 8_500 * T);
        assert_eq!(b.outputs["chem_liquid"], 1_500 * T);
        assert_eq!(b.ready_day, 2);
        assert_eq!(s.input_stock["crude_oil"], 153_000 * T - 10_200 * T);
        // 端数のある量でも、製品の合計は投入量と一致し、原料は在庫を超えて使わない
        let mut s = SiteState::default();
        s.receive(&spec, "crude_oil", 1_234_567);
        let r = s.daily_step(&spec, 0, 1.0);
        let b = s.pipeline.back().unwrap();
        assert_eq!(b.total(), r.produced_kg);
        assert!(s.input_stock["crude_oil"] >= 0);
        assert_eq!(r.produced_kg, 1_234_567 * 1_000_000 / 1_020_000);
        // 停止中は投入しないが、加工中のバッチは完成する
        let mut s = SiteState::default();
        s.receive(&spec, "crude_oil", 20_400 * T);
        s.daily_step(&spec, 0, 1.0);
        assert_eq!(s.stop(1).produced_kg, 0);
        let r = s.stop(2);
        assert_eq!(r.completed_kg, 10_000 * T);
        assert_eq!(s.status, Status::Stopped);
        assert_eq!(s.input_stock["crude_oil"], 10_200 * T);
    }

    #[test]
    fn deterministic_and_serializable() {
        let spec = cement();
        let run = || {
            let mut s = SiteState::default();
            for d in 0..30 {
                s.receive(&spec, "limestone", (d * 977 % 3000) * T + 13);
                s.receive(&spec, "coal", (d * 311 % 300) * T + 7);
                s.daily_step(&spec, d, if d % 7 == 6 { 0.3 } else { 1.0 });
                s.ship("cement", 1_500 * T);
            }
            s
        };
        let a = run();
        assert_eq!(a, run());
        let json = serde_json::to_string(&a).unwrap();
        let back: SiteState = serde_json::from_str(&json).unwrap();
        assert_eq!(back, a);
        assert!(json.contains("\"status\""));
        assert_eq!(Status::StarvedInput("coal".into()).label(), "原料不足（coal）");
    }

    #[test]
    fn zero_factor_is_idle_and_shortened_lead_time_completes_on_time() {
        let mut spec = cement();
        let mut s = SiteState::default();
        s.receive(&spec, "limestone", 5_000 * T);
        s.receive(&spec, "coal", 1_000 * T);
        // 係数 0（休業日）は在庫が空でも OutputFull ではなく Idle
        let z = s.daily_step(&spec, 0, 0.0);
        assert_eq!(z.produced_kg, 0);
        assert_eq!(z.status, Status::Idle);
        // 1日目にリードタイム 3 日で投入（ready_day = 4）
        assert_eq!(s.daily_step(&spec, 1, 1.0).produced_kg, 2_000 * T);
        // 2日目にリードタイムを 1 日へ短縮して投入（ready_day = 3）
        spec.lead_time_days = 1;
        assert_eq!(s.daily_step(&spec, 2, 0.5).produced_kg, 1_000 * T);
        // 3日目：先頭バッチ（ready_day = 4）を待たずに 2日目のバッチ（1,000 t）が完成する
        let d3 = s.stop(3);
        assert_eq!(d3.completed_kg, 1_000 * T);
        let d4 = s.stop(4);
        assert_eq!(d4.completed_kg, 2_000 * T);
        assert_eq!(s.pipeline_total(), 0);
    }
}
