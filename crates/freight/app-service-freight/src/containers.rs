//! コンテナの形式・個体と、コンテナ車への積付け（FT-302、F06 §2、貨物拡張スキーマ v6）。
//!
//! - 形式：大きさ（12ft・20ft・31ft・40ft）・種類（有蓋・冷蔵・通風・タンク・ばら積み・特殊）・自重・
//!   最大積載・容積・積める品目・持ち主・危険物の可否。
//! - 個体：番号・状態（空・積載）・場所（コンテナ車の上・駅・拠点・未配置。常にちょうど1か所）・積荷。
//! - 積付け：選んだコンテナを貨車の上の後ろに足し、デッキ長・最大積載・荷重のかたよりを検査する
//!   （[`freight_world::container::stow`]）。編成に入っている貨車は、積んだコンテナの総重量を
//!   走行計算の積載にする。
//!
//! - 海上コンテナ（FT-307）：40ft は 40ft 対応のコンテナ車、背高は低床のコンテナ車だけに積める。積んだ
//!   状態の高さは編成の適合条件（[`consist_compat`]）に入り、限界の低い線路を通る経路を作れない。
//!
//! 変更は車両のデータと同じ1つの元に戻せる操作。
//!
//! エラーコード（車両）：
//! - E-VEH-309 コンテナ形式・個体の入力が正しくない
//! - E-VEH-310 コンテナに対する操作ができない（積めない品目・量・状態・積付けの違反）
//! - E-VEH-303 指定した形式・個体・貨車がない
//!
//! trace: FT-302, FT-307

use crate::api::ApiResult;
use crate::stock::{err, load, ContainerRec, ContainerTypeRec, StockData};
use freight_world::catalog::{Catalog, ContainerKind};
use freight_world::container::{
    check_deck, kind_label, loaded_height_m, sample_types, stow, ContainerLocation, ContainerSpec,
    ContainerState, ContainerStatus, StowItem, StowRules,
};
use freight_world::wagon::{CargoLoad, WagonCategory, WagonSpec, WagonStatus};
use rail_runcalc::InstanceId;
use rail_track::{Clearance, VehicleCompat};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

// ---- 画面に返す形 ----

