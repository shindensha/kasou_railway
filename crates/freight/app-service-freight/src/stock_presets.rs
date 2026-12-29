//! 車両形式の見本（貨物向け、F06 §1・§3）。
//!
//! 形式名・数値はゲーム用の架空のもの。タキ・コキなどは分類名として使う（F15 §3）。
//! 走行抵抗は貨車を1両ずつ足すため、空気抵抗（C 項）は小さめにしている。
//!
//! trace: T-301, FT-005, FT-307

use crate::stock::TypeDto;

fn base(name: &str, category: &str) -> TypeDto {
    TypeDto {
        name: name.into(),
        category: category.into(),
        max_speed_kmh: 95.0,
        cars: 1,
        car_length_m: 15.0,
        empty_mass_t: 20.0,
        capacity: 0,
        mass_per_pax_kg: 55.0,
        max_payload_t: 0.0,
        gamma: 0.05,
        res_a: 0.9,
        res_b: 0.012,
        res_c: 0.00012,
        tunnel_factor: 1.5,
        traction: "none".into(),
        traction_curve: vec![],
        brake_curve: vec![[0.0, 2.5]],
        emergency_decel_kmhps: 3.5,
        gauges: vec![1067],
        power: vec![],
        diesel: false,
        dead_sections: vec![],
        tonnage: vec![],
        coupler: "自連".into(),
        height_m: rail_runcalc::vehicle::DEFAULT_HEIGHT_M,
        width_m: rail_runcalc::vehicle::DEFAULT_WIDTH_M,
        axles: 4,
    }
}

fn loco(name: &str) -> TypeDto {
    TypeDto {
        gamma: 0.15,
        res_a: 1.6,
        res_b: 0.035,
        res_c: 0.0004,
        tunnel_factor: 1.7,
        traction: "force".into(),
        brake_curve: vec![[0.0, 3.0]],
        emergency_decel_kmhps: 4.0,
        ..base(name, "loco")
    }
}

/// 低床の海上コンテナ用の見本の形式
pub const LOW_FLOOR: &str = "コキB形 低床コンテナ車（40ft・背高）";

/// 見本の貨車の設定（区分の既定値。低床のコンテナ車はデッキ 12.6 m・高さ 0.74 m・40ft 対応）。
fn wagon_spec(name: &str) -> Option<freight_world::wagon::WagonSpec> {
    let s = freight_world::wagon::WagonSpec::default_for(crate::wagons::infer_category(name)?);
    Some(if name == LOW_FLOOR {
        freight_world::wagon::WagonSpec {
            deck_m: Some(12.6),
            deck_height_m: Some(0.74),
            ft40_ok: true,
            conv_empty: 1.7,
            conv_loaded: 5.0,
            ..s
        }
    } else {
        s
    })
}

