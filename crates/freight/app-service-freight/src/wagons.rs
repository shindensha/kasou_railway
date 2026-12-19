//! 貨車形式・貨車個体（FT-301、F06 §1、貨物拡張スキーマ v5）。
//!
//! 形式そのもの（長さ・自重・最大積載）と個体（番号・走行距離）は車両の編集（[`crate::stock`]）で
//! 作る。ここは、貨車形式の貨物の項目（区分・積める品目・換算両数など）の設定と、貨車個体の
//! 状態（空車・積車・検修など）・置き場所・積荷の追跡を扱う。変更は車両のデータと同じ1つの
//! 元に戻せる操作になる（形式・個体を消すと、その行も同じ操作で消える）。
//!
//! エラーコード（車両）：
//! - E-VEH-307 貨車形式の設定が正しくない（`entity_ids` に項目名）
//! - E-VEH-308 貨車個体に対する操作ができない（状態・積めない品目・重量・容積・置き場所）
//! - E-VEH-303 指定した形式・個体がない
//!
//! trace: FT-301

use crate::api::ApiResult;
use crate::stock::{err, load, StockData};
use freight_world::catalog::Catalog;
use freight_world::wagon::{
    CargoLoad, WagonAction, WagonCategory, WagonLocation, WagonSpec, WagonState, WagonStatus,
};
use rail_runcalc::{InstanceId, TypeId};
use serde::{Deserialize, Serialize};

/// 形式名から区分を推定する（分類記号・区分名を含むか）。見本と、設定前の候補の表示に使う。
pub fn infer_category(name: &str) -> Option<WagonCategory> {
    WagonCategory::ALL
        .into_iter()
        .find(|c| name.contains(c.symbol()) || name.contains(c.label()))
}