#[derive(Debug, Clone, Serialize)]
pub struct ContainerTypeView {
    pub id: i64,
    pub name: String,
    pub spec: ContainerSpec,
    pub size_label: &'static str,
    pub kind_label: &'static str,
    pub length_m: f64,
    pub height_m: f64,
    pub count: usize,
    /// 運べる品目（ID・名前）
    pub carries: Vec<(String, String)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ContainerView {
    pub id: i64,
    pub number: String,
    pub type_id: i64,
    pub type_name: String,
    pub size_label: &'static str,
    pub kind_label: &'static str,
    pub status: ContainerStatus,
    pub status_label: &'static str,
    pub location: ContainerLocation,
    pub location_label: String,
    pub load: Option<CargoLoad>,
    pub product_name: Option<String>,
    pub gross_t: f64,
}

/// コンテナ車1両の積付けの様子。
#[derive(Debug, Clone, Serialize)]
pub struct DeckView {
    pub wagon: InstanceId,
    pub code: String,
    pub deck_m: f64,
    pub max_payload_t: f64,
    pub used_m: f64,
    pub gross_t: f64,
    pub offset_m: f64,
    /// 載っているコンテナ（前から、ID・番号・前端の位置・長さ）
    pub items: Vec<(i64, String, f64, f64)>,
    /// 編成の中なら「編成名 n 両目」
    pub consist_label: Option<String>,
    /// デッキの高さ [m]・40ft 対応・低床（FT-307）
    pub deck_height_m: f64,
    pub ft40_ok: bool,
    pub low_floor: bool,
    /// 積んだ状態の高さ（肩の余裕を含む）[m] と、通れる線路の建築限界（空なら None）
    pub loaded_height_m: Option<f64>,
    pub clearance: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ContainersView {
    pub types: Vec<ContainerTypeView>,
    pub containers: Vec<ContainerView>,
    pub decks: Vec<DeckView>,
    pub sizes: Vec<(&'static str, &'static str, f64)>,
    pub kinds: Vec<(ContainerKind, &'static str)>,
    pub products: Vec<(String, String)>,
}

fn kinds() -> Vec<(ContainerKind, &'static str)> {
    use ContainerKind as K;
    [K::Dry, K::Reefer, K::Ventilated, K::Tank, K::Bulk, K::Special]
        .into_iter()
        .map(|k| (k, kind_label(k)))
        .collect()
}

/// コンテナ車（区分がコンテナ車の貨車）のデッキ長・最大積載。
fn deck_of(d: &StockData, wagon: InstanceId) -> Option<(f64, f64)> {
    let spec = container_wagon(d, wagon)?;
    let u = d.units.get(&wagon)?;
    let t = d.types.get(&u.type_id)?;
    Some((spec.deck_m.unwrap_or(20.0), t.max_payload_t))
}

/// コンテナ車の設定（コンテナ車でなければ None）。
fn container_wagon(d: &StockData, wagon: InstanceId) -> Option<&WagonSpec> {
    let u = d.units.get(&wagon)?;
    d.wagon_specs
        .get(&u.type_id)
        .filter(|s| s.category == WagonCategory::Container)
}

/// 編成の貨車に載っているコンテナの、積んだ状態の高さ（肩の余裕を含む）[m]。
fn heights_in<'a>(
    d: &'a StockData,
    c: &rail_runcalc::Consist,
) -> impl Iterator<Item = (f64, InstanceId, &'a ContainerRec)> {
    let units: BTreeSet<InstanceId> = c.slots.iter().map(|s| s.unit).collect();
    d.containers.values().filter_map(move |x| {
        let ContainerLocation::OnWagon { wagon, .. } = x.state.location else {
            return None;
        };
        if !units.contains(&wagon) {
            return None;
        }
        let t = d.container_types.get(&x.type_id)?;
        Some((loaded_height_m(&t.spec, container_wagon(d, wagon)?), wagon, x))
    })
}

/// 編成の適合条件（経路探索・限界の照査用）。車両の外形に、積んだコンテナの高さを加える（FT-307）。
pub(crate) fn consist_compat(
    d: &StockData,
    c: &rail_runcalc::Consist,
    t: &rail_runcalc::TrainDyn,
) -> VehicleCompat {
    let mut v = t.compat();
    v.height_m = heights_in(d, c).map(|x| x.0).fold(v.height_m, f64::max);
    v
}

/// 建築限界の高さを超えるコンテナの説明（最も高いもの）。
pub(crate) fn height_detail(d: &StockData, c: &rail_runcalc::Consist, at: Clearance) -> Option<String> {
    let (h, unit, x) = heights_in(d, c)
        .filter(|x| x.0 > at.height_m() + 1e-9)
        .max_by(|a, b| a.0.total_cmp(&b.0).then(b.2.id.cmp(&a.2.id)))?;
    let size = d
        .container_types
        .get(&x.type_id)
        .map_or("", |t| t.spec.size_label());
    let code = d.units.get(&unit).map_or("?", |u| u.code.as_str());
    Some(format!(
        "{code} に積んだ {size} コンテナ {} の高さ {h:.2} m が、建築限界「{}」の {:.2} m を超えます。",
        x.number,
        at.label_ja(),
        at.height_m()
    ))
}

/// 高さ `h` で通れる、最も小さい建築限界の説明。
pub(crate) fn clearance_for(h: f64) -> &'static str {
    if h <= Clearance::Reduced.height_m() + 1e-9 {
        "狭小（トンネル）も通れる"
    } else if h <= Clearance::Standard.height_m() + 1e-9 {
        "標準以上だけ"
    } else if h <= Clearance::Large.height_m() + 1e-9 {
        "大型だけ"
    } else {
        "通れる線路がない"
    }
}

fn on_wagon(d: &StockData, wagon: InstanceId) -> Vec<&ContainerRec> {
    let mut v: Vec<&ContainerRec> = d
        .containers
        .values()
        .filter(|c| matches!(c.state.location, ContainerLocation::OnWagon { wagon: w, .. } if w == wagon))
        .collect();
    v.sort_by_key(|c| match c.state.location {
        ContainerLocation::OnWagon { slot, .. } => slot,
        _ => 0,
    });
    v
}

fn gross(d: &StockData, c: &ContainerRec) -> f64 {
    d.container_types
        .get(&c.type_id)
        .map_or(0.0, |t| c.state.gross_t(&t.spec))
}

fn consist_label(d: &StockData, unit: InstanceId) -> Option<String> {
    d.consists.values().find_map(|c| {
        c.consist
            .slots
            .iter()
            .position(|s| s.unit == unit)
            .map(|p| format!("{} {} 両目", c.name, p + 1))
    })
}

fn location_label(d: &StockData, l: &ContainerLocation) -> String {
    match l {
        ContainerLocation::Unplaced => "未配置".into(),
        ContainerLocation::OnWagon { wagon, slot, .. } => {
            let code = d.units.get(wagon).map(|u| u.code.as_str()).unwrap_or("?");
            format!("{code} の {} 個目", slot + 1)
        }
        ContainerLocation::AtStation { station } => format!("駅 {station}"),
        ContainerLocation::AtSite { site } => format!("拠点 {site}"),
    }
}

pub fn view_of(d: &StockData, c: &Catalog) -> ContainersView {
    let types = d
        .container_types
        .values()
        .map(|t| ContainerTypeView {
            id: t.id,
            name: t.name.clone(),
            size_label: t.spec.size_label(),
            kind_label: kind_label(t.spec.kind),
            length_m: t.spec.length_m(),
            height_m: t.spec.height_m(),
            count: d.containers.values().filter(|x| x.type_id == t.id).count(),
            carries: c
                .products
                .values()
                .filter(|p| t.spec.carries(p).is_ok())
                .map(|p| (p.id.clone(), p.name.clone()))
                .collect(),
            spec: t.spec.clone(),
        })
        .collect();
    let containers = d
        .containers
        .values()
        .map(|x| {
            let t = d.container_types.get(&x.type_id);
            ContainerView {
                id: x.id,
                number: x.number.clone(),
                type_id: x.type_id,
                type_name: t.map(|t| t.name.clone()).unwrap_or_default(),
                size_label: t.map_or("", |t| t.spec.size_label()),
                kind_label: t.map_or("", |t| kind_label(t.spec.kind)),
                status: x.state.status,
                status_label: x.state.status.label(),
                location_label: location_label(d, &x.state.location),
                location: x.state.location.clone(),
                product_name: x
                    .state
                    .load
                    .as_ref()
                    .and_then(|l| c.products.get(&l.product))
                    .map(|p| p.name.clone()),
                load: x.state.load.clone(),
                gross_t: gross(d, x),
            }
        })
        .collect();
    let decks = d
        .units
        .keys()
        .filter_map(|&w| {
            let (deck_m, max_payload_t) = deck_of(d, w)?;
            let on = on_wagon(d, w);
            let items: Vec<(i64, String, f64, f64)> = on
                .iter()
                .map(|c| {
                    let start = match c.state.location {
                        ContainerLocation::OnWagon { start_m, .. } => start_m,
                        _ => 0.0,
                    };
                    let len = d
                        .container_types
                        .get(&c.type_id)
                        .map_or(0.0, |t| t.spec.length_m());
                    (c.id, c.number.clone(), start, len)
                })
                .collect();
            let gross_t: f64 = on.iter().map(|c| gross(d, c)).sum();
            let used_m = items.iter().map(|i| i.3).sum::<f64>()
                + StowRules::default().gap_m * items.len().saturating_sub(1) as f64;
            let offset_m = if gross_t > 0.0 {
                on.iter()
                    .zip(&items)
                    .map(|(c, i)| (i.2 + i.3 / 2.0) * gross(d, c))
                    .sum::<f64>()
                    / gross_t
                    - deck_m / 2.0
            } else {
                0.0
            };
            let spec = container_wagon(d, w)?;
            let height = on
                .iter()
                .filter_map(|c| d.container_types.get(&c.type_id))
                .map(|t| loaded_height_m(&t.spec, spec))
                .reduce(f64::max);
            Some(DeckView {
                deck_height_m: spec.deck_height(),
                ft40_ok: spec.ft40_ok,
                low_floor: spec.low_floor(),
                loaded_height_m: height,
                clearance: height.map(clearance_for),
                wagon: w,
                code: d.units.get(&w).map(|u| u.code.clone()).unwrap_or_default(),
                deck_m,
                max_payload_t,
                used_m,
                gross_t,
                offset_m,
                items,
                consist_label: consist_label(d, w),
            })
        })
        .collect();
    ContainersView {
        types,
        containers,
        decks,
        sizes: freight_world::container::ContainerSize::ALL
            .into_iter()
            .map(|s| {
                let code = match s {
                    freight_world::container::ContainerSize::Ft12 => "ft12",
                    freight_world::container::ContainerSize::Ft20 => "ft20",
                    freight_world::container::ContainerSize::Ft31 => "ft31",
                    freight_world::container::ContainerSize::Ft40 => "ft40",
                };
                (code, s.label(), s.length_m())
            })
            .collect(),
        kinds: kinds(),
        products: c
            .products
            .values()
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect(),
    }
}

// ---- 形式 ----

pub fn save_type(
    d: &mut StockData,
    c: &Catalog,
    id: Option<i64>,
    name: &str,
    mut spec: ContainerSpec,
) -> ApiResult<(String, i64)> {
    let name = name.trim().to_string();
    if name.is_empty() || name.chars().count() > 40 {
        return Err(err(309, "コンテナ形式の名前は 1〜40 文字にしてください"));
    }
    if d.container_types
        .values()
        .any(|t| t.name == name && Some(t.id) != id)
    {
        return Err(err(309, format!("コンテナ形式「{name}」はもうあります")));
    }
    spec.products.sort();
    spec.products.dedup();
    let issues = spec.validate(c);
    if !issues.is_empty() {
        let mut e = err(
            309,
            issues
                .iter()
                .map(|(_, m)| m.as_str())
                .collect::<Vec<_>>()
                .join("。"),
        );
        e.entity_ids = issues.iter().map(|(f, _)| f.to_string()).collect();
        e.entity_ids.dedup();
        return Err(e);
    }
    match id {
        Some(id) => {
            let old = d
                .container_types
                .get(&id)
                .ok_or_else(|| err(303, format!("コンテナ形式 {id} がありません")))?;
            // 大きさ・重さが変わると積付けが崩れるので、使っている個体があれば大きさは変えない
            let used = d.containers.values().any(|x| x.type_id == id);
            if used && old.spec.size != spec.size {
                return Err(err(309, "個体のある形式の大きさは変えられません"));
            }
            for x in d.containers.values().filter(|x| x.type_id == id) {
                if let Some(l) = &x.state.load {
                    let ok = c
                        .products
                        .get(&l.product)
                        .is_some_and(|p| spec.can_load(p, l.tonnes).is_ok());
                    if !ok {
                        return Err(err(
                            309,
                            format!("個体「{}」の積荷を、この設定では運べません", x.number),
                        ));
                    }
                }
            }
            let mut next = d.clone();
            next.container_types.insert(
                id,
                ContainerTypeRec {
                    id,
                    name: name.clone(),
                    spec,
                },
            );
            restow_all(&mut next)?;
            *d = next;
            Ok((format!("コンテナ形式「{name}」の変更"), id))
        }
        None => {
            let id = d.container_types.keys().next_back().copied().unwrap_or(0) + 1;
            d.container_types.insert(
                id,
                ContainerTypeRec {
                    id,
                    name: name.clone(),
                    spec,
                },
            );
            Ok((format!("コンテナ形式「{name}」の作成"), id))
        }
    }
}

pub fn delete_type(d: &mut StockData, id: i64) -> ApiResult<(String, ())> {
    let t = d
        .container_types
        .get(&id)
        .ok_or_else(|| err(303, format!("コンテナ形式 {id} がありません")))?;
    let n = d.containers.values().filter(|x| x.type_id == id).count();
    if n > 0 {
        return Err(err(
            309,
            format!("コンテナ形式「{}」の個体が {n} 個あるので消せません", t.name),
        ));
    }
    let label = format!("コンテナ形式「{}」の削除", t.name);
    d.container_types.remove(&id);
    Ok((label, ()))
}

/// 見本のコンテナ形式と低床のコンテナ車の形式（同じ名前がなければ）、12ft 有蓋コンテナ 10 個（未配置）を足す。
pub fn add_samples(d: &mut StockData) -> ApiResult<(String, ())> {
    crate::stock_presets::ensure_low_floor(d)?;
    let mut first = None;
    for (name, spec) in sample_types() {
        let id = match d.container_types.values().find(|t| t.name == name) {
            Some(t) => t.id,
            None => {
                let id = d.container_types.keys().next_back().copied().unwrap_or(0) + 1;
                d.container_types.insert(
                    id,
                    ContainerTypeRec {
                        id,
                        name: name.into(),
                        spec,
                    },
                );
                id
            }
        };
        first.get_or_insert(id);
    }
    if let Some(t) = first {
        let start = d
            .containers
            .values()
            .filter_map(|c| c.number.strip_prefix("CA-")?.parse::<u32>().ok())
            .max()
            .map_or(1, |m| m.saturating_add(1));
        add_containers(d, t, "CA-", start, 10)?;
    }
    Ok(("コンテナの見本の追加".into(), ()))
}

// ---- 個体 ----

pub fn add_containers(
    d: &mut StockData,
    type_id: i64,
    prefix: &str,
    start: u32,
    count: u32,
) -> ApiResult<(String, Vec<i64>)> {
    let t = d
        .container_types
        .get(&type_id)
        .ok_or_else(|| err(303, format!("コンテナ形式 {type_id} がありません")))?;
    if !(1..=500).contains(&count) {
        return Err(err(309, "一度に足せるのは 1〜500 個です"));
    }
    let end = start
        .checked_add(count)
        .ok_or_else(|| err(309, "開始番号が大きすぎます"))?;
    let width = 4;
    let numbers: Vec<String> = (start..end).map(|n| format!("{prefix}{n:0width$}")).collect();
    if let Some(n) = numbers
        .iter()
        .find(|n| d.containers.values().any(|c| &c.number == *n))
    {
        return Err(err(309, format!("番号 {n} はもうあります")));
    }
    let label = format!("{} を {count} 個追加", t.name);
    let mut ids = Vec::new();
    for number in numbers {
        let id = d.containers.keys().next_back().copied().unwrap_or(0) + 1;
        d.containers.insert(
            id,
            ContainerRec {
                id,
                type_id,
                number,
                state: ContainerState::default(),
            },
        );
        ids.push(id);
    }
    Ok((label, ids))
}

pub fn delete_containers(d: &mut StockData, ids: &[i64]) -> ApiResult<(String, ())> {
    let unique: BTreeSet<i64> = ids.iter().copied().collect();
    for id in &unique {
        if !d.containers.contains_key(id) {
            return Err(err(303, format!("コンテナ {id} がありません")));
        }
    }
    let mut next = d.clone();
    let wagons: BTreeSet<InstanceId> = unique
        .iter()
        .filter_map(|id| match next.containers.get(id).map(|c| &c.state.location) {
            Some(ContainerLocation::OnWagon { wagon, .. }) => Some(*wagon),
            _ => None,
        })
        .collect();
    for id in &unique {
        next.containers.remove(id);
    }
    for w in wagons {
        restow(&mut next, w)?;
    }
    *d = next;
    Ok((format!("コンテナ {} 個の削除", unique.len()), ()))
}

/// コンテナに対する操作。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ContainerAction {
    /// 積む（空のコンテナに）
    Load { product: String, tonnes: f64 },
    /// 降ろす（積荷を出す）
    Unload,
    /// コンテナ車に積付ける（選んだ順に後ろへ足す）
    Stow { wagon: InstanceId },
    /// コンテナ車から降ろす（置き場所なし）
    Unstow,
    /// 置き場所（駅・拠点。コンテナ車からは降ろす）
    Place { location: ContainerLocation },
}

