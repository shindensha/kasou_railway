//! 車両の保存と編集（T-301・T-307・FT-002、共通スキーマ v4）。
//!
//! 形式（[`TypeDto`]）・個体・編成を読み込み、線路網と同じく「複製して変える → 行の差分 →
//! 1つの元に戻せる操作」で保存する（[`crate::netmodel::diff_tables`]）。
//!
//! エラーコード（車両）：
//! - E-VEH-301 形式の入力が正しくない（`entity_ids` に項目名）
//! - E-VEH-302 使われている（個体のある形式、編成に入っている個体）
//! - E-VEH-303 指定した形式・個体・編成がない
//! - E-VEH-304 編成が正しくない（連結器・積載・重複・ほかの編成に入っている個体）
//! - E-VEH-305 個体の追加・番号の入力が正しくない
//! - E-VEH-306 走行計算ができない（経路・停車位置・軌間や電化が合わない。[`crate::runpath`]）
//!
//! trace: T-301, T-302, T-307, FT-002

use crate::api::{ApiError, ApiResult};
use crate::netmodel::{diff_tables, Rows, TableList};
use crate::network::{dead_from_str, elec_from_str, gauges_from_str};
use freight_world::consist_rules::{self, Car, RuleIssue, RuleParams, Severity};
use freight_world::container::{ContainerLocation, ContainerSpec, ContainerState};
use freight_world::wagon::{WagonSpec, WagonState, WagonStatus};
use rail_core::ErrorCode;
use rail_runcalc::dynamics::TrainSummary;
use rail_runcalc::{
    Category, Consist, CurvePoint, InstanceId, PerfCurve, Resistance, Slot, Stock, TonnageRating, Traction,
    TrainDyn, TypeId, UnitInstance, VehicleType,
};
use rail_store::edit::RowEdit;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value as Json};
use std::collections::BTreeMap;

pub(crate) fn err(n: u16, msg: impl Into<String>) -> ApiError {
    ApiError::new(ErrorCode::new("VEH", n), msg)
}

fn db(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(ErrorCode::new("DB", 21), "車両のデータを読み込めません").with_detail(e.to_string())
}

/// 車両形式の入出力（画面・保存の形）。曲線は `[速度 km/h, 値]` の並び。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TypeDto {
    pub name: String,
    /// emu・dmu・loco・coach・wagon・high_speed
    pub category: String,
    pub max_speed_kmh: f64,
    pub cars: u32,
    pub car_length_m: f64,
    pub empty_mass_t: f64,
    pub capacity: u32,
    pub mass_per_pax_kg: f64,
    pub max_payload_t: f64,
    pub gamma: f64,
    pub res_a: f64,
    pub res_b: f64,
    pub res_c: f64,
    pub tunnel_factor: f64,
    /// none・accel（km/h/s）・force（kN）
    pub traction: String,
    pub traction_curve: Vec<[f64; 2]>,
    /// 常用最大減速度 [km/h/s]
    pub brake_curve: Vec<[f64; 2]>,
    pub emergency_decel_kmhps: f64,
    /// 軌間 [mm]
    pub gauges: Vec<u16>,
    /// 電化方式（線路と同じ表現：dc1500・ac20000_50 など）
    pub power: Vec<String>,
    pub diesel: bool,
    /// dc_ac・ac_frequency・ac_phase
    pub dead_sections: Vec<String>,
    /// 牽引定数 `[勾配 ‰, 重量 t]`
    pub tonnage: Vec<[f64; 2]>,
    pub coupler: String,
    /// 外形の高さ [m]（車両限界、CR-11）
    #[serde(default = "default_height_m")]
    pub height_m: f64,
    /// 外形の幅 [m]
    #[serde(default = "default_width_m")]
    pub width_m: f64,
    /// 1両の軸数
    #[serde(default = "default_axles")]
    pub axles: u32,
}

fn default_height_m() -> f64 {
    rail_runcalc::vehicle::DEFAULT_HEIGHT_M
}
fn default_width_m() -> f64 {
    rail_runcalc::vehicle::DEFAULT_WIDTH_M
}
fn default_axles() -> u32 {
    rail_runcalc::vehicle::DEFAULT_AXLES
}

fn category_from(s: &str) -> Option<Category> {
    Some(match s {
        "emu" => Category::Emu,
        "dmu" => Category::Dmu,
        "loco" => Category::Loco,
        "coach" => Category::Coach,
        "wagon" => Category::Wagon,
        "high_speed" => Category::HighSpeed,
        _ => return None,
    })
}

fn curve(points: &[[f64; 2]]) -> PerfCurve {
    PerfCurve {
        points: points
            .iter()
            .map(|p| CurvePoint { v_kmh: p[0], y: p[1] })
            .collect(),
    }
}

fn input_err(field: &str, msg: impl Into<String>) -> ApiError {
    let mut e = err(301, msg);
    e.entity_ids = vec![field.to_string()];
    e
}

