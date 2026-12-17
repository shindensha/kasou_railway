//! 拠点（工場・倉庫・消費地など）の規模と、日ごとの見通し（F03 §3・§4、F04、FT-206・FT-209・FT-211）。
//!
//! 規模は種類ごとに決まる：
//! - 原料拠点・加工工場・消費する拠点：能力 ＝ 面積 × c_k × 倍率 [t/日]
//! - 倉庫：保管能力 ＝ 面積 × 保管密度 × 階数 [t]
//! - 消費地：人口 × 1人あたりの量
//!
//! 見通し（[`outlook`]）は、原料が足りて製品を毎日運び出すとしたときの、日ごとの生産・消費を
//! 生産エンジン（[`crate::production`]）・消費地のモデル（[`crate::storage`]）で計算する。
//!
//! trace: FT-206, FT-209, FT-211

use crate::calendar::{holiday_of, season_factor, Calendar, Date, Day};
use crate::catalog::{Catalog, Recipe, SiteKind};
use crate::production::{ProductionSpec, SiteState, Status};
use crate::storage::{ConsumerSpec, ConsumerState};
use serde::Serialize;
use std::collections::BTreeMap;

/// 拠点の規模を決める値。
#[derive(Debug, Clone, PartialEq)]
pub struct Scale {
    pub area_m2: f64,
    /// 能力の倍率（既定 1.0）
    pub capacity_factor: f64,
    /// 倉庫の階数
    pub floors: u32,
    /// 消費地の人口
    pub population: u32,
}

/// 品目ごとの1日の量。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Flow {
    pub product: String,
    pub name: String,
    /// 1日の量 [t]（係数を掛ける前）
    pub t_day: f64,
    /// 標準の出荷ロットに直した1日の数
    pub lots_day: f64,
    /// 適合する貨車・コンテナ
    pub carriers: Vec<&'static str>,
}

/// 規模のまとめ。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Capacity {
    /// 1日の能力 [t]（原料拠点・加工工場・消費する拠点）
    pub capacity_t_day: Option<f64>,
    /// 保管能力 [t]（倉庫）
    pub storage_t: Option<f64>,
    /// 入荷（原料・消費する品目）
    pub inputs: Vec<Flow>,
    /// 出荷（製品・発生する品目）
    pub outputs: Vec<Flow>,
    /// 原料在庫・製品在庫の上限 [t]
    pub input_limit_t: Option<f64>,
    pub output_limit_t: Option<f64>,
}

fn t(kg: i64) -> f64 {
    kg as f64 / 1000.0
}

fn flow(c: &Catalog, p: &str, kg_day: i64) -> Flow {
    let pr = c.products.get(p);
    let t_day = t(kg_day);
    Flow {
        product: p.to_string(),
        name: pr.map_or_else(|| p.to_string(), |x| x.name.clone()),
        t_day,
        lots_day: pr.map_or(0.0, |x| if x.lot_t > 0.0 { t_day / x.lot_t } else { 0.0 }),
        carriers: pr.map_or_else(Vec::new, |x| x.carriers.iter().map(|k| k.label()).collect()),
    }
}

/// 種類と規模から、能力と1日の入出荷を求める。
pub fn capacity(c: &Catalog, r: &Recipe, s: &Scale) -> Capacity {
    let cap = r.capacity_kg_day(s.area_m2, s.capacity_factor);
    let mut out = Capacity {
        capacity_t_day: None,
        storage_t: None,
        inputs: vec![],
        outputs: vec![],
        input_limit_t: None,
        output_limit_t: None,
    };
    match r.kind {
        SiteKind::Raw | SiteKind::Processor => {
            out.capacity_t_day = Some(t(cap));
            if let Some(spec) = ProductionSpec::from_recipe(r, cap) {
                out.inputs = spec
                    .inputs
                    .iter()
                    .map(|(p, ratio)| flow(c, p, (i128::from(cap) * i128::from(*ratio) / 1_000_000) as i64))
                    .collect();
                out.outputs = spec
                    .outputs
                    .iter()
                    .map(|(p, share)| flow(c, p, (i128::from(cap) * i128::from(*share) / 1_000_000) as i64))
                    .collect();
                if !spec.inputs.is_empty() {
                    out.input_limit_t =
                        Some(spec.inputs.iter().map(|(p, _)| t(spec.input_limit_kg(p))).sum());
                }
                out.output_limit_t = Some(t(spec.output_limit_kg()));
            }
        }
        SiteKind::Consumer => {
            out.capacity_t_day = Some(t(cap));
            if let Some(spec) = ConsumerSpec::for_consumer(r, cap) {
                out.inputs = spec.demand.iter().map(|(p, kg)| flow(c, p, *kg)).collect();
                out.input_limit_t = Some(spec.demand.keys().map(|p| t(spec.target_kg(p))).sum());
            }
        }
        SiteKind::Warehouse => {
            out.storage_t = Some(t(r.storage_kg(s.area_m2, s.floors)));
        }
        SiteKind::City => {
            if let Some(spec) = ConsumerSpec::for_city(r, s.population) {
                out.inputs = spec.demand.iter().map(|(p, kg)| flow(c, p, *kg)).collect();
                out.outputs = spec.generation.iter().map(|(p, kg)| flow(c, p, *kg)).collect();
                out.input_limit_t = Some(spec.demand.keys().map(|p| t(spec.target_kg(p))).sum());
                if !spec.generation.is_empty() && spec.output_stock_days > 0 {
                    let days = i64::from(spec.output_stock_days);
                    out.output_limit_t = Some(spec.generation.values().map(|kg| t(*kg * days)).sum());
                }
            }
        }
    }
    out
}