/// 貨車 `w` の上のコンテナを、いまの順で積み直す（位置を決め直し、規則を検査し、積載を合わせる）。
fn restow(d: &mut StockData, w: InstanceId) -> ApiResult<()> {
    let ids: Vec<i64> = on_wagon(d, w).iter().map(|c| c.id).collect();
    if ids.is_empty() {
        sync_load(d, w);
        return Ok(());
    }
    let (deck_m, max_t) = deck_of(d, w).ok_or_else(|| err(310, "コンテナ車ではありません"))?;
    // 40ft 対応・低床・種類（FT-307）
    if let Some(spec) = container_wagon(d, w) {
        for c in ids.iter().filter_map(|id| d.containers.get(id)) {
            if let Some(Err(e)) = d
                .container_types
                .get(&c.type_id)
                .map(|t| check_deck(&t.spec, spec))
            {
                let code = d.units.get(&w).map_or("?", |u| u.code.as_str());
                return Err(err(310, format!("{code} に {} は積めません。{e}", c.number)));
            }
        }
    }
    let items: Vec<StowItem> = ids
        .iter()
        .filter_map(|id| d.containers.get(id))
        .map(|c| StowItem {
            length_m: d
                .container_types
                .get(&c.type_id)
                .map_or(0.0, |t| t.spec.length_m()),
            gross_t: gross(d, c),
            start_m: None,
        })
        .collect();
    let code = d.units.get(&w).map(|u| u.code.clone()).unwrap_or_default();
    let plan =
        stow(deck_m, max_t, &items, &StowRules::default()).map_err(|e| err(310, format!("{code}：{e}")))?;
    for (k, id) in ids.iter().enumerate() {
        if let Some(c) = d.containers.get_mut(id) {
            c.state.location = ContainerLocation::OnWagon {
                wagon: w,
                slot: k,
                // 保存の形（JSON）で値が変わらないよう mm に丸める
                start_m: (plan.starts[k] * 1000.0).round() / 1000.0,
            };
        }
    }
    sync_load(d, w);
    Ok(())
}