impl TypeDto {
    /// 計算用の形式に変換し、入力を検証する（T-301）。誤りはまとめて E-VEH-301。
    pub fn to_vehicle(&self) -> ApiResult<VehicleType> {
        let category =
            category_from(&self.category).ok_or_else(|| input_err("category", "区分が正しくありません"))?;
        let traction = match self.traction.as_str() {
            "none" => None,
            "accel" => Some(Traction::Accel(curve(&self.traction_curve))),
            "force" => Some(Traction::Force(curve(&self.traction_curve))),
            _ => return Err(input_err("traction", "加速性能の種類が正しくありません")),
        };
        let gauges = if self.gauges.is_empty() {
            // 空は検証で「1つ以上選ぶ」と伝える
            rail_track::GaugeSet::of(&[])
        } else {
            gauges_from_str(
                &self
                    .gauges
                    .iter()
                    .map(u16::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
            )
            .map_err(|_| input_err("gauges", "対応軌間が正しくありません"))?
        };
        let power = self
            .power
            .iter()
            .map(|p| elec_from_str(p))
            .collect::<ApiResult<Vec<_>>>()
            .map_err(|_| input_err("power", "対応電化が正しくありません"))?;
        let dead_sections = self
            .dead_sections
            .iter()
            .map(|d| dead_from_str(Some(d.clone())).ok().flatten())
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| input_err("dead_sections", "デッドセクションが正しくありません"))?;
        let v = VehicleType {
            name: self.name.trim().to_string(),
            category,
            max_speed_kmh: self.max_speed_kmh,
            cars: self.cars,
            car_length_m: self.car_length_m,
            empty_mass_t: self.empty_mass_t,
            capacity: self.capacity,
            mass_per_pax_kg: self.mass_per_pax_kg,
            max_payload_t: self.max_payload_t,
            gamma: self.gamma,
            resistance: Resistance {
                a: self.res_a,
                b: self.res_b,
                c: self.res_c,
            },
            tunnel_factor: self.tunnel_factor,
            traction,
            brake: curve(&self.brake_curve),
            emergency_decel_kmhps: self.emergency_decel_kmhps,
            gauges,
            power,
            diesel: self.diesel,
            dead_sections,
            tonnage: self
                .tonnage
                .iter()
                .map(|t| TonnageRating {
                    grade_permil: t[0],
                    tonnes: t[1],
                })
                .collect(),
            coupler: self.coupler.trim().to_string(),
            height_m: self.height_m,
            width_m: self.width_m,
            axles: self.axles,
        };
        let issues = v.validate();
        if !issues.is_empty() {
            let mut e = err(
                301,
                issues
                    .iter()
                    .map(|i| i.message.as_str())
                    .collect::<Vec<_>>()
                    .join("。"),
            );
            e.entity_ids = issues.iter().map(|i| i.field.to_string()).collect();
            e.entity_ids.dedup();
            return Err(e);
        }
        Ok(v)
    }
}

/// 編成の保存の形。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NamedConsist {
    pub name: String,
    pub consist: Consist,
}

/// 読み込んだ車両のデータ。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StockData {
    pub types: BTreeMap<TypeId, TypeDto>,
    pub units: BTreeMap<InstanceId, UnitInstance>,
    pub consists: BTreeMap<i64, NamedConsist>,
    /// 貨車形式の貨物の項目（FT-301、貨物拡張スキーマ v5）
    pub wagon_specs: BTreeMap<TypeId, WagonSpec>,
    /// 貨車個体の状態（行がなければ空車・置き場所なし）
    pub wagons: BTreeMap<InstanceId, WagonState>,
    /// コンテナ形式（FT-302、貨物拡張スキーマ v6）
    pub container_types: BTreeMap<i64, ContainerTypeRec>,
    /// コンテナ個体
    pub containers: BTreeMap<i64, ContainerRec>,
}

/// コンテナ形式（名前と貨物の項目）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ContainerTypeRec {
    pub id: i64,
    pub name: String,
    pub spec: ContainerSpec,
}

/// コンテナ個体。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ContainerRec {
    pub id: i64,
    pub type_id: i64,
    pub number: String,
    pub state: ContainerState,
}

const STOCK_TABLES: [(&str, &[&str]); 10] = [
    ("vehicle_type", &["id"]),
    ("perf_curve", &["vehicle_type_id", "seq"]),
    ("tonnage_rating", &["vehicle_type_id", "seq"]),
    ("unit_instance", &["id"]),
    ("consist", &["id"]),
    ("consist_slot", &["consist_id", "position"]),
    ("f_wagon_type", &["vehicle_type_id"]),
    ("f_wagon", &["unit_id"]),
    ("f_container_type", &["id"]),
    ("f_container", &["id"]),
];

fn obj(v: Json) -> Map<String, Json> {
    match v {
        Json::Object(m) => m,
        _ => Map::new(),
    }
}

/// `f_wagon.status` の値（検索用。正は `state_json`）
pub(crate) fn status_code(s: WagonStatus) -> &'static str {
    match s {
        WagonStatus::Empty => "empty",
        WagonStatus::Loading => "loading",
        WagonStatus::Loaded => "loaded",
        WagonStatus::Unloading => "unloading",
        WagonStatus::Maintenance => "maintenance",
        WagonStatus::Reserved { .. } => "reserved",
    }
}

fn join(v: &[String]) -> String {
    v.join(",")
}

fn split(s: &str) -> Vec<String> {
    s.split(',')
        .filter(|x| !x.is_empty())
        .map(str::to_string)
        .collect()
}

impl StockData {
    /// 計算用の形式（検証を通らない形式は除く。保存のときに検証しているので通常は全部）。
    pub fn vehicle_types(&self) -> BTreeMap<TypeId, VehicleType> {
        self.types
            .iter()
            .filter_map(|(id, d)| d.to_vehicle().ok().map(|v| (*id, v)))
            .collect()
    }

    /// 個体が入っている編成。
    pub fn consist_of(&self, unit: InstanceId) -> Option<i64> {
        self.consists
            .iter()
            .find(|(_, c)| c.consist.slots.iter().any(|s| s.unit == unit))
            .map(|(id, _)| *id)
    }