#[derive(Debug, Clone, Serialize)]
pub struct CategoryView {
    pub code: &'static str,
    pub symbol: &'static str,
    pub label: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct WagonTypeView {
    pub id: TypeId,
    pub name: String,
    /// 設定済みの貨物の項目（None は未設定）
    pub spec: Option<WagonSpec>,
    /// 未設定のとき、形式名から推定した既定値
    pub suggested: Option<WagonSpec>,
    pub symbol: Option<&'static str>,
    pub units: usize,
    pub length_m: f64,
    pub empty_mass_t: f64,
    pub max_payload_t: f64,
    pub max_speed_kmh: f64,
    /// 運べる品目（ID・名前）
    pub carries: Vec<(String, String)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WagonView {
    pub id: InstanceId,
    pub code: String,
    pub type_id: TypeId,
    pub type_name: String,
    pub symbol: Option<&'static str>,
    pub status: WagonStatus,
    pub status_label: &'static str,
    pub location: WagonLocation,
    pub location_label: String,
    pub load: Option<CargoLoad>,
    pub product_name: Option<String>,
    pub home: Option<i64>,
    pub odometer_km: f64,
    /// 換算両数（形式が未設定なら None）
    pub conversion: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WagonsView {
    pub categories: Vec<CategoryView>,
    pub types: Vec<WagonTypeView>,
    pub wagons: Vec<WagonView>,
    /// 品目（ID・名前）
    pub products: Vec<(String, String)>,
}

fn location_of(d: &StockData, unit: InstanceId, st: &WagonState) -> WagonLocation {
    for (cid, c) in &d.consists {
        if let Some(pos) = c.consist.slots.iter().position(|s| s.unit == unit) {
            return WagonLocation::InConsist {
                consist: *cid,
                position: pos,
            };
        }
    }
    match &st.location {
        // 保存の形には編成を残さない（編成の側が正）
        WagonLocation::InConsist { .. } => WagonLocation::Unplaced,
        l => l.clone(),
    }
}

fn location_label(d: &StockData, l: &WagonLocation) -> String {
    match l {
        WagonLocation::Unplaced => "未配置".into(),
        WagonLocation::InConsist { consist, position } => {
            let name = d.consists.get(consist).map(|c| c.name.as_str()).unwrap_or("?");
            format!("編成「{name}」の {} 両目", position + 1)
        }
        WagonLocation::OnTrack { segment, offset_m } => format!("線路 {segment}（{offset_m:.0} m）"),
        WagonLocation::AtStation { station } => format!("駅 {station}"),
        WagonLocation::AtSite { site } => format!("拠点 {site}"),
    }
}

/// 画面に返す形。
pub fn view_of(d: &StockData, c: &Catalog) -> WagonsView {
    let types: Vec<WagonTypeView> = d
        .types
        .iter()
        .filter(|(_, t)| t.category == "wagon")
        .map(|(&id, t)| {
            let spec = d.wagon_specs.get(&id).cloned();
            let suggested = if spec.is_none() {
                infer_category(&t.name).map(WagonSpec::default_for)
            } else {
                None
            };
            let carries = spec
                .as_ref()
                .map(|s| {
                    c.products
                        .values()
                        .filter(|p| s.carries(p).is_ok())
                        .map(|p| (p.id.clone(), p.name.clone()))
                        .collect()
                })
                .unwrap_or_default();
            WagonTypeView {
                id,
                name: t.name.clone(),
                symbol: spec.as_ref().map(|s| s.category.symbol()),
                spec,
                suggested,
                units: d.units.values().filter(|u| u.type_id == id).count(),
                length_m: t.car_length_m,
                empty_mass_t: t.empty_mass_t,
                max_payload_t: t.max_payload_t,
                max_speed_kmh: t.max_speed_kmh,
                carries,
            }
        })
        .collect();
    let default_state = WagonState::default();
    let wagons = d
        .units
        .values()
        .filter(|u| d.types.get(&u.type_id).is_some_and(|t| t.category == "wagon"))
        .map(|u| {
            let st = d.wagons.get(&u.id).unwrap_or(&default_state);
            let spec = d.wagon_specs.get(&u.type_id);
            let location = location_of(d, u.id, st);
            WagonView {
                id: u.id,
                code: u.code.clone(),
                type_id: u.type_id,
                type_name: d
                    .types
                    .get(&u.type_id)
                    .map(|t| t.name.clone())
                    .unwrap_or_default(),
                symbol: spec.map(|s| s.category.symbol()),
                status: st.status,
                status_label: st.status.label(),
                location_label: location_label(d, &location),
                location,
                product_name: st
                    .load
                    .as_ref()
                    .and_then(|l| c.products.get(&l.product))
                    .map(|p| p.name.clone()),
                load: st.load.clone(),
                home: st.home,
                odometer_km: u.odometer_km,
                conversion: spec.map(|s| st.conversion(s)),
            }
        })
        .collect();
    WagonsView {
        categories: WagonCategory::ALL
            .into_iter()
            .map(|c| CategoryView {
                code: c.code(),
                symbol: c.symbol(),
                label: c.label(),
            })
            .collect(),
        types,
        wagons,
        products: c
            .products
            .values()
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect(),
    }
}

/// 貨車形式の貨物の項目を設定する（None は設定を外す）。
pub fn save_spec(
    d: &mut StockData,
    c: &Catalog,
    id: TypeId,
    spec: Option<WagonSpec>,
) -> ApiResult<(String, ())> {
    let t = d
        .types
        .get(&id)
        .ok_or_else(|| err(303, format!("形式 {id} がありません")))?;
    if t.category != "wagon" {
        return Err(err(307, format!("形式「{}」は貨車ではありません", t.name)));
    }
    let name = t.name.clone();
    match spec {
        None => {
            if d.units
                .values()
                .any(|u| u.type_id == id && d.wagons.contains_key(&u.id))
            {
                return Err(err(
                    307,
                    format!("形式「{name}」の個体に状態があるので、設定を外せません"),
                ));
            }
            let carrying = d.units.values().filter(|u| u.type_id == id).find(|u| {
                d.containers.values().any(|x| {
                    matches!(
                        x.state.location,
                        freight_world::container::ContainerLocation::OnWagon { wagon, .. }
                            if wagon == u.id
                    )
                })
            });
            if let Some(u) = carrying {
                return Err(err(
                    307,
                    format!(
                        "個体「{}」にコンテナが載っているので、設定を外せません",
                        u.code
                    ),
                ));
            }
            d.wagon_specs.remove(&id);
            Ok((format!("貨車形式「{name}」の設定の解除"), ()))
        }
        Some(mut s) => {
            s.products.sort();
            s.products.dedup();
            s.container_kinds.sort();
            s.container_kinds.dedup();
            let issues = s.validate(c);
            if !issues.is_empty() {
                let mut e = err(
                    307,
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
            // コンテナを載せている個体があれば、コンテナ車から区分を変えられない（FT-302）
            if s.category != WagonCategory::Container {
                let carrying = d.units.values().filter(|u| u.type_id == id).find(|u| {
                    d.containers.values().any(|x| {
                        matches!(x.state.location, freight_world::container::ContainerLocation::OnWagon { wagon, .. } if wagon == u.id)
                    })
                });
                if let Some(u) = carrying {
                    return Err(err(
                        307,
                        format!(
                            "個体「{}」にコンテナが載っているので、区分を変えられません",
                            u.code
                        ),
                    ));
                }
            }
            // 積荷のある個体の区分・専用品目・容積を変えると積荷と合わなくなるので禁止
            let loaded = d.units.values().filter(|u| u.type_id == id).find_map(|u| {
                let l = d.wagons.get(&u.id)?.load.as_ref()?;
                let bad = s.category == WagonCategory::Container
                    || c.products.get(&l.product).is_none_or(|p| {
                        let need = if p.density_t_m3 > 0.0 {
                            l.tonnes / p.density_t_m3
                        } else {
                            0.0
                        };
                        s.carries(p).is_err() || s.volume_m3.is_some_and(|v| need > v + 1e-9)
                    });
                bad.then(|| u.code.clone())
            });
            if let Some(code) = loaded {
                return Err(err(
                    307,
                    format!("個体「{code}」の積荷を、この設定では運べません"),
                ));
            }
            let mut next = d.clone();
            next.wagon_specs.insert(id, s);
            crate::containers::restow_all(&mut next).map_err(|e| err(307, e.message_ja))?;
            *d = next;
            Ok((format!("貨車形式「{name}」の設定"), ()))
        }
    }
}

/// 貨車個体（複数可）に操作を当てる。1つでもできなければ何も変えない。
pub fn act(d: &mut StockData, c: &Catalog, ids: &[InstanceId], a: &WagonAction) -> ApiResult<(String, ())> {
    let mut uniq: Vec<InstanceId> = Vec::with_capacity(ids.len());
    for &id in ids {
        if !uniq.contains(&id) {
            uniq.push(id);
        }
    }
    if uniq.is_empty() {
        return Err(err(308, "貨車が選ばれていません"));
    }
    let mut next = d.wagons.clone();
    for id in &uniq {
        let u = d
            .units
            .get(id)
            .ok_or_else(|| err(303, format!("個体 {id} がありません")))?;
        let t = d
            .types
            .get(&u.type_id)
            .ok_or_else(|| err(303, format!("形式 {} がありません", u.type_id)))?;
        let spec = d
            .wagon_specs
            .get(&u.type_id)
            .ok_or_else(|| err(308, format!("形式「{}」の貨車の区分が設定されていません", t.name)))?;
        if matches!(a, WagonAction::Maintenance { on: true }) {
            let has_container = d.containers.values().any(|x| {
                matches!(
                    x.state.location,
                    freight_world::container::ContainerLocation::OnWagon { wagon, .. } if wagon == *id
                )
            });
            if has_container {
                return Err(err(
                    308,
                    format!("{}：コンテナが載っているので検修に入れられません", u.code),
                ));
            }
        }
        let in_consist = d.consist_of(*id).is_some();
        let mut st = next.get(id).cloned().unwrap_or_default();
        st.apply(a, spec, t.max_payload_t, c, in_consist)
            .map_err(|e| err(308, format!("{}：{e}", u.code)))?;
        if st == WagonState::default() {
            next.remove(id);
        } else {
            next.insert(*id, st);
        }
    }
    d.wagons = next;
    // 編成に入っている貨車の積荷の重さを、走行計算の積載に合わせる（コンテナ車は積んだコンテナの総重量）
    let container_units: Vec<InstanceId> = uniq
        .iter()
        .copied()
        .filter(|uid| {
            d.units
                .get(uid)
                .and_then(|u| d.wagon_specs.get(&u.type_id))
                .is_some_and(|sp| sp.category == WagonCategory::Container)
        })
        .collect();
    let gross_map: Vec<(InstanceId, f64)> = container_units
        .iter()
        .map(|&uid| (uid, crate::containers::wagon_gross_t(d, uid)))
        .collect();
    for c in d.consists.values_mut() {
        for s in &mut c.consist.slots {
            if uniq.contains(&s.unit) {
                if let Some((_, g)) = gross_map.iter().find(|(uid, _)| *uid == s.unit) {
                    s.load_t = *g;
                } else {
                    s.load_t = d.wagons.get(&s.unit).map_or(0.0, WagonState::load_t);
                }
            }
        }
    }
    let what = match a {
        WagonAction::StartLoading { .. } => "積込",
        WagonAction::FinishLoading => "積込完了",
        WagonAction::StartUnloading => "取卸",
        WagonAction::FinishUnloading => "取卸完了",
        WagonAction::Maintenance { on: true } => "検修入場",
        WagonAction::Maintenance { on: false } => "検修出場",
        WagonAction::Reserve { .. } => "予約",
        WagonAction::Release => "予約の解除",
        WagonAction::Place { .. } => "置き場所の変更",
        WagonAction::SetHome { .. } => "常備駅の変更",
    };
    Ok((format!("貨車 {} 両の{what}", uniq.len()), ()))
}

/// 書き込みスレッドで車両のデータと品目カタログを読み込み、`f` で変えて1つの元に戻せる操作にする。
pub fn edit(
    w: &crate::Writer,
    f: impl FnOnce(&mut StockData, &Catalog) -> ApiResult<(String, ())> + Send + 'static,
) -> ApiResult<WagonsView> {
    w.call(move |st| {
        let s = st.store.as_mut().ok_or_else(crate::writer::no_project)?;
        let c = crate::industry::catalog(s.conn())?;
        let old = load(s.conn())?;
        let mut new = old.clone();
        let (label, ()) = f(&mut new, &c)?;
        let e = crate::stock::changes(label, &old, &new);
        if !e.changes.is_empty() {
            st.history.execute(s, Box::new(e))?;
        }
        Ok(view_of(&new, &c))
    })?
}

pub fn view(w: &crate::Writer) -> ApiResult<WagonsView> {
    w.call(|st| {
        let s = st.store.as_ref().ok_or_else(crate::writer::no_project)?;
        let c = crate::industry::catalog(s.conn())?;
        Ok(view_of(&load(s.conn())?, &c))
    })?
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpecInput {
    pub type_id: TypeId,
    pub spec: Option<WagonSpec>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ActInput {
    pub ids: Vec<InstanceId>,
    pub action: WagonAction,
}

pub fn run_save_spec(w: &crate::Writer, i: SpecInput) -> ApiResult<WagonsView> {
    edit(w, move |d, c| save_spec(d, c, i.type_id, i.spec))
}

pub fn run_act(w: &crate::Writer, i: ActInput) -> ApiResult<WagonsView> {
    edit(w, move |d, c| act(d, c, &i.ids, &i.action))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::stock::{
        add_units, changes, delete_type, delete_units, save_consist, AddUnitsInput, ConsistInput,
    };
    use crate::stock_presets::add_samples;
    use rail_core::command::History;
    use rail_runcalc::Slot;

    fn cat() -> Catalog {
        freight_world::catalog::Catalog::builtin().unwrap()
    }

    fn type_named(d: &StockData, prefix: &str) -> TypeId {
        *d.types
            .iter()
            .find(|(_, t)| t.name.starts_with(prefix))
            .unwrap()
            .0
    }

    #[test]
    fn samples_get_specs_and_view() {
        let c = cat();
        let mut d = StockData::default();
        add_samples(&mut d).unwrap();
        let v = view_of(&d, &c);
        // 見本の貨車7形式はすべて区分が設定される
        assert_eq!(v.types.len(), 7);
        assert!(v.types.iter().all(|t| t.spec.is_some()), "{:?}", v.types);
        let symbols: Vec<_> = v.types.iter().filter_map(|t| t.symbol).collect();
        for s in ["コキ", "タキ", "ホキ", "チキ", "ワム", "トキ", "シキ"] {
            assert!(symbols.contains(&s), "{s}");
        }
        // 見本の編成のコンテナ車10両が、編成に入った状態で追跡される
        assert_eq!(v.wagons.len(), 10);
        assert!(v
            .wagons
            .iter()
            .all(|w| matches!(w.location, WagonLocation::InConsist { .. })));
        assert!(v.wagons[0].location_label.contains("2 両目"));
        assert_eq!(v.wagons[0].status, WagonStatus::Empty);
        assert_eq!(infer_category("ホキB形"), Some(WagonCategory::Hopper));
        assert_eq!(infer_category("EF-A形"), None);
    }

    #[test]
    fn spec_crud_and_actions() {
        let c = cat();
        let mut d = StockData::default();
        add_samples(&mut d).unwrap();
        let hoki = type_named(&d, "ホキA");
        let ef = type_named(&d, "EF");
        // 機関車には設定できない
        assert_eq!(
            save_spec(
                &mut d,
                &c,
                ef,
                Some(WagonSpec::default_for(WagonCategory::Hopper))
            )
            .unwrap_err()
            .code,
            "E-VEH-307"
        );
        // 入力の誤りは項目名つき
        let bad = WagonSpec {
            conv_empty: 0.0,
            ..WagonSpec::default_for(WagonCategory::Hopper)
        };
        let e = save_spec(&mut d, &c, hoki, Some(bad)).unwrap_err();
        assert_eq!(e.entity_ids, vec!["conv"]);
        // 専用貨車（石灰石）に変更
        let ded = WagonSpec {
            products: vec!["limestone".into(), "limestone".into()],
            ..WagonSpec::default_for(WagonCategory::Hopper)
        };
        save_spec(&mut d, &c, hoki, Some(ded)).unwrap();
        assert_eq!(d.wagon_specs[&hoki].products, vec!["limestone"]);
        let ids = add_units(
            &mut d,
            AddUnitsInput {
                type_id: hoki,
                prefix: "ホキA ".into(),
                start: 1,
                count: 2,
            },
        )
        .unwrap()
        .1;
        // 積めない品目・重すぎる・状態違いはすべて E-VEH-308、何も変わらない
        let load = |p: &str, t: f64| WagonAction::StartLoading {
            product: p.into(),
            tonnes: t,
        };
        assert_eq!(
            act(&mut d, &c, &ids, &load("cement", 30.0)).unwrap_err().code,
            "E-VEH-308"
        );
        assert_eq!(
            act(&mut d, &c, &ids, &load("limestone", 99.0)).unwrap_err().code,
            "E-VEH-308"
        );
        assert_eq!(
            act(&mut d, &c, &ids, &WagonAction::FinishLoading)
                .unwrap_err()
                .code,
            "E-VEH-308"
        );
        assert!(d.wagons.is_empty());
        act(&mut d, &c, &ids, &load("limestone", 30.0)).unwrap();
        act(&mut d, &c, &ids[..1], &WagonAction::FinishLoading).unwrap();
        let v = view_of(&d, &c);
        let w0 = v.wagons.iter().find(|w| w.id == ids[0]).unwrap();
        assert_eq!(
            (w0.status, w0.product_name.as_deref()),
            (WagonStatus::Loaded, Some("石灰石"))
        );
        assert_eq!(w0.conversion, Some(d.wagon_specs[&hoki].conv_loaded));
        // 1両目はもう積車なので、まとめての積込完了は全体が失敗する（2両目も変わらない）
        assert!(act(&mut d, &c, &ids, &WagonAction::FinishLoading).is_err());
        assert_eq!(d.wagons[&ids[1]].status, WagonStatus::Loading);
        // 積荷と合わない区分への変更・設定の解除はできない
        let tank = WagonSpec::default_for(WagonCategory::Tank);
        assert_eq!(
            save_spec(&mut d, &c, hoki, Some(tank)).unwrap_err().code,
            "E-VEH-307"
        );
        assert_eq!(save_spec(&mut d, &c, hoki, None).unwrap_err().code, "E-VEH-307");
        // 編成に入れると積載が走行計算に反映される。置き場所は動かせない
        let cid = save_consist(
            &mut d,
            ConsistInput {
                id: None,
                name: "石灰石列車".into(),
                slots: ids.iter().map(|&u| Slot::new(u)).collect(),
            },
        )
        .unwrap()
        .1;
        act(&mut d, &c, &ids[1..], &WagonAction::FinishLoading).unwrap();
        act(&mut d, &c, &ids, &WagonAction::StartUnloading).unwrap();
        assert!(d.consists[&cid].consist.slots.iter().all(|s| s.load_t == 30.0));
        act(&mut d, &c, &ids, &WagonAction::FinishUnloading).unwrap();
        assert!(d.consists[&cid].consist.slots.iter().all(|s| s.load_t == 0.0));
        // 空車・未配置に戻ると行はなくなる
        assert!(d.wagons.is_empty());
        let place = WagonAction::Place {
            location: WagonLocation::AtStation { station: 5 },
        };
        assert_eq!(act(&mut d, &c, &ids, &place).unwrap_err().code, "E-VEH-308");
        // 区分の未設定の形式
        let chiki = type_named(&d, "チキA");
        save_spec(&mut d, &c, chiki, None).unwrap();
        let ch = add_units(
            &mut d,
            AddUnitsInput {
                type_id: chiki,
                prefix: "チキ".into(),
                start: 1,
                count: 1,
            },
        )
        .unwrap()
        .1;
        assert!(act(&mut d, &c, &ch, &WagonAction::Maintenance { on: true })
            .unwrap_err()
            .message_ja
            .contains("設定されていません"));
        assert!(view_of(&d, &c)
            .types
            .iter()
            .any(|t| t.id == chiki && t.suggested.is_some()));
        assert_eq!(
            act(&mut d, &c, &[], &WagonAction::Release).unwrap_err().code,
            "E-VEH-308"
        );
        // 有蓋車に紙を積んだ状態でコンテナ車への区分変更・容積縮小を拒否、重複 ID の操作も安全
        let wam = type_named(&d, "ワムA");
        let wid = add_units(
            &mut d,
            AddUnitsInput {
                type_id: wam,
                prefix: "ワムA ".into(),
                start: 1,
                count: 1,
            },
        )
        .unwrap()
        .1[0];
        let (lbl, ()) = act(&mut d, &c, &[wid, wid], &load("paper", 10.0)).unwrap();
        assert!(lbl.contains("1 両"));
        let koki = WagonSpec::default_for(WagonCategory::Container);
        assert_eq!(
            save_spec(&mut d, &c, wam, Some(koki)).unwrap_err().code,
            "E-VEH-307"
        );
        let small = WagonSpec {
            volume_m3: Some(1.0),
            ..WagonSpec::default_for(WagonCategory::Covered)
        };
        assert_eq!(
            save_spec(&mut d, &c, wam, Some(small)).unwrap_err().code,
            "E-VEH-307"
        );
        // 形式を貨車以外に変えると f_wagon 行も消える
        let mut dto = d.types[&wam].clone();
        dto.category = "coach".into();
        crate::stock::save_type(&mut d, Some(wam), dto).unwrap();
        assert!(!d.wagon_specs.contains_key(&wam));
        assert!(!d.wagons.contains_key(&wid));
    }

    #[test]
    fn persists_and_deletes_with_units_and_types() {
        let c = cat();
        let dir = tempfile::tempdir().unwrap();
        let mut s = crate::netmodel::tests::store(&dir);
        let mut h: History<rail_store::Store> = History::default();
        let old = load(s.conn()).unwrap();
        let mut d = old.clone();
        add_samples(&mut d).unwrap();
        let wam = type_named(&d, "ワムA");
        let ids = add_units(
            &mut d,
            AddUnitsInput {
                type_id: wam,
                prefix: "ワム".into(),
                start: 1,
                count: 2,
            },
        )
        .unwrap()
        .1;
        act(
            &mut d,
            &c,
            &ids,
            &WagonAction::Place {
                location: WagonLocation::AtStation { station: 2 },
            },
        )
        .unwrap();
        act(&mut d, &c, &ids[..1], &WagonAction::SetHome { station: Some(2) }).unwrap();
        h.execute(&mut s, Box::new(changes("x", &old, &d))).unwrap();
        let back = load(s.conn()).unwrap();
        assert_eq!(back, d);
        // 個体を消すと状態の行も同じ操作で消える。元に戻すと戻る
        let mut d2 = back.clone();
        delete_units(&mut d2, ids.clone()).unwrap();
        delete_type(&mut d2, wam).unwrap();
        assert!(!d2.wagon_specs.contains_key(&wam));
        h.execute(&mut s, Box::new(changes("y", &back, &d2))).unwrap();
        let n: i64 = s
            .conn()
            .query_row("SELECT COUNT(*) FROM f_wagon", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
        h.undo(&mut s).unwrap();
        assert_eq!(load(s.conn()).unwrap(), d);
        let st: String = s
            .conn()
            .query_row("SELECT status FROM f_wagon LIMIT 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(st, "empty");
    }
}