pub(crate) fn restow_all(d: &mut StockData) -> ApiResult<()> {
    let wagons: BTreeSet<InstanceId> = d
        .containers
        .values()
        .filter_map(|c| match c.state.location {
            ContainerLocation::OnWagon { wagon, .. } => Some(wagon),
            _ => None,
        })
        .collect();
    for w in wagons {
        restow(d, w)?;
    }
    Ok(())
}

/// 貨車 `w` の上に載っているコンテナの総重量 [t]。
pub(crate) fn wagon_gross_t(d: &StockData, w: InstanceId) -> f64 {
    on_wagon(d, w).iter().map(|c| gross(d, c)).sum()
}

/// 編成の中のコンテナ車の積載を、載っているコンテナの総重量に合わせる。
fn sync_load(d: &mut StockData, w: InstanceId) {
    let total = wagon_gross_t(d, w);
    for c in d.consists.values_mut() {
        for s in &mut c.consist.slots {
            if s.unit == w {
                s.load_t = total;
            }
        }
    }
}

/// コンテナ（複数可、選んだ順）に操作を当てる。1つでもできなければ何も変えない。
pub fn act(d: &mut StockData, c: &Catalog, ids: &[i64], a: &ContainerAction) -> ApiResult<(String, ())> {
    let mut uniq: Vec<i64> = Vec::with_capacity(ids.len());
    for &id in ids {
        if !uniq.contains(&id) {
            uniq.push(id);
        }
    }
    if uniq.is_empty() {
        return Err(err(310, "コンテナが選ばれていません"));
    }
    let mut next = d.clone();
    let mut touched: Vec<InstanceId> = Vec::new();
    for id in &uniq {
        let rec = next
            .containers
            .get(id)
            .cloned()
            .ok_or_else(|| err(303, format!("コンテナ {id} がありません")))?;
        let spec = next
            .container_types
            .get(&rec.type_id)
            .map(|t| t.spec.clone())
            .ok_or_else(|| err(303, format!("コンテナ形式 {} がありません", rec.type_id)))?;
        let mut st = rec.state.clone();
        let fail = |m: String| err(310, format!("{}：{m}", rec.number));
        if let ContainerLocation::OnWagon { wagon, .. } = st.location {
            touched.push(wagon);
        }
        match a {
            ContainerAction::Load { product, tonnes } => {
                if st.status != ContainerStatus::Empty {
                    return Err(fail("積載中のコンテナには積めません".into()));
                }
                let p = c
                    .products
                    .get(product)
                    .ok_or_else(|| fail(format!("品目 {product} がありません")))?;
                if !(tonnes.is_finite() && *tonnes > 0.0) {
                    return Err(fail("積む量は 0 より大きくしてください".into()));
                }
                spec.can_load(p, *tonnes)
                    .map_err(|r| fail(r.message_ja().into()))?;
                st.status = ContainerStatus::Loaded;
                st.load = Some(CargoLoad {
                    product: product.clone(),
                    tonnes: *tonnes,
                });
            }
            ContainerAction::Unload => {
                if st.status != ContainerStatus::Loaded {
                    return Err(fail("空のコンテナです".into()));
                }
                st.status = ContainerStatus::Empty;
                st.load = None;
            }
            ContainerAction::Stow { wagon } => {
                if deck_of(&next, *wagon).is_none() {
                    let code = next
                        .units
                        .get(wagon)
                        .map(|u| u.code.clone())
                        .unwrap_or_else(|| wagon.to_string());
                    return Err(err(
                        310,
                        format!("{code} はコンテナ車ではありません（貨車の区分を確かめてください）"),
                    ));
                }
                if matches!(
                    next.wagons.get(wagon).map(|w| w.status),
                    Some(WagonStatus::Maintenance)
                ) {
                    let code = next
                        .units
                        .get(wagon)
                        .map(|u| u.code.clone())
                        .unwrap_or_else(|| wagon.to_string());
                    return Err(err(310, format!("{code} は検修中のため積付けできません")));
                }
                if matches!(st.location, ContainerLocation::OnWagon { wagon: w, .. } if w == *wagon) {
                    continue;
                }
                // 後ろに足す（位置は restow で決める）
                let slot = on_wagon(&next, *wagon).len();
                st.location = ContainerLocation::OnWagon {
                    wagon: *wagon,
                    slot,
                    start_m: 0.0,
                };
                touched.push(*wagon);
            }
            ContainerAction::Unstow => st.location = ContainerLocation::Unplaced,
            ContainerAction::Place { location } => {
                if matches!(location, ContainerLocation::OnWagon { .. }) {
                    return Err(fail("コンテナ車へは「積付け」で載せてください".into()));
                }
                st.location = location.clone();
            }
        }
        if let Some(r) = next.containers.get_mut(id) {
            r.state = st;
        }
    }
    touched.sort_unstable();
    touched.dedup();
    for w in touched {
        // 降ろした後の番号の詰め直し
        let ids_on: Vec<i64> = on_wagon(&next, w).iter().map(|c| c.id).collect();
        for (k, id) in ids_on.iter().enumerate() {
            if let Some(r) = next.containers.get_mut(id) {
                if let ContainerLocation::OnWagon { slot, .. } = &mut r.state.location {
                    *slot = k;
                }
            }
        }
        restow(&mut next, w)?;
    }
    *d = next;
    let what = match a {
        ContainerAction::Load { .. } => "積込",
        ContainerAction::Unload => "取卸",
        ContainerAction::Stow { .. } => "積付け",
        ContainerAction::Unstow => "取りおろし",
        ContainerAction::Place { .. } => "置き場所の変更",
    };
    Ok((format!("コンテナ {} 個の{what}", uniq.len()), ()))
}