    pub fn to_rows(&self) -> Rows {
        let mut out = Rows::new();
        for (&id, t) in &self.types {
            out.insert(
                ("vehicle_type", vec![id]),
                obj(json!({
                    "id": id, "name": t.name, "category": t.category,
                    "max_speed_kmh": t.max_speed_kmh, "cars": t.cars, "car_length_m": t.car_length_m,
                    "empty_mass_t": t.empty_mass_t, "capacity": t.capacity,
                    "mass_per_pax_kg": t.mass_per_pax_kg, "max_payload_t": t.max_payload_t,
                    "gamma": t.gamma, "res_a": t.res_a, "res_b": t.res_b, "res_c": t.res_c,
                    "tunnel_factor": t.tunnel_factor, "traction": t.traction,
                    "emergency_decel": t.emergency_decel_kmhps,
                    "gauges": t.gauges.iter().map(u16::to_string).collect::<Vec<_>>().join(","),
                    "power": join(&t.power), "diesel": i64::from(t.diesel),
                    "dead_sections": join(&t.dead_sections), "coupler": t.coupler,
                    "height_m": t.height_m, "width_m": t.width_m, "axles": t.axles,
                })),
            );
            let kind_t = if t.traction == "force" { "force" } else { "accel" };
            let mut seq = 0i64;
            let curves = [
                (
                    if t.traction == "none" {
                        &[][..]
                    } else {
                        &t.traction_curve[..]
                    },
                    kind_t,
                ),
                (&t.brake_curve[..], "decel"),
            ];
            for (pts, kind) in curves {
                for p in pts {
                    out.insert(
                        ("perf_curve", vec![id, seq]),
                        obj(json!({"vehicle_type_id": id, "seq": seq, "kind": kind, "v_kmh": p[0], "value": p[1]})),
                    );
                    seq += 1;
                }
            }
            for (i, r) in t.tonnage.iter().enumerate() {
                let i = i as i64;
                out.insert(
                    ("tonnage_rating", vec![id, i]),
                    obj(json!({"vehicle_type_id": id, "seq": i, "grade_permil": r[0], "tonnes": r[1]})),
                );
            }
        }
        for (&id, u) in &self.units {
            out.insert(
                ("unit_instance", vec![id]),
                obj(json!({"id": id, "code": u.code, "vehicle_type_id": u.type_id, "odometer_km": u.odometer_km})),
            );
        }
        for (&id, c) in &self.consists {
            out.insert(("consist", vec![id]), obj(json!({"id": id, "name": c.name})));
            for (i, s) in c.consist.slots.iter().enumerate() {
                let i = i as i64;
                out.insert(
                    ("consist_slot", vec![id, i]),
                    obj(json!({
                        "consist_id": id, "position": i, "unit_id": s.unit,
                        "reversed": i64::from(s.reversed), "load_t": s.load_t,
                    })),
                );
            }
        }
        for (&id, w) in &self.wagon_specs {
            out.insert(
                ("f_wagon_type", vec![id]),
                obj(json!({
                    "vehicle_type_id": id, "category": w.category.code(),
                    "spec_json": serde_json::to_string(w).unwrap_or_default(),
                })),
            );
        }
        for (&id, t) in &self.container_types {
            out.insert(
                ("f_container_type", vec![id]),
                obj(json!({
                    "id": id, "name": t.name,
                    "spec_json": serde_json::to_string(&t.spec).unwrap_or_default(),
                })),
            );
        }
        for (&id, c) in &self.containers {
            let wagon = match &c.state.location {
                ContainerLocation::OnWagon { wagon, .. } => Some(*wagon),
                _ => None,
            };
            out.insert(
                ("f_container", vec![id]),
                obj(json!({
                    "id": id, "type_id": c.type_id, "number": c.number, "wagon_id": wagon,
                    "state_json": serde_json::to_string(&c.state).unwrap_or_default(),
                })),
            );
        }
        for (&id, w) in &self.wagons {
            out.insert(
                ("f_wagon", vec![id]),
                obj(json!({
                    "unit_id": id, "status": status_code(w.status),
                    "state_json": serde_json::to_string(w).unwrap_or_default(),
                })),
            );
        }
        out
    }
}