/// 見通しの1日。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OutlookDay {
    pub day: Day,
    pub date: Date,
    /// 0 ＝ 月曜 … 6 ＝ 日曜
    pub weekday: usize,
    pub holiday: Option<String>,
    /// 変動係数（主な製品の月 × 曜日・連休）
    pub factor: f64,
    /// 投入・消費した量 [t]
    pub produced_t: f64,
    /// 出荷できるようになった量・発生量 [t]
    pub ready_t: f64,
    /// 状態（日本語）
    pub status: String,
}

/// 原料が足りて、製品を毎日運び出すとしたときの見通し（`days` 日分）。倉庫は空。
pub fn outlook(c: &Catalog, cal: &Calendar, r: &Recipe, s: &Scale, start: Day, days: u32) -> Vec<OutlookDay> {
    let cap = r.capacity_kg_day(s.area_m2, s.capacity_factor);
    let primary = r.primary_output().map(str::to_string);
    let mut out = Vec::new();
    match r.kind {
        SiteKind::Raw | SiteKind::Processor => {
            let Some(spec) = ProductionSpec::from_recipe(r, cap) else {
                return out;
            };
            let mut st = SiteState::default();
            for d in start..start + i64::from(days) {
                let f = season_factor(&c.seasons, cal, primary.as_deref(), &r.weekday, d);
                // 原料は今日使う分を届ける（在庫の上限まで）
                let need = ((cap as f64) * f.total).round() as i64;
                for (p, ratio) in &spec.inputs {
                    let want = ((i128::from(need) * i128::from(*ratio) + 999_999) / 1_000_000) as i64;
                    let have = st.input_stock.get(p).copied().unwrap_or(0);
                    st.receive(&spec, p, (want - have).max(0));
                }
                let rep = st.daily_step(&spec, d, f.total);
                for (p, _) in &spec.outputs {
                    st.ship(p, i64::MAX);
                }
                out.push(day_row(
                    cal,
                    c,
                    d,
                    f.total,
                    rep.produced_kg,
                    rep.completed_kg,
                    &rep.status,
                ));
            }
        }
        SiteKind::Consumer | SiteKind::City => {
            let spec = if r.kind == SiteKind::City {
                ConsumerSpec::for_city(r, s.population)
            } else {
                ConsumerSpec::for_consumer(r, cap)
            };
            let Some(spec) = spec else { return out };
            let mut st = ConsumerState::default();
            for d in start..start + i64::from(days) {
                for p in spec.demand.keys() {
                    let need = st.order_need(&spec, p, 0);
                    st.receive(&spec, p, need);
                }
                let rep = st.daily_step(&spec, d, |p| {
                    season_factor(&c.seasons, cal, Some(p), &r.weekday, d).total
                });
                for p in spec.generation.keys() {
                    st.ship(p, i64::MAX);
                }
                let used: i64 = rep.consumed.values().map(|(_, u)| u).sum();
                let made: i64 = rep.generated.values().sum();
                let f = season_factor(&c.seasons, cal, None, &r.weekday, d).total;
                out.push(day_row(cal, c, d, f, used, made, &Status::Running));
            }
        }
        SiteKind::Warehouse => {}
    }
    out
}

fn day_row(
    cal: &Calendar,
    c: &Catalog,
    d: Day,
    factor: f64,
    produced: i64,
    ready: i64,
    st: &Status,
) -> OutlookDay {
    let date = cal.date(d);
    OutlookDay {
        day: d,
        date,
        weekday: cal.weekday(d),
        holiday: holiday_of(&c.seasons, date).map(str::to_string),
        factor,
        produced_t: t(produced),
        ready_t: t(ready),
        status: match st {
            Status::StarvedInput(p) => format!(
                "原料不足（{}）",
                c.products.get(p).map_or(p.as_str(), |x| x.name.as_str())
            ),
            other => other.label(),
        },
    }
}