// ---- 書き込みスレッド ----

pub fn edit(
    w: &crate::Writer,
    f: impl FnOnce(&mut StockData, &Catalog) -> ApiResult<String> + Send + 'static,
) -> ApiResult<ContainersView> {
    w.call(move |st| {
        let s = st.store.as_mut().ok_or_else(crate::writer::no_project)?;
        let c = crate::industry::catalog(s.conn())?;
        let old = load(s.conn())?;
        let mut new = old.clone();
        let label = f(&mut new, &c)?;
        let e = crate::stock::changes(label, &old, &new);
        if !e.changes.is_empty() {
            st.history.execute(s, Box::new(e))?;
        }
        Ok(view_of(&new, &c))
    })?
}

pub fn view(w: &crate::Writer) -> ApiResult<ContainersView> {
    w.call(|st| {
        let s = st.store.as_ref().ok_or_else(crate::writer::no_project)?;
        let c = crate::industry::catalog(s.conn())?;
        Ok(view_of(&load(s.conn())?, &c))
    })?
}

/// 画面からの操作（1つの命令で受ける）。
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ContainerEdit {
    SaveType {
        id: Option<i64>,
        name: String,
        spec: ContainerSpec,
    },
    DeleteType {
        id: i64,
    },
    AddSamples,
    Add {
        type_id: i64,
        prefix: String,
        start: u32,
        count: u32,
    },
    Delete {
        ids: Vec<i64>,
    },
    Act {
        ids: Vec<i64>,
        action: ContainerAction,
    },
}

pub fn run_edit(w: &crate::Writer, e: ContainerEdit) -> ApiResult<ContainersView> {
    edit(w, move |d, c| match e {
        ContainerEdit::SaveType { id, name, spec } => save_type(d, c, id, &name, spec).map(|x| x.0),
        ContainerEdit::DeleteType { id } => delete_type(d, id).map(|x| x.0),
        ContainerEdit::AddSamples => add_samples(d).map(|x| x.0),
        ContainerEdit::Add {
            type_id,
            prefix,
            start,
            count,
        } => add_containers(d, type_id, &prefix, start, count).map(|x| x.0),
        ContainerEdit::Delete { ids } => delete_containers(d, &ids).map(|x| x.0),
        ContainerEdit::Act { ids, action } => act(d, c, &ids, &action).map(|x| x.0),
    })
}