/// 保存データから読み込む。
pub fn load(conn: &Connection) -> ApiResult<StockData> {
    let mut d = StockData::default();
    {
        let mut st = conn
            .prepare(
                "SELECT id, name, category, max_speed_kmh, cars, car_length_m, empty_mass_t, capacity,
                        mass_per_pax_kg, max_payload_t, gamma, res_a, res_b, res_c, tunnel_factor, traction,
                        emergency_decel, gauges, power, diesel, dead_sections, coupler, height_m, width_m, axles
                 FROM vehicle_type ORDER BY id",
            )
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                let gauges: String = r.get(17)?;
                Ok((
                    r.get::<_, i64>(0)?,
                    TypeDto {
                        name: r.get(1)?,
                        category: r.get(2)?,
                        max_speed_kmh: r.get(3)?,
                        cars: r.get(4)?,
                        car_length_m: r.get(5)?,
                        empty_mass_t: r.get(6)?,
                        capacity: r.get(7)?,
                        mass_per_pax_kg: r.get(8)?,
                        max_payload_t: r.get(9)?,
                        gamma: r.get(10)?,
                        res_a: r.get(11)?,
                        res_b: r.get(12)?,
                        res_c: r.get(13)?,
                        tunnel_factor: r.get(14)?,
                        traction: r.get(15)?,
                        traction_curve: vec![],
                        brake_curve: vec![],
                        emergency_decel_kmhps: r.get(16)?,
                        gauges: gauges.split(',').filter_map(|x| x.trim().parse().ok()).collect(),
                        power: split(&r.get::<_, String>(18)?),
                        diesel: r.get::<_, i64>(19)? != 0,
                        dead_sections: split(&r.get::<_, String>(20)?),
                        tonnage: vec![],
                        coupler: r.get(21)?,
                        height_m: r.get(22)?,
                        width_m: r.get(23)?,
                        axles: r.get(24)?,
                    },
                ))
            })
            .map_err(db)?;
        for x in rows {
            let (id, t) = x.map_err(db)?;
            d.types.insert(id, t);
        }
    }
    {
        let mut st = conn
            .prepare(
                "SELECT vehicle_type_id, kind, v_kmh, value FROM perf_curve ORDER BY vehicle_type_id, seq",
            )
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, f64>(2)?,
                    r.get::<_, f64>(3)?,
                ))
            })
            .map_err(db)?;
        for x in rows {
            let (id, kind, v, y) = x.map_err(db)?;
            if let Some(t) = d.types.get_mut(&id) {
                if kind == "decel" {
                    t.brake_curve.push([v, y]);
                } else {
                    t.traction_curve.push([v, y]);
                }
            }
        }
    }
    {
        let mut st = conn
            .prepare("SELECT vehicle_type_id, grade_permil, tonnes FROM tonnage_rating ORDER BY vehicle_type_id, seq")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?, r.get::<_, f64>(2)?))
            })
            .map_err(db)?;
        for x in rows {
            let (id, g, t) = x.map_err(db)?;
            if let Some(ty) = d.types.get_mut(&id) {
                ty.tonnage.push([g, t]);
            }
        }
    }
    {
        let mut st = conn
            .prepare("SELECT id, code, vehicle_type_id, odometer_km FROM unit_instance ORDER BY id")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok(UnitInstance {
                    id: r.get(0)?,
                    code: r.get(1)?,
                    type_id: r.get(2)?,
                    odometer_km: r.get(3)?,
                })
            })
            .map_err(db)?;
        for x in rows {
            let u = x.map_err(db)?;
            d.units.insert(u.id, u);
        }
    }
    {
        let mut st = conn
            .prepare("SELECT id, name FROM consist ORDER BY id")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .map_err(db)?;
        for x in rows {
            let (id, name) = x.map_err(db)?;
            d.consists.insert(
                id,
                NamedConsist {
                    name,
                    consist: Consist::default(),
                },
            );
        }
        let mut st = conn
            .prepare("SELECT consist_id, unit_id, reversed, load_t FROM consist_slot ORDER BY consist_id, position")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, f64>(3)?,
                ))
            })
            .map_err(db)?;
        for x in rows {
            let (cid, unit, rev, load_t) = x.map_err(db)?;
            if let Some(c) = d.consists.get_mut(&cid) {
                c.consist.slots.push(Slot {
                    unit,
                    reversed: rev != 0,
                    load_t,
                });
            }
        }
    }
    {
        // 貨車（FT-301）。形式・個体がなくなった行は読まない（次の編集で消える）
        let mut st = conn
            .prepare("SELECT vehicle_type_id, spec_json FROM f_wagon_type ORDER BY vehicle_type_id")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .map_err(db)?;
        for x in rows {
            let (id, j) = x.map_err(db)?;
            if d.types.contains_key(&id) {
                d.wagon_specs.insert(id, serde_json::from_str(&j).map_err(db)?);
            }
        }
        let mut st = conn
            .prepare("SELECT id, name, spec_json FROM f_container_type ORDER BY id")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(db)?;
        for x in rows {
            let (id, name, j) = x.map_err(db)?;
            d.container_types.insert(
                id,
                ContainerTypeRec {
                    id,
                    name,
                    spec: serde_json::from_str(&j).map_err(db)?,
                },
            );
        }
        let mut st = conn
            .prepare("SELECT id, type_id, number, state_json FROM f_container ORDER BY id")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })
            .map_err(db)?;
        for x in rows {
            let (id, type_id, number, j) = x.map_err(db)?;
            d.containers.insert(
                id,
                ContainerRec {
                    id,
                    type_id,
                    number,
                    state: serde_json::from_str(&j).map_err(db)?,
                },
            );
        }
        let mut st = conn
            .prepare("SELECT unit_id, state_json FROM f_wagon ORDER BY unit_id")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .map_err(db)?;
        for x in rows {
            let (id, j) = x.map_err(db)?;
            if d.units.contains_key(&id) {
                d.wagons.insert(id, serde_json::from_str(&j).map_err(db)?);
            }
        }
    }
    Ok(d)
}

/// 差分（元に戻せる操作）を作る。
pub fn changes(label: impl Into<String>, old: &StockData, new: &StockData) -> RowEdit {
    let tables: &TableList = &STOCK_TABLES;
    RowEdit::new(label, diff_tables(tables, &old.to_rows(), &new.to_rows()))
}

/// 書き込みスレッドで車両のデータを読み込んで `f` で変え、差分を1つの元に戻せる操作として記録する。
pub fn edit<R: Send + 'static>(
    w: &crate::Writer,
    f: impl FnOnce(&mut StockData) -> ApiResult<(String, R)> + Send + 'static,
) -> ApiResult<R> {
    w.call(move |st| {
        let s = st.store.as_mut().ok_or_else(crate::writer::no_project)?;
        let old = load(s.conn())?;
        let mut new = old.clone();
        let (label, r) = f(&mut new)?;
        let e = changes(label, &old, &new);
        if !e.changes.is_empty() {
            st.history.execute(s, Box::new(e))?;
        }
        Ok(r)
    })?
}

fn next_key<T>(m: &BTreeMap<i64, T>) -> i64 {
    m.keys().next_back().copied().unwrap_or(0) + 1
}

// ---- 画面に返す形 ----