/// 品目ごとの1日の量の合計（見通しの確認用）。
pub fn totals(flows: &[Flow]) -> BTreeMap<String, f64> {
    flows.iter().map(|f| (f.product.clone(), f.t_day)).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn scale(area: f64) -> Scale {
        Scale {
            area_m2: area,
            capacity_factor: 1.0,
            floors: 1,
            population: 0,
        }
    }

    #[test]
    fn capacity_by_kind() {
        let c = Catalog::builtin().unwrap();
        // セメント工場 50 ha：2,000 t/日、石灰石 2,600 t・石炭 240 t、セメント 2,000 t（ホッパ車 35 t で約 57 両/日）
        let k = capacity(&c, &c.recipes["cement_plant"], &scale(500_000.0));
        assert_eq!(k.capacity_t_day, Some(2_000.0));
        assert_eq!(
            totals(&k.inputs),
            BTreeMap::from([("coal".into(), 240.0), ("limestone".into(), 2_600.0)])
        );
        assert_eq!(k.outputs[0].t_day, 2_000.0);
        assert!((k.outputs[0].lots_day - 2_000.0 / 35.0).abs() < 1e-9);
        assert!(k.outputs[0].carriers.contains(&"ホッパ車"));
        assert_eq!(k.output_limit_t, Some(14_000.0));
        // 倍率 1.5
        let k = capacity(
            &c,
            &c.recipes["cement_plant"],
            &Scale {
                capacity_factor: 1.5,
                ..scale(500_000.0)
            },
        );
        assert_eq!(k.capacity_t_day, Some(3_000.0));
        // 倉庫 1 ha・3 階：30,000 t
        let k = capacity(
            &c,
            &c.recipes["warehouse"],
            &Scale {
                floors: 3,
                ..scale(10_000.0)
            },
        );
        assert_eq!(k.storage_t, Some(30_000.0));
        assert!(k.inputs.is_empty() && k.capacity_t_day.is_none());
        // 都市 20万人：日用品 200 t/日、廃棄物 160 t/日
        let k = capacity(
            &c,
            &c.recipes["city"],
            &Scale {
                population: 200_000,
                ..scale(0.0)
            },
        );
        assert_eq!(totals(&k.inputs)["consumer"], 200.0);
        assert_eq!(totals(&k.outputs)["waste"], 160.0);
        assert_eq!(k.output_limit_t, Some((160.0 + 60.0) * 7.0));
        // 発電所
        let k = capacity(&c, &c.recipes["power_plant"], &scale(100_000.0));
        assert_eq!(totals(&k.inputs)["coal"], 600.0);
    }

    /// FT-209：拠点の種類ごとに生産・消費が動く
    #[test]
    fn outlook_runs_for_every_kind() {
        let c = Catalog::builtin().unwrap();
        let cal = Calendar::default();
        for r in c.recipes.values() {
            let s = Scale {
                population: 100_000,
                ..scale(200_000.0)
            };
            let o = outlook(&c, &cal, r, &s, 0, 14);
            if r.kind == SiteKind::Warehouse {
                assert!(o.is_empty());
                continue;
            }
            assert_eq!(o.len(), 14, "{}", r.id);
            assert!(
                o.iter().map(|d| d.produced_t).sum::<f64>() > 0.0,
                "{} が動かない",
                r.id
            );
            if r.kind == SiteKind::Processor {
                // リードタイムの後に出荷できる
                let first = o.iter().position(|d| d.ready_t > 0.0).unwrap();
                assert_eq!(first as u32, r.lead_time_days, "{}", r.id);
            }
        }
        // セメント工場（連続操業）は毎日 2,000 t、4日目（日曜）も同じ。食品工場（工場の型）は日曜 30%
        let o = outlook(&c, &cal, &c.recipes["cement_plant"], &scale(500_000.0), 0, 7);
        assert!(o.iter().all(|d| d.produced_t == 2_000.0 && d.status == "稼働"));
        assert_eq!(o[3].weekday, 6);
        let o = outlook(&c, &cal, &c.recipes["food_factory"], &scale(500_000.0), 0, 7);
        assert_eq!(o[3].produced_t, 300.0);
        assert_eq!(o[0].produced_t, 1_000.0);
        assert_eq!(o[1].ready_t, 1_000.0, "リードタイム 1 日");
        assert_eq!(o[0].date, Date { y: 2027, m: 4, d: 1 });
    }
}