/// 位置の不変条件（AC-F06-6）：コンテナ車の上の番号は 0 から連番で、重ならない。
pub fn check_invariants(d: &StockData) -> Result<(), String> {
    let mut by_wagon: BTreeMap<InstanceId, Vec<(usize, f64, f64)>> = BTreeMap::new();
    for c in d.containers.values() {
        if let ContainerLocation::OnWagon { wagon, slot, start_m } = c.state.location {
            let len = d
                .container_types
                .get(&c.type_id)
                .map_or(0.0, |t| t.spec.length_m());
            by_wagon.entry(wagon).or_default().push((slot, start_m, len));
        }
    }
    for (w, mut v) in by_wagon {
        if !d.units.contains_key(&w) {
            return Err(format!("貨車 {w} がないのにコンテナが載っている"));
        }
        v.sort_by_key(|x| x.0);
        for (k, (slot, s, len)) in v.iter().enumerate() {
            if *slot != k {
                return Err(format!("貨車 {w} の番号が連番でない"));
            }
            if k > 0 && *s < v[k - 1].1 + v[k - 1].2 - 1e-9 {
                return Err(format!("貨車 {w} の上でコンテナが重なる"));
            }
            let _ = len;
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::stock::{changes, delete_units};
    use crate::stock_presets;
    use rail_core::command::History;

    fn cat() -> Catalog {
        Catalog::builtin().unwrap()
    }

    fn setup() -> (StockData, Vec<InstanceId>, Vec<i64>) {
        let mut d = StockData::default();
        stock_presets::add_samples(&mut d).unwrap();
        let koki: Vec<InstanceId> = d
            .units
            .values()
            .filter(|u| u.code.starts_with("コキA"))
            .map(|u| u.id)
            .collect();
        let cs: Vec<i64> = d.containers.keys().copied().collect();
        (d, koki, cs)
    }

    #[test]
    fn samples_and_view() {
        let (d, koki, cs) = setup();
        let v = view_of(&d, &cat());
        assert_eq!(v.types.len(), 10);
        assert_eq!(cs.len(), 10);
        assert_eq!(v.decks.len(), koki.len());
        assert!(v.decks.iter().all(|x| x.deck_m == 20.0 && x.items.is_empty()));
        assert!(v.decks[0].consist_label.as_deref().unwrap().contains("2 両目"));
        assert_eq!(v.containers[0].status_label, "空");
        assert!((v.containers[0].gross_t - 1.6).abs() < 1e-9);
    }

    #[test]
    fn stow_rules_and_sync() {
        let c = cat();
        let (mut d, koki, cs) = setup();
        let w = koki[0];
        let load = |p: &str, t: f64| ContainerAction::Load {
            product: p.into(),
            tonnes: t,
        };
        let dry = c
            .products
            .values()
            .find(|p| {
                p.carriers
                    .contains(&freight_world::catalog::Carrier::Container(ContainerKind::Dry))
                    && p.hazmat.is_none()
            })
            .unwrap()
            .id
            .clone();
        act(&mut d, &c, &cs[..5], &load(&dry, 4.0)).unwrap();
        // 5 個（12ft）は載る。中央寄せ
        act(&mut d, &c, &cs[..5], &ContainerAction::Stow { wagon: w }).unwrap();
        check_invariants(&d).unwrap();
        let deck = view_of(&d, &c).decks.into_iter().find(|x| x.wagon == w).unwrap();
        assert_eq!(deck.items.len(), 5);
        assert!(deck.offset_m.abs() < 1e-3);
        assert!((deck.gross_t - 5.0 * 5.6).abs() < 1e-9);
        // 走行計算の積載が総重量になる
        let slot = d
            .consists
            .values()
            .flat_map(|c| &c.consist.slots)
            .find(|s| s.unit == w)
            .unwrap();
        assert!((slot.load_t - 28.0).abs() < 1e-9);
        // 6 個目は長さの違反（何も変わらない）
        let before = d.clone();
        let e = act(&mut d, &c, &cs[5..6], &ContainerAction::Stow { wagon: w }).unwrap_err();
        assert_eq!(e.code, "E-VEH-310");
        assert!(e.message_ja.contains("デッキ長"), "{}", e.message_ja);
        assert_eq!(d, before);
        // 種類違い・重すぎ
        assert_eq!(
            act(&mut d, &c, &cs[5..6], &load("limestone", 4.0))
                .unwrap_err()
                .code,
            "E-VEH-310"
        );
        assert!(act(&mut d, &c, &cs[5..6], &load(&dry, 6.0))
            .unwrap_err()
            .message_ja
            .contains("最大積載"));
        // 機関車・コンテナ車でない貨車には積めない
        let loco = d.units.values().find(|u| u.code.starts_with("EF")).unwrap().id;
        assert!(act(&mut d, &c, &cs[5..6], &ContainerAction::Stow { wagon: loco })
            .unwrap_err()
            .message_ja
            .contains("コンテナ車ではありません"));
        // 2 個降ろすと詰め直して中央に寄せる
        act(&mut d, &c, &cs[1..3], &ContainerAction::Unstow).unwrap();
        check_invariants(&d).unwrap();
        let deck = view_of(&d, &c).decks.into_iter().find(|x| x.wagon == w).unwrap();
        assert_eq!(
            deck.items.iter().map(|i| i.0).collect::<Vec<_>>(),
            vec![cs[0], cs[3], cs[4]]
        );
        // 積んだまま中身を出すと積載が軽くなる
        act(&mut d, &c, &cs[..1], &ContainerAction::Unload).unwrap();
        let slot = d
            .consists
            .values()
            .flat_map(|c| &c.consist.slots)
            .find(|s| s.unit == w)
            .unwrap();
        assert!((slot.load_t - (1.6 + 5.6 * 2.0)).abs() < 1e-9);
        // 駅に置くとコンテナ車から降りる（場所は1か所だけ）
        act(
            &mut d,
            &c,
            &cs[3..4],
            &ContainerAction::Place {
                location: ContainerLocation::AtStation { station: 2 },
            },
        )
        .unwrap();
        assert_eq!(
            d.containers[&cs[3]].state.location,
            ContainerLocation::AtStation { station: 2 }
        );
        assert_eq!(on_wagon(&d, w).len(), 2);
        check_invariants(&d).unwrap();
    }

    /// 前の版のプロジェクト（海上コンテナの見本がない）でも、コンテナの見本から足せる
    #[test]
    fn samples_add_marine_to_old_projects() {
        let (mut d, _, _) = setup();
        d.types.retain(|_, t| t.name != stock_presets::LOW_FLOOR);
        d.wagon_specs.retain(|id, _| d.types.contains_key(id));
        d.container_types.retain(|_, t| !t.spec.marine);
        add_samples(&mut d).unwrap();
        assert_eq!(d.container_types.len(), 10);
        let (id, _) = d
            .types
            .iter()
            .find(|(_, t)| t.name == stock_presets::LOW_FLOOR)
            .unwrap();
        assert!(d.wagon_specs[id].low_floor() && d.wagon_specs[id].ft40_ok);
        let n = d.types.len();
        add_samples(&mut d).unwrap();
        assert_eq!((d.types.len(), d.container_types.len()), (n, 10));
    }

    /// 海上コンテナの積付け（FT-307）：40ft は対応車、背高は低床車だけ。違反は何も変えない
    #[test]
    fn marine_stowing() {
        let c = cat();
        let (mut d, koki, _) = setup();
        let low_t = *d
            .types
            .iter()
            .find(|(_, t)| t.name == stock_presets::LOW_FLOOR)
            .unwrap()
            .0;
        let low = crate::stock::add_units(
            &mut d,
            crate::stock::AddUnitsInput {
                type_id: low_t,
                prefix: "コキB ".into(),
                start: 1,
                count: 1,
            },
        )
        .unwrap()
        .1[0];
        let make = |d: &mut StockData, name: &str, n: u32| {
            let t = d
                .container_types
                .values()
                .find(|t| t.name.starts_with(name))
                .unwrap()
                .id;
            add_containers(d, t, &format!("{name}-"), 1, n).unwrap().1
        };
        let (m20, m40, hc) = (
            make(&mut d, "MA", 4),
            make(&mut d, "MB", 1),
            make(&mut d, "MC", 1),
        );
        let stow = |d: &mut StockData, ids: &[i64], w: InstanceId| {
            act(d, &c, ids, &ContainerAction::Stow { wagon: w })
        };
        // 20ft は一般のコンテナ車に3個。4個目は長さ
        stow(&mut d, &m20[..3], koki[0]).unwrap();
        assert!(stow(&mut d, &m20[3..], koki[0])
            .unwrap_err()
            .message_ja
            .contains("デッキ長"));
        let before = d.clone();
        for (ids, w, why) in [(&m40, koki[1], "40ft 対応"), (&hc, koki[1], "40ft 対応")] {
            let e = stow(&mut d, ids, w).unwrap_err();
            assert_eq!(e.code, "E-VEH-310");
            assert!(e.message_ja.contains(why), "{}", e.message_ja);
        }
        assert_eq!(d, before);
        // 40ft 対応にすると 40ft は載るが、背高は低床でないと載らない
        let koki_t = d.units[&koki[1]].type_id;
        let mut spec = d.wagon_specs[&koki_t].clone();
        spec.ft40_ok = true;
        crate::wagons::save_spec(&mut d, &c, koki_t, Some(spec.clone())).unwrap();
        stow(&mut d, &m40, koki[1]).unwrap();
        let e = stow(&mut d, &hc, koki[2]).unwrap_err();
        assert!(e.message_ja.contains("低床"), "{}", e.message_ja);
        stow(&mut d, &hc, low).unwrap();
        // 載っている間は、40ft 対応を外せない
        spec.ft40_ok = false;
        let e = crate::wagons::save_spec(&mut d, &c, koki_t, Some(spec)).unwrap_err();
        assert_eq!(e.code, "E-VEH-307");
        let v = view_of(&d, &c);
        let deck = |w: InstanceId| v.decks.iter().find(|x| x.wagon == w).unwrap();
        assert!(deck(low).low_floor && deck(low).ft40_ok);
        assert_eq!(deck(low).clearance, Some("標準以上だけ"));
        assert_eq!(deck(koki[1]).clearance, Some("狭小（トンネル）も通れる"));
        assert_eq!(
            (deck(koki[2]).loaded_height_m, deck(koki[2]).clearance),
            (None, None)
        );
        let hc_view = v.containers.iter().find(|x| x.id == hc[0]).unwrap();
        assert_eq!(hc_view.size_label, "40ft 背高");
        check_invariants(&d).unwrap();
    }

    #[test]
    fn heavy_31ft_unbalanced() {
        let c = cat();
        let (mut d, koki, _) = setup();
        let t31 = d
            .container_types
            .values()
            .find(|t| t.name.contains("31ft"))
            .unwrap()
            .id;
        let ids = add_containers(&mut d, t31, "UA-", 1, 2).unwrap().1;
        let dry = c
            .products
            .values()
            .find(|p| {
                p.carriers
                    .contains(&freight_world::catalog::Carrier::Container(ContainerKind::Dry))
                    && p.hazmat.is_none()
            })
            .unwrap()
            .id
            .clone();
        act(
            &mut d,
            &c,
            &ids[..1],
            &ContainerAction::Load {
                product: dry,
                tonnes: 13.0,
            },
        )
        .unwrap();
        // 積載の 31ft と空の 31ft を並べると重心がかたよる
        let e = act(&mut d, &c, &ids, &ContainerAction::Stow { wagon: koki[1] }).unwrap_err();
        assert!(e.message_ja.contains("かたより"), "{}", e.message_ja);
        // 1 個なら中央に置ける
        act(&mut d, &c, &ids[..1], &ContainerAction::Stow { wagon: koki[1] }).unwrap();
        // 積んだ後に中身を降ろす操作もかたよりの検査を通る（1個なので常に中央）
        act(&mut d, &c, &ids[..1], &ContainerAction::Unload).unwrap();
    }

    #[test]
    fn types_crud_and_errors() {
        let c = cat();
        let (mut d, koki, cs) = setup();
        let dry_t = d.containers[&cs[0]].type_id;
        let spec = d.container_types[&dry_t].spec.clone();
        assert_eq!(
            save_type(&mut d, &c, None, "CA形 12ft 有蓋", spec.clone())
                .unwrap_err()
                .code,
            "E-VEH-309"
        );
        let bad = ContainerSpec {
            tare_t: -1.0,
            ..spec.clone()
        };
        assert_eq!(
            save_type(&mut d, &c, None, "X", bad).unwrap_err().entity_ids,
            vec!["tare_t"]
        );
        let (_, id) = save_type(&mut d, &c, None, "CB形 12ft 有蓋", spec.clone()).unwrap();
        // 個体のある形式の大きさは変えられない、個体がなければ消せる
        let big = ContainerSpec {
            size: freight_world::container::ContainerSize::Ft20,
            ..spec.clone()
        };
        assert!(save_type(&mut d, &c, Some(dry_t), "CA形 12ft 有蓋", big.clone()).is_err());
        save_type(&mut d, &c, Some(id), "CB形 20ft", big).unwrap();
        delete_type(&mut d, id).unwrap();
        assert_eq!(delete_type(&mut d, dry_t).unwrap_err().code, "E-VEH-309");
        // 番号の重複
        assert_eq!(
            add_containers(&mut d, dry_t, "CA-", 1, 1).unwrap_err().code,
            "E-VEH-309"
        );
        // 貨車を消すと、載っていたコンテナは降ろされる
        act(&mut d, &c, &cs[..2], &ContainerAction::Stow { wagon: koki[9] }).unwrap();
        let mut d2 = d.clone();
        // 編成から外してから消す
        for c in d2.consists.values_mut() {
            c.consist.slots.retain(|s| s.unit != koki[9]);
        }
        delete_units(&mut d2, vec![koki[9]]).unwrap();
        assert!(on_wagon(&d2, koki[9]).is_empty());
        assert_eq!(d2.containers[&cs[0]].state.location, ContainerLocation::Unplaced);
        check_invariants(&d2).unwrap();
        delete_containers(&mut d, &cs[..1]).unwrap();
        assert_eq!(on_wagon(&d, koki[9]).len(), 1);
        assert_eq!(
            act(&mut d, &c, &[], &ContainerAction::Unstow).unwrap_err().code,
            "E-VEH-310"
        );
        // 途中欠番（CA-0001 削除後）でも add_samples が重複せず続き番号を足す
        add_samples(&mut d).unwrap();
        assert!(d.containers.values().any(|x| x.number == "CA-0011"));
        // 重複 ID の act・delete は 1 回分として安全に処理される
        let (lbl, ()) = act(
            &mut d,
            &c,
            &[cs[2], cs[2]],
            &ContainerAction::Stow { wagon: koki[8] },
        )
        .unwrap();
        assert!(lbl.contains("1 個"), "{lbl}");
        let (dlbl, ()) = delete_containers(&mut d, &[cs[2], cs[2]]).unwrap();
        assert!(dlbl.contains("1 個"), "{dlbl}");
        // コンテナ搭載中の貨車に対する検修禁止・常備駅設定での積載維持・形式制約・save_type 原子性
        let koki_tid = d.units[&koki[9]].type_id;
        assert_eq!(
            crate::wagons::act(
                &mut d,
                &c,
                &[koki[9]],
                &freight_world::wagon::WagonAction::Maintenance { on: true },
            )
            .unwrap_err()
            .code,
            "E-VEH-308"
        );
        // 空の貨車を検修に入れるとコンテナを積付けられない
        crate::wagons::act(
            &mut d,
            &c,
            &[koki[8]],
            &freight_world::wagon::WagonAction::Maintenance { on: true },
        )
        .unwrap();
        assert_eq!(
            act(&mut d, &c, &cs[3..4], &ContainerAction::Stow { wagon: koki[8] })
                .unwrap_err()
                .code,
            "E-VEH-310"
        );
        // 貨車操作（常備駅設定）でコンテナ総重量が編成スロットから消えない
        let w0 = koki[0];
        act(&mut d, &c, &cs[3..6], &ContainerAction::Stow { wagon: w0 }).unwrap();
        let expected_load = wagon_gross_t(&d, w0);
        crate::wagons::act(
            &mut d,
            &c,
            &[w0],
            &freight_world::wagon::WagonAction::SetHome { station: Some(1) },
        )
        .unwrap();
        let slot_load = d
            .consists
            .values()
            .flat_map(|x| &x.consist.slots)
            .find(|s| s.unit == w0)
            .unwrap()
            .load_t;
        assert!((slot_load - expected_load).abs() < 1e-9);
        // コンテナ搭載中の貨車形式は設定解除・deck_m 縮小・貨車以外変更・max_payload_t 縮小が E-VEH-307
        let snap = d.clone();
        assert_eq!(
            crate::wagons::save_spec(&mut d, &c, koki_tid, None)
                .unwrap_err()
                .code,
            "E-VEH-307"
        );
        let mut short_deck = d.wagon_specs[&koki_tid].clone();
        short_deck.deck_m = Some(5.0);
        assert_eq!(
            crate::wagons::save_spec(&mut d, &c, koki_tid, Some(short_deck))
                .unwrap_err()
                .code,
            "E-VEH-307"
        );
        let mut as_coach = d.types[&koki_tid].clone();
        as_coach.category = "coach".into();
        assert_eq!(
            crate::stock::save_type(&mut d, Some(koki_tid), as_coach)
                .unwrap_err()
                .code,
            "E-VEH-307"
        );
        let mut low_pay = d.types[&koki_tid].clone();
        low_pay.max_payload_t = 1.0;
        assert_eq!(
            crate::stock::save_type(&mut d, Some(koki_tid), low_pay)
                .unwrap_err()
                .code,
            "E-VEH-307"
        );
        assert_eq!(d, snap);
        // save_type で自重を上げて最大積載超過になると原子的にロールバックされる
        let mut heavy_spec = d.container_types[&dry_t].spec.clone();
        heavy_spec.tare_t = 10.0;
        act(&mut d, &c, &cs[6..8], &ContainerAction::Stow { wagon: w0 }).unwrap();
        let before_heavy = d.clone();
        assert_eq!(
            save_type(&mut d, &c, Some(dry_t), "CA形 12ft 有蓋", heavy_spec)
                .unwrap_err()
                .code,
            "E-VEH-310"
        );
        assert_eq!(d, before_heavy);
    }

    #[test]
    fn persists_and_undoes() {
        let c = cat();
        let dir = tempfile::tempdir().unwrap();
        let mut s = crate::netmodel::tests::store(&dir);
        let mut h: History<rail_store::Store> = History::default();
        let old = load(s.conn()).unwrap();
        let mut d = old.clone();
        stock_presets::add_samples(&mut d).unwrap();
        let w = d.units.values().find(|u| u.code.starts_with("コキA")).unwrap().id;
        let cs: Vec<i64> = d.containers.keys().copied().take(3).collect();
        act(&mut d, &c, &cs, &ContainerAction::Stow { wagon: w }).unwrap();
        h.execute(&mut s, Box::new(changes("x", &old, &d))).unwrap();
        let back = load(s.conn()).unwrap();
        assert_eq!(back, d);
        let n: i64 = s
            .conn()
            .query_row("SELECT COUNT(*) FROM f_container WHERE wagon_id = ?1", [w], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(n, 3);
        let mut d2 = back.clone();
        act(&mut d2, &c, &cs, &ContainerAction::Unstow).unwrap();
        h.execute(&mut s, Box::new(changes("y", &back, &d2))).unwrap();
        h.undo(&mut s).unwrap();
        assert_eq!(load(s.conn()).unwrap(), d);
    }
}