/// 見本の形式（機関車3・貨車8）。
pub fn presets() -> Vec<TypeDto> {
    vec![
        TypeDto {
            max_speed_kmh: 110.0,
            car_length_m: 18.0,
            empty_mass_t: 100.0,
            traction_curve: vec![
                [0.0, 330.0],
                [36.0, 330.0],
                [60.0, 204.0],
                [80.0, 153.0],
                [100.0, 122.0],
                [110.0, 111.0],
            ],
            power: vec!["dc1500".into()],
            tonnage: vec![
                [0.0, 2000.0],
                [5.0, 1600.0],
                [10.0, 1300.0],
                [15.0, 1000.0],
                [25.0, 650.0],
            ],
            // 6軸：100 t ÷ 6 ≒ 16.7 t
            axles: 6,
            ..loco("EF-A形 電気機関車（直流）")
        },
        TypeDto {
            max_speed_kmh: 110.0,
            car_length_m: 25.0,
            empty_mass_t: 134.4,
            traction_curve: vec![
                [0.0, 450.0],
                [40.0, 450.0],
                [60.0, 330.0],
                [80.0, 250.0],
                [100.0, 200.0],
                [110.0, 180.0],
            ],
            power: vec!["dc1500".into(), "ac20000_50".into(), "ac20000_60".into()],
            dead_sections: vec!["dc_ac".into(), "ac_frequency".into(), "ac_phase".into()],
            tonnage: vec![[0.0, 2600.0], [10.0, 1800.0], [25.0, 900.0]],
            // 2車体8軸：134.4 t ÷ 8 ＝ 16.8 t
            axles: 8,
            ..loco("EH-A形 電気機関車（交直流）")
        },
        TypeDto {
            car_length_m: 15.0,
            empty_mass_t: 65.0,
            traction_curve: vec![
                [0.0, 200.0],
                [20.0, 200.0],
                [40.0, 110.0],
                [60.0, 73.0],
                [80.0, 55.0],
                [95.0, 46.0],
            ],
            diesel: true,
            tonnage: vec![[0.0, 1100.0], [10.0, 650.0], [25.0, 330.0]],
            // 5軸：65 t ÷ 5 ＝ 13 t（側線にも入れる）
            axles: 5,
            ..loco("DD-A形 ディーゼル機関車")
        },
        TypeDto {
            max_speed_kmh: 110.0,
            car_length_m: 20.4,
            empty_mass_t: 18.9,
            max_payload_t: 40.7,
            ..base("コキA形 コンテナ車", "wagon")
        },
        TypeDto {
            car_length_m: 13.2,
            empty_mass_t: 17.0,
            max_payload_t: 45.0,
            ..base("タキA形 タンク車", "wagon")
        },
        TypeDto {
            car_length_m: 12.0,
            empty_mass_t: 16.0,
            max_payload_t: 35.0,
            ..base("ホキA形 ホッパ車", "wagon")
        },
        TypeDto {
            car_length_m: 14.0,
            empty_mass_t: 18.0,
            max_payload_t: 35.0,
            ..base("チキA形 長物車", "wagon")
        },
        TypeDto {
            max_speed_kmh: 85.0,
            car_length_m: 12.0,
            empty_mass_t: 13.0,
            max_payload_t: 30.0,
            ..base("ワムA形 有蓋車", "wagon")
        },
        TypeDto {
            max_speed_kmh: 85.0,
            car_length_m: 13.0,
            empty_mass_t: 15.0,
            max_payload_t: 35.0,
            ..base("トキA形 無蓋車", "wagon")
        },
        TypeDto {
            max_speed_kmh: 65.0,
            car_length_m: 24.0,
            empty_mass_t: 60.0,
            max_payload_t: 120.0,
            // 12軸：(60 + 120) ÷ 12 ＝ 15 t（8軸の 22.5 t では本線の許容軸重を超える）
            axles: 12,
            ..base("シキA形 大物車", "wagon")
        },
        // 海上コンテナ（40ft・背高）用。(17 + 33) ÷ 4 ＝ 12.5 t（FT-307）
        TypeDto {
            car_length_m: 14.0,
            empty_mass_t: 17.0,
            max_payload_t: 33.0,
            ..base(LOW_FLOOR, "wagon")
        },
    ]
}

/// 見本の形式を足す（同じ名前の形式があれば、それを使う）。貨車は区分の既定値を設定する（FT-301）。
fn ensure_type(d: &mut crate::stock::StockData, t: TypeDto) -> crate::api::ApiResult<i64> {
    let (wagon, name) = (t.category == "wagon", t.name.clone());
    let id = match d.types.iter().find(|(_, x)| x.name == t.name) {
        Some((id, _)) => *id,
        None => crate::stock::save_type(d, None, t)?.1,
    };
    if wagon && !d.wagon_specs.contains_key(&id) {
        if let Some(s) = wagon_spec(&name) {
            d.wagon_specs.insert(id, s);
        }
    }
    Ok(id)
}

/// 海上コンテナ用の低床のコンテナ車の形式を足す（前の版で作ったプロジェクトでも、コンテナの見本から足せる）。
pub fn ensure_low_floor(d: &mut crate::stock::StockData) -> crate::api::ApiResult<()> {
    for t in presets().into_iter().filter(|t| t.name == LOW_FLOOR) {
        ensure_type(d, t)?;
    }
    Ok(())
}

/// 見本を追加する：見本の形式（同じ名前がなければ）と、機関車1両＋コンテナ車10両（各 20t 積載）の編成、
/// コンテナの見本（形式と 12ft 有蓋 10 個）。
pub fn add_samples(d: &mut crate::stock::StockData) -> crate::api::ApiResult<(String, ())> {
    use crate::stock::{add_units, save_consist, AddUnitsInput, ConsistInput};
    let mut ids = Vec::new();
    for t in presets() {
        ids.push(ensure_type(d, t)?);
    }
    let loco = add_units(
        d,
        AddUnitsInput {
            type_id: ids[0],
            prefix: "EF-A ".into(),
            start: 1,
            count: 1,
        },
    )?
    .1;
    let wagons = add_units(
        d,
        AddUnitsInput {
            type_id: ids[3],
            prefix: "コキA ".into(),
            start: 1,
            count: 10,
        },
    )?
    .1;
    let mut slots = vec![rail_runcalc::Slot::new(loco[0])];
    slots.extend(wagons.iter().map(|&w| rail_runcalc::Slot {
        load_t: 20.0,
        ..rail_runcalc::Slot::new(w)
    }));
    save_consist(
        d,
        ConsistInput {
            id: None,
            name: "見本：コンテナ列車".into(),
            slots,
        },
    )?;
    // コンテナの見本（FT-302）：形式と 12ft 有蓋 10 個（未配置）
    crate::containers::add_samples(d)?;
    Ok(("車両の見本の追加".into(), ()))
}
