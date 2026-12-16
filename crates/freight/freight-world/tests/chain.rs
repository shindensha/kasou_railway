//! 産業連鎖をつないだ日単位の計算（FT-203〜205）。
//! 石灰石鉱山 → セメント工場 ← 炭鉱、セメント工場 → セメント基地 → 消費地。輸送は毎日そのまま届ける。
#![allow(clippy::unwrap_used)]

use freight_world::calendar::{season_factor, Calendar};
use freight_world::catalog::Catalog;
use freight_world::production::{ProductionSpec, SiteState, Status};
use freight_world::storage::{ConsumerSpec, ConsumerState, WarehouseState};

const T: i64 = 1000;

struct Site {
    spec: ProductionSpec,
    st: SiteState,
    weekday: String,
    product: String,
}

fn site(c: &Catalog, id: &str, area: f64) -> Site {
    let r = &c.recipes[id];
    Site {
        spec: ProductionSpec::from_recipe(r, r.capacity_kg_day(area, 1.0)).unwrap(),
        st: SiteState::default(),
        weekday: r.weekday.clone(),
        product: r.primary_output().unwrap().to_string(),
    }
}

/// FT-205：生産量は能力×変動係数（原料・在庫に余裕があるとき）
#[test]
fn production_follows_season_and_weekday_factors() {
    let c = Catalog::builtin().unwrap();
    let cal = Calendar::default();
    let mut q = site(&c, "limestone_quarry", 100_000.0);
    let mut farm = site(&c, "farm", 5_000_000.0);
    for day in 0..400 {
        for s in [&mut q, &mut farm] {
            let f = season_factor(&c.seasons, &cal, Some(&s.product), &s.weekday, day);
            let r = s.st.daily_step(&s.spec, day, f.total);
            let want = ((s.spec.capacity_kg as f64) * f.total).round() as i64;
            assert_eq!(r.produced_kg, want, "{} {day}日目", s.product);
            assert_eq!(r.status, Status::Running);
            // 毎日すべて運び出す
            for p in s.spec.outputs.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>() {
                s.st.ship(&p, i64::MAX);
            }
        }
    }
    // 4月4日（日）の鉱山は 30%、10月の農産地は 1.8 倍（農産物の係数、主な製品）
    let mut q2 = site(&c, "limestone_quarry", 100_000.0);
    let sun = season_factor(&c.seasons, &cal, Some("limestone"), "factory", 3);
    assert_eq!(q2.st.daily_step(&q2.spec, 3, sun.total).produced_kg, 300 * T);
}

#[test]
fn cement_chain_runs_for_two_months_with_mass_balance() {
    let c = Catalog::builtin().unwrap();
    let cal = Calendar::default();
    let mut quarry = site(&c, "limestone_quarry", 300_000.0); // 3,000 t/日
    let mut mine = site(&c, "coal_mine", 60_000.0); // 300 t/日
    let mut plant = site(&c, "cement_plant", 500_000.0); // 2,000 t/日
    let depot_r = &c.recipes["cement_depot"];
    let depot_cap = depot_r.storage_kg(10_000.0, 1); // 30,000 t
    let mut depot = WarehouseState::default();
    let city_spec = ConsumerSpec::for_city(&c.recipes["city"], 1_000_000).unwrap(); // セメント 1,000 t/日
    let mut city = ConsumerState::default();
    let mut produced_cement = 0;
    let mut used_limestone = 0;
    let mut starved_days = 0;
    for day in 0..61 {
        for s in [&mut quarry, &mut mine] {
            let f = season_factor(&c.seasons, &cal, Some(&s.product), &s.weekday, day);
            s.st.daily_step(&s.spec, day, f.total);
            let p = s.product.clone();
            let have = s.st.output_stock.get(&p).copied().unwrap_or(0);
            let took = plant.st.receive(&plant.spec, &p, have);
            s.st.ship(&p, took);
            if p == "limestone" {
                used_limestone += took;
            }
        }
        let f = season_factor(&c.seasons, &cal, Some("cement"), &plant.weekday, day);
        let r = plant.st.daily_step(&plant.spec, day, f.total);
        produced_cement += r.produced_kg;
        if r.status != Status::Running {
            starved_days += 1;
        }
        let have = plant.st.output_stock.get("cement").copied().unwrap_or(0);
        let took = depot.receive(day, &depot_r.stores, depot_cap, "cement", have);
        plant.st.ship("cement", took);
        let need = city.order_need(&city_spec, "cement", 0);
        let sent = depot.ship(day, "cement", need);
        city.receive(&city_spec, "cement", sent);
        city.daily_step(&city_spec, day, |p| {
            season_factor(&c.seasons, &cal, Some(p), "city", day).total
        });
    }
    // 物量の保存：受け取った石灰石 ＝ 消費した分（製品×1.30、切り上げ）＋ 在庫
    let in_stock = plant.st.input_stock.get("limestone").copied().unwrap_or(0);
    let consumed = used_limestone - in_stock;
    assert!(
        (consumed - produced_cement * 13 / 10).abs() <= 61,
        "{consumed} {produced_cement}"
    );
    // セメント：作った量 ＝ 加工中＋工場の在庫＋基地の在庫＋基地から出した量
    let shipped_from_depot = depot.total_out_kg;
    let total = plant.st.pipeline_total() + plant.st.output_total() + depot.stored_kg() + shipped_from_depot;
    assert_eq!(total, produced_cement);
    assert_eq!(
        city.consumed_kg["cement"] + city.stock["cement"],
        shipped_from_depot
    );
    assert!(depot.avg_storage_days().unwrap() >= 0.0);
    assert!(produced_cement > 60_000 * T);
    // 0日目は原料がまだ届いていない（受け取りは生産の後）。それ以外は原料・在庫に余裕がある
    assert!(starved_days >= 1, "{starved_days}");
}