#[derive(Debug, Clone, Serialize)]
pub struct TypeView {
    pub id: TypeId,
    pub data: TypeDto,
    pub length_m: f64,
    pub rated_mass_t: f64,
    pub payload_limit_t: f64,
    pub units: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct UnitView {
    pub id: InstanceId,
    pub code: String,
    pub type_id: TypeId,
    pub type_name: String,
    pub category: String,
    pub consist_id: Option<i64>,
    pub odometer_km: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SlotView {
    pub unit: InstanceId,
    pub code: String,
    pub type_id: TypeId,
    pub type_name: String,
    pub category: String,
    pub reversed: bool,
    pub load_t: f64,
    pub length_m: f64,
    pub payload_limit_t: f64,
    /// 貨車の区分の記号（タキ・コキ など。貨車でなければ None）
    pub symbol: Option<&'static str>,
    /// 積んでいる危険物の区分（FT-305）
    pub hazmat: Option<String>,
    /// 規則の違反がある（エラー）
    pub violation: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConsistView {
    pub id: i64,
    pub name: String,
    pub slots: Vec<SlotView>,
    /// 走れる編成の概要（動力車がない・誤りがあると None）
    pub summary: Option<TrainSummary>,
    pub issues: Vec<String>,
    /// 連結順序の規則の違反（FT-303・FT-305）
    pub rules: Vec<RuleIssue>,
    /// 換算両数（FT-304）
    pub conversion: f64,
    /// 外形の高さ（積んだコンテナを含む）[m] と、通れる線路の建築限界（FT-307）
    pub height_m: Option<f64>,
    pub clearance: Option<&'static str>,
}

/// 品目の既定のカタログ（危険物の区分を引く。上書きは危険物の区分を変えない）。
pub fn builtin_catalog() -> Option<&'static freight_world::catalog::Catalog> {
    static C: std::sync::OnceLock<Option<freight_world::catalog::Catalog>> = std::sync::OnceLock::new();
    C.get_or_init(|| freight_world::catalog::Catalog::builtin().ok())
        .as_ref()
}

/// 編成の並びを連結順序の規則の入力にする。
pub fn cars_of(d: &StockData, c: &Consist) -> Vec<Car> {
    let cat = builtin_catalog();
    let hazmat_of = |product: &str| {
        cat.and_then(|c| c.products.get(product))
            .and_then(|p| p.hazmat.clone())
    };
    c.slots
        .iter()
        .map(|s| {
            let u = d.units.get(&s.unit);
            let ty = u.and_then(|u| d.types.get(&u.type_id));
            let loco = ty.is_some_and(|t| t.category != "wagon");
            let category = u.and_then(|u| d.wagon_specs.get(&u.type_id)).map(|w| w.category);
            let mut hazmat = d
                .wagons
                .get(&s.unit)
                .and_then(|w| w.load.as_ref())
                .and_then(|l| hazmat_of(&l.product));
            if hazmat.is_none() {
                let keep = &RuleParams::default().keep_from_loco;
                let mut hs: Vec<String> = d
                    .containers
                    .values()
                    .filter(|x| matches!(x.state.location, ContainerLocation::OnWagon { wagon, .. } if wagon == s.unit))
                    .filter_map(|x| x.state.load.as_ref().and_then(|l| hazmat_of(&l.product)))
                    .collect();
                hs.sort();
                hazmat = hs
                    .iter()
                    .find(|h| keep.contains(h))
                    .cloned()
                    .or_else(|| hs.into_iter().next());
            }
            Car {
                loco,
                category,
                hazmat,
                gross_t: ty.map_or(0.0, |t| t.empty_mass_t) + s.load_t.max(0.0),
            }
        })
        .collect()
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct StockView {
    pub types: Vec<TypeView>,
    pub units: Vec<UnitView>,
    pub consists: Vec<ConsistView>,
}

/// 画面用の一覧を作る。
pub fn view_of(d: &StockData) -> StockView {
    let vt = d.vehicle_types();
    let stock = Stock {
        types: &vt,
        units: &d.units,
    };
    let types = d
        .types
        .iter()
        .map(|(&id, t)| {
            let v = vt.get(&id);
            TypeView {
                id,
                data: t.clone(),
                length_m: v.map_or(0.0, VehicleType::length_m),
                rated_mass_t: v.map_or(0.0, VehicleType::rated_mass_t),
                payload_limit_t: v.map_or(0.0, VehicleType::payload_limit_t),
                units: d.units.values().filter(|u| u.type_id == id).count(),
            }
        })
        .collect();
    let name_of = |type_id: TypeId| {
        d.types
            .get(&type_id)
            .map(|t| (t.name.clone(), t.category.clone()))
    };
    let units = d
        .units
        .values()
        .map(|u| {
            let (type_name, category) = name_of(u.type_id).unwrap_or_default();
            UnitView {
                id: u.id,
                code: u.code.clone(),
                type_id: u.type_id,
                type_name,
                category,
                consist_id: d.consist_of(u.id),
                odometer_km: u.odometer_km,
            }
        })
        .collect();
    let consists = d
        .consists
        .iter()
        .map(|(&id, c)| {
            let slots = c
                .consist
                .slots
                .iter()
                .map(|s| {
                    let u = d.units.get(&s.unit);
                    let type_id = u.map_or(0, |u| u.type_id);
                    let (type_name, category) = name_of(type_id).unwrap_or_default();
                    let v = vt.get(&type_id);
                    SlotView {
                        unit: s.unit,
                        code: u.map(|u| u.code.clone()).unwrap_or_default(),
                        type_id,
                        type_name,
                        category,
                        reversed: s.reversed,
                        load_t: s.load_t,
                        length_m: v.map_or(0.0, VehicleType::length_m),
                        payload_limit_t: v.map_or(0.0, VehicleType::payload_limit_t),
                        symbol: d.wagon_specs.get(&type_id).map(|w| w.category.symbol()),
                        hazmat: None,
                        violation: false,
                    }
                })
                .collect::<Vec<SlotView>>();
            let dynm = TrainDyn::new(&c.consist, &stock);
            let height_m = dynm
                .as_ref()
                .ok()
                .map(|t| crate::containers::consist_compat(d, &c.consist, t).height_m);
            let (summary, issues) = match dynm {
                Ok(t) => (Some(t.summary()), vec![]),
                Err(is) => (None, is.iter().map(ToString::to_string).collect()),
            };
            let cars = cars_of(d, &c.consist);
            let rules = consist_rules::check(&cars, &RuleParams::default());
            let slots: Vec<SlotView> = slots
                .into_iter()
                .enumerate()
                .map(|(i, mut sv): (usize, SlotView)| {
                    sv.hazmat = cars.get(i).and_then(|x| x.hazmat.clone());
                    sv.violation = rules
                        .iter()
                        .any(|r| r.severity == Severity::Error && r.positions.contains(&i));
                    sv
                })
                .collect();
            ConsistView {
                id,
                name: c.name.clone(),
                slots,
                summary,
                issues,
                conversion: crate::timetable::conversion_of(d, id),
                height_m,
                clearance: height_m.map(crate::containers::clearance_for),
                rules,
            }
        })
        .collect();
    StockView {
        types,
        units,
        consists,
    }
}

/// 一覧（プロジェクトがなければ空）。
pub fn view(w: &crate::Writer) -> ApiResult<StockView> {
    w.call(|st| match st.store.as_ref() {
        None => Ok(StockView::default()),
        Some(s) => Ok(view_of(&load(s.conn())?)),
    })?
}

// ---- 操作 ----

/// 形式を追加（`id` が None）または変更する。返り値は形式の ID。
pub fn save_type(d: &mut StockData, id: Option<TypeId>, t: TypeDto) -> ApiResult<(String, TypeId)> {
    t.to_vehicle()?;
    let t = TypeDto {
        name: t.name.trim().to_string(),
        coupler: t.coupler.trim().to_string(),
        ..t
    };
    match id {
        None => {
            let id = next_key(&d.types);
            let label = format!("車両形式「{}」の追加", t.name);
            d.types.insert(id, t);
            Ok((label, id))
        }
        Some(id) => {
            if !d.types.contains_key(&id) {
                return Err(err(303, format!("形式 {id} がありません")));
            }
            let label = format!("車両形式「{}」の変更", t.name);
            let wagon = t.category == "wagon";
            if !wagon {
                let carrying = d.units.values().filter(|u| u.type_id == id).find(|u| {
                    d.containers.values().any(|x| {
                        matches!(
                            x.state.location,
                            ContainerLocation::OnWagon { wagon: w, .. } if w == u.id
                        )
                    })
                });
                if let Some(u) = carrying {
                    return Err(err(
                        307,
                        format!(
                            "個体「{}」にコンテナが載っているので、貨車以外へ変えられません",
                            u.code
                        ),
                    ));
                }
            }
            let mut next = d.clone();
            if let Some(slot) = next.types.get_mut(&id) {
                *slot = t;
            }
            if !wagon {
                next.wagon_specs.remove(&id);
                next.wagons
                    .retain(|uid, _| next.units.get(uid).is_none_or(|u| u.type_id != id));
            } else {
                crate::containers::restow_all(&mut next).map_err(|e| err(307, e.message_ja))?;
            }
            *d = next;
            Ok((label, id))
        }
    }
}

pub fn delete_type(d: &mut StockData, id: TypeId) -> ApiResult<(String, ())> {
    let t = d
        .types
        .get(&id)
        .ok_or_else(|| err(303, format!("形式 {id} がありません")))?;
    let n = d.units.values().filter(|u| u.type_id == id).count();
    if n > 0 {
        return Err(err(
            302,
            format!(
                "形式「{}」には個体が {n} 両あります。先に個体を消してください",
                t.name
            ),
        ));
    }
    let label = format!("車両形式「{}」の削除", t.name);
    d.types.remove(&id);
    d.wagon_specs.remove(&id);
    Ok((label, ()))
}

/// 個体の追加：番号は `prefix` ＋ 連番（`start` から `count` 個）。
#[derive(Debug, Clone, Deserialize)]
pub struct AddUnitsInput {
    pub type_id: TypeId,
    pub prefix: String,
    pub start: u32,
    pub count: u32,
}

pub fn add_units(d: &mut StockData, i: AddUnitsInput) -> ApiResult<(String, Vec<InstanceId>)> {
    let t = d
        .types
        .get(&i.type_id)
        .ok_or_else(|| err(303, format!("形式 {} がありません", i.type_id)))?;
    if i.count == 0 || i.count > 200 {
        return Err(err(305, "一度に追加できるのは 1〜200 個です"));
    }
    // 末尾の空白は番号との区切りとして残す
    let prefix = i.prefix.trim_start();
    if prefix.chars().count() > 20 {
        return Err(err(305, "番号の頭は 20 文字までです"));
    }
    let label = format!("「{}」の個体 {} 個の追加", t.name, i.count);
    let mut ids = Vec::new();
    for k in 0..i.count {
        let id = next_key(&d.units);
        let code = format!("{prefix}{}", u64::from(i.start) + u64::from(k));
        d.units.insert(
            id,
            UnitInstance {
                id,
                code,
                type_id: i.type_id,
                odometer_km: 0.0,
            },
        );
        ids.push(id);
    }
    Ok((label, ids))
}

pub fn rename_unit(d: &mut StockData, id: InstanceId, code: String) -> ApiResult<(String, ())> {
    let code = code.trim().to_string();
    if code.is_empty() || code.chars().count() > 30 {
        return Err(err(305, "番号は 1〜30 文字にしてください"));
    }
    let u = d
        .units
        .get_mut(&id)
        .ok_or_else(|| err(303, format!("個体 {id} がありません")))?;
    let label = format!("個体「{}」を「{code}」に変更", u.code);
    u.code = code;
    Ok((label, ()))
}

pub fn delete_units(d: &mut StockData, ids: Vec<InstanceId>) -> ApiResult<(String, ())> {
    for id in &ids {
        let u = d
            .units
            .get(id)
            .ok_or_else(|| err(303, format!("個体 {id} がありません")))?;
        if let Some(c) = d.consist_of(*id) {
            let name = d.consists.get(&c).map(|c| c.name.clone()).unwrap_or_default();
            return Err(err(
                302,
                format!(
                    "個体「{}」は編成「{name}」に入っています。先に編成から外してください",
                    u.code
                ),
            ));
        }
    }
    for id in &ids {
        d.units.remove(id);
        d.wagons.remove(id);
    }
    // 消した貨車に載っていたコンテナは降ろす（置き場所なし）
    for c in d.containers.values_mut() {
        if matches!(c.state.location, ContainerLocation::OnWagon { wagon, .. } if ids.contains(&wagon)) {
            c.state.location = ContainerLocation::Unplaced;
        }
    }
    Ok((format!("個体 {} 個の削除", ids.len()), ()))
}

/// 編成の保存（追加・変更）。並べ替え・向き・積載・車両の出し入れはすべて、並び全体を渡して行う。
#[derive(Debug, Clone, Deserialize)]
pub struct ConsistInput {
    pub id: Option<i64>,
    pub name: String,
    pub slots: Vec<Slot>,
}

fn check_consist(d: &StockData, id: Option<i64>, name: &str, c: &Consist) -> ApiResult<()> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 40 {
        return Err(err(304, "編成名は 1〜40 文字にしてください"));
    }
    if c.is_empty() {
        return Err(err(304, "編成に車両がありません"));
    }
    for s in &c.slots {
        if let Some(other) = d.consist_of(s.unit).filter(|o| Some(*o) != id) {
            let code = d.units.get(&s.unit).map(|u| u.code.clone()).unwrap_or_default();
            let on = d.consists.get(&other).map(|c| c.name.clone()).unwrap_or_default();
            return Err(err(
                304,
                format!("個体「{code}」はほかの編成「{on}」に入っています"),
            ));
        }
    }
    let vt = d.vehicle_types();
    let issues = c.validate(
        &Stock {
            types: &vt,
            units: &d.units,
        },
        false,
    );
    if !issues.is_empty() {
        return Err(err(
            304,
            issues
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("。"),
        ));
    }
    Ok(())
}

pub fn save_consist(d: &mut StockData, i: ConsistInput) -> ApiResult<(String, i64)> {
    let c = Consist { slots: i.slots };
    check_consist(d, i.id, &i.name, &c)?;
    let name = i.name.trim().to_string();
    let (label, id) = match i.id {
        None => (format!("編成「{name}」の作成"), next_key(&d.consists)),
        Some(id) => {
            if !d.consists.contains_key(&id) {
                return Err(err(303, format!("編成 {id} がありません")));
            }
            (format!("編成「{name}」の変更"), id)
        }
    };
    d.consists.insert(id, NamedConsist { name, consist: c });
    Ok((label, id))
}

fn get_consist(d: &StockData, id: i64) -> ApiResult<NamedConsist> {
    d.consists
        .get(&id)
        .cloned()
        .ok_or_else(|| err(303, format!("編成 {id} がありません")))
}

pub fn delete_consist(d: &mut StockData, id: i64) -> ApiResult<(String, ())> {
    let c = get_consist(d, id)?;
    d.consists.remove(&id);
    Ok((format!("編成「{}」の解散", c.name), ()))
}

/// 解結（VEH-013）：先頭から `at` 個体の後ろで切り離し、後ろ側を新しい編成にする。返り値は新しい編成の ID。
pub fn split_consist(d: &mut StockData, id: i64, at: usize) -> ApiResult<(String, i64)> {
    let c = get_consist(d, id)?;
    let (front, rear) = c
        .consist
        .split_at(at)
        .ok_or_else(|| err(304, "切り離す位置が正しくありません（先頭と最後尾の間）"))?;
    let new_id = next_key(&d.consists);
    let rear_name: String = format!("{}（後）", c.name).chars().take(40).collect();
    d.consists.insert(
        id,
        NamedConsist {
            name: c.name.clone(),
            consist: front,
        },
    );
    d.consists.insert(
        new_id,
        NamedConsist {
            name: rear_name,
            consist: rear,
        },
    );
    Ok((format!("編成「{}」の解結", c.name), new_id))
}

/// 連結（VEH-013）：`other` を `id` の前または後ろにつなぎ、`other` は消える。
pub fn couple_consists(d: &mut StockData, id: i64, other: i64, at_front: bool) -> ApiResult<(String, ())> {
    if id == other {
        return Err(err(304, "同じ編成どうしは連結できません"));
    }
    let a = get_consist(d, id)?;
    let b = get_consist(d, other)?;
    let joined = a.consist.coupled(&b.consist, at_front);
    d.consists.remove(&other);
    if let Err(e) = check_consist(d, Some(id), &a.name, &joined) {
        d.consists.insert(other, b);
        return Err(e);
    }
    d.consists.insert(
        id,
        NamedConsist {
            name: a.name.clone(),
            consist: joined,
        },
    );
    Ok((format!("編成「{}」に「{}」を連結", a.name, b.name), ()))
}

/// 向きの反転（並びと各車両の向き）。
pub fn turn_consist(d: &mut StockData, id: i64) -> ApiResult<(String, ())> {
    let c = get_consist(d, id)?;
    d.consists.insert(
        id,
        NamedConsist {
            name: c.name.clone(),
            consist: c.consist.turned(),
        },
    );
    Ok((format!("編成「{}」の向きを反転", c.name), ()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::stock_presets::presets;

    #[test]
    fn presets_are_valid_and_roundtrip_through_database() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = crate::netmodel::tests::store(&dir);
        let mut h: rail_core::command::History<rail_store::Store> = rail_core::command::History::default();
        let old = load(s.conn()).unwrap();
        assert_eq!(old, StockData::default());
        let mut new = old.clone();
        let mut ids = Vec::new();
        for t in presets() {
            t.to_vehicle()
                .unwrap_or_else(|e| panic!("{}：{}", t.name, e.message_ja));
            ids.push(save_type(&mut new, None, t).unwrap().1);
        }
        let units = add_units(
            &mut new,
            AddUnitsInput {
                type_id: ids[0],
                prefix: "EF ".into(),
                start: 1,
                count: 1,
            },
        )
        .unwrap()
        .1;
        let wagons = add_units(
            &mut new,
            AddUnitsInput {
                type_id: ids[3],
                prefix: "コキ ".into(),
                start: 101,
                count: 10,
            },
        )
        .unwrap()
        .1;
        assert_eq!(new.units[&wagons[9]].code, "コキ 110");
        let mut slots = vec![Slot::new(units[0])];
        slots.extend(wagons.iter().map(|&w| Slot {
            load_t: 20.0,
            ..Slot::new(w)
        }));
        let cid = save_consist(
            &mut new,
            ConsistInput {
                id: None,
                name: "試験列車".into(),
                slots,
            },
        )
        .unwrap()
        .1;
        h.execute(&mut s, Box::new(changes("追加", &old, &new))).unwrap();
        let back = load(s.conn()).unwrap();
        assert_eq!(back, new);
        let v = view_of(&back);
        let c = &v.consists[0];
        assert!(c.issues.is_empty(), "{:?}", c.issues);
        let sm = c.summary.as_ref().unwrap();
        assert_eq!(sm.cars, 11);
        assert!(
            (sm.hauled_t - 10.0 * (18.9 + 20.0)).abs() < 1e-6,
            "{}",
            sm.hauled_t
        );
        assert_eq!(v.units.iter().filter(|u| u.consist_id == Some(cid)).count(), 11);
        // 元に戻すと空
        h.undo(&mut s).unwrap();
        assert_eq!(load(s.conn()).unwrap(), StockData::default());
        h.redo(&mut s).unwrap();
        // 並べ替え（貨車10両の最後尾を先頭へ）は行の変更だけで保存できる
        let mut d = load(s.conn()).unwrap();
        let mut c2 = d.consists[&cid].consist.clone();
        c2 = c2.moved(10, 1).unwrap();
        let before = d.clone();
        save_consist(
            &mut d,
            ConsistInput {
                id: Some(cid),
                name: "試験列車".into(),
                slots: c2.slots.clone(),
            },
        )
        .unwrap();
        h.execute(&mut s, Box::new(changes("並べ替え", &before, &d)))
            .unwrap();
        assert_eq!(load(s.conn()).unwrap().consists[&cid].consist, c2);
    }

    #[test]
    fn operations_and_errors() {
        let mut d = StockData::default();
        let p = presets();
        let ef = save_type(&mut d, None, p[0].clone()).unwrap().1;
        let koki = save_type(&mut d, None, p[3].clone()).unwrap().1;
        // 形式の入力の誤り（E-VEH-301）：項目名が entity_ids に入る
        let mut bad = p[0].clone();
        bad.max_speed_kmh = 0.0;
        bad.gauges.clear();
        let e = save_type(&mut d, None, bad).unwrap_err();
        assert_eq!(e.code, "E-VEH-301");
        assert!(
            e.entity_ids.contains(&"max_speed_kmh".to_string()),
            "{:?}",
            e.entity_ids
        );
        let mut bad = p[0].clone();
        bad.power = vec!["dc999x".into()];
        assert_eq!(
            save_type(&mut d, None, bad).unwrap_err().entity_ids,
            vec!["power"]
        );
        let l = add_units(
            &mut d,
            AddUnitsInput {
                type_id: ef,
                prefix: "EF".into(),
                start: 1,
                count: 2,
            },
        )
        .unwrap()
        .1;
        let w = add_units(
            &mut d,
            AddUnitsInput {
                type_id: koki,
                prefix: "K".into(),
                start: 1,
                count: 4,
            },
        )
        .unwrap()
        .1;
        assert_eq!(delete_type(&mut d, ef).unwrap_err().code, "E-VEH-302");
        let a = save_consist(
            &mut d,
            ConsistInput {
                id: None,
                name: "A".into(),
                slots: vec![Slot::new(l[0]), Slot::new(w[0]), Slot::new(w[1])],
            },
        )
        .unwrap()
        .1;
        // ほかの編成に入っている個体（E-VEH-304）
        let e = save_consist(
            &mut d,
            ConsistInput {
                id: None,
                name: "B".into(),
                slots: vec![Slot::new(w[0])],
            },
        )
        .unwrap_err();
        assert_eq!(e.code, "E-VEH-304");
        // 積みすぎ
        let e = save_consist(
            &mut d,
            ConsistInput {
                id: None,
                name: "B".into(),
                slots: vec![Slot {
                    load_t: 99.0,
                    ..Slot::new(w[2])
                }],
            },
        )
        .unwrap_err();
        assert!(e.message_ja.contains("上限"), "{}", e.message_ja);
        let b = save_consist(
            &mut d,
            ConsistInput {
                id: None,
                name: "B".into(),
                slots: vec![Slot::new(w[2]), Slot::new(w[3])],
            },
        )
        .unwrap()
        .1;
        assert_eq!(delete_units(&mut d, vec![w[0]]).unwrap_err().code, "E-VEH-302");
        // 連結・解結・反転
        couple_consists(&mut d, a, b, false).unwrap();
        assert_eq!(d.consists[&a].consist.units(), vec![l[0], w[0], w[1], w[2], w[3]]);
        assert!(!d.consists.contains_key(&b));
        let rear = split_consist(&mut d, a, 3).unwrap().1;
        assert_eq!(d.consists[&rear].consist.units(), vec![w[2], w[3]]);
        assert_eq!(d.consists[&rear].name, "A（後）");
        assert!(split_consist(&mut d, rear, 2).is_err());
        turn_consist(&mut d, a).unwrap();
        assert_eq!(d.consists[&a].consist.units(), vec![w[1], w[0], l[0]]);
        // 解散すると個体は自由になる
        delete_consist(&mut d, rear).unwrap();
        delete_units(&mut d, vec![w[2], w[3]]).unwrap();
        assert_eq!(
            rename_unit(&mut d, l[1], " ".into()).unwrap_err().code,
            "E-VEH-305"
        );
        rename_unit(&mut d, l[1], "EF 2号".into()).unwrap();
        assert_eq!(d.units[&l[1]].code, "EF 2号");
        assert_eq!(
            add_units(
                &mut d,
                AddUnitsInput {
                    type_id: ef,
                    prefix: "X".into(),
                    start: 1,
                    count: 0
                }
            )
            .unwrap_err()
            .code,
            "E-VEH-305"
        );
        assert_eq!(delete_consist(&mut d, 99).unwrap_err().code, "E-VEH-303");
    }
}
