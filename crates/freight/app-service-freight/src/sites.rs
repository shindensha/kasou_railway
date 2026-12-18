//! 拠点（工場・倉庫・消費地など）の配置と編集（FT-206・FT-209）と、詳細（FT-211）。
//!
//! 拠点は地図上の多角形（手描き・下絵の採用）か点（面積・人口を入力）。種類（レシピ）と規模
//! （面積×係数×倍率、倉庫は面積×保管密度×階数、消費地は人口）から能力を求める（F03 §4）。
//! 保存は貨物拡張スキーマ v3 の `f_site`。線路網と同じく行の差分で保存し、元に戻せる。
//!
//! エラーコード（産業）：
//! - E-IND-503 拠点の入力が正しくない（形・面積・種類・人口・倍率。`entity_ids` に項目名）
//! - E-IND-504 指定した拠点がない
//!
//! trace: FT-206, FT-209, FT-211

use crate::api::{ApiError, ApiResult};
use crate::industry::err;
use crate::netmodel::{diff_tables, Rows, TableList};
use freight_world::calendar::Calendar;
use freight_world::catalog::{Catalog, Recipe, SiteKind};
use freight_world::geom::{self, LonLat};
use freight_world::site::{self, Capacity, OutlookDay, Scale};
use rail_store::edit::RowEdit;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value as Json};
use std::collections::BTreeMap;

fn db(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(
        rail_core::ErrorCode::new("DB", 21),
        "拠点のデータを読み込めません",
    )
    .with_detail(e.to_string())
}

const TABLES: [(&str, &[&str]); 1] = [("f_site", &["id"])];

/// 多角形の頂点の上限
pub const MAX_VERTICES: usize = 200;
/// 点で置く拠点の面積の上限 [m²]（100 km²）
pub const MAX_AREA_M2: f64 = 100_000_000.0;
/// 消費地の人口の上限
pub const MAX_POPULATION: u32 = 20_000_000;

/// 保存する拠点。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Site {
    pub id: i64,
    /// 種類の ID
    pub recipe: String,
    pub name: String,
    /// 代表点（多角形は重心）
    pub lon: f64,
    pub lat: f64,
    pub area_m2: f64,
    /// 多角形（点で置いた拠点は None）
    pub polygon: Option<Vec<LonLat>>,
    /// 'drawn' | 'underlay' | 'starter' | 'scenario'
    pub origin: String,
    pub underlay_key: Option<String>,
    pub capacity_factor: f64,
    pub storage_floors: u32,
    pub population: Option<u32>,
    pub active: bool,
}

/// 拠点のまとまり（id 順）。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sites(pub BTreeMap<i64, Site>);

fn obj(v: Json) -> Map<String, Json> {
    match v {
        Json::Object(m) => m,
        _ => Map::new(),
    }
}

impl Sites {
    fn to_rows(&self) -> Rows {
        let mut out = Rows::new();
        for (&id, s) in &self.0 {
            out.insert(
                ("f_site", vec![id]),
                obj(json!({
                    "id": id, "recipe": s.recipe, "name": s.name, "lon": s.lon, "lat": s.lat,
                    "area_m2": s.area_m2,
                    "geom_json": s.polygon.as_ref().map(|p| serde_json::to_string(p).unwrap_or_default()),
                    "origin": s.origin, "underlay_key": s.underlay_key,
                    "capacity_factor": s.capacity_factor, "storage_floors": s.storage_floors,
                    "population": s.population, "active": i64::from(s.active),
                })),
            );
        }
        out
    }
}

pub fn load(conn: &Connection) -> ApiResult<Sites> {
    let mut st = conn
        .prepare(
            "SELECT id, recipe, name, lon, lat, area_m2, geom_json, origin, underlay_key, \
             capacity_factor, storage_floors, population, active FROM f_site ORDER BY id",
        )
        .map_err(db)?;
    let rows = st
        .query_map([], |r| {
            Ok((
                Site {
                    id: r.get(0)?,
                    recipe: r.get(1)?,
                    name: r.get(2)?,
                    lon: r.get(3)?,
                    lat: r.get(4)?,
                    area_m2: r.get(5)?,
                    polygon: None,
                    origin: r.get(7)?,
                    underlay_key: r.get(8)?,
                    capacity_factor: r.get(9)?,
                    storage_floors: r.get(10)?,
                    population: r.get(11)?,
                    active: r.get::<_, i64>(12)? != 0,
                },
                r.get::<_, Option<String>>(6)?,
            ))
        })
        .map_err(db)?;
    let mut out = Sites::default();
    for x in rows {
        let (mut s, g) = x.map_err(db)?;
        if let Some(g) = g {
            s.polygon = Some(serde_json::from_str(&g).map_err(db)?);
        }
        out.0.insert(s.id, s);
    }
    Ok(out)
}

pub fn changes(label: impl Into<String>, old: &Sites, new: &Sites) -> RowEdit {
    let tables: &TableList = &TABLES;
    RowEdit::new(label, diff_tables(tables, &old.to_rows(), &new.to_rows()))
}

/// 拠点の入力（新しく置く・直す）。形は多角形か点のどちらか。
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SiteInput {
    pub recipe: String,
    /// 空なら「種類名＋番号」
    #[serde(default)]
    pub name: String,
    /// 多角形の頂点（3点以上）
    #[serde(default)]
    pub polygon: Option<Vec<LonLat>>,
    /// 点で置くときの位置
    #[serde(default)]
    pub point: Option<LonLat>,
    /// 点で置くときの面積 [m²]（消費地は不要）
    #[serde(default)]
    pub area_m2: Option<f64>,
    #[serde(default = "one")]
    pub capacity_factor: f64,
    #[serde(default = "one_u")]
    pub storage_floors: u32,
    #[serde(default)]
    pub population: Option<u32>,
    #[serde(default = "yes")]
    pub active: bool,
}

fn one() -> f64 {
    1.0
}
fn one_u() -> u32 {
    1
}
fn yes() -> bool {
    true
}

fn bad(field: &str, msg: impl Into<String>) -> ApiError {
    err(503, msg).with_entity_ids(vec![field.to_string()])
}

fn in_japan(p: LonLat) -> bool {
    (122.0..=154.0).contains(&p[0]) && (20.0..=46.0).contains(&p[1])
}

/// 入力を検証して拠点にする。
pub fn build(c: &Catalog, id: i64, input: &SiteInput, default_name: String) -> ApiResult<Site> {
    let r = c
        .recipes
        .get(&input.recipe)
        .ok_or_else(|| bad("recipe", format!("種類「{}」がありません", input.recipe)))?;
    if !(input.capacity_factor > 0.0 && input.capacity_factor <= 100.0) {
        return Err(bad(
            "capacity_factor",
            "能力の倍率は 0 より大きく 100 以下にしてください",
        ));
    }
    if !(1..=50).contains(&input.storage_floors) {
        return Err(bad("storage_floors", "倉庫の階数は 1〜50 にしてください"));
    }
    let population = if r.kind == SiteKind::City {
        match input.population {
            Some(p) if p > 0 && p <= MAX_POPULATION => Some(p),
            _ => return Err(bad("population", "消費地の人口は 1〜2,000万人にしてください")),
        }
    } else {
        None
    };
    let (lon, lat, area, polygon) = match (&input.polygon, input.point) {
        (Some(poly), None) => {
            let poly: Vec<LonLat> = {
                let mut p = poly.clone();
                if p.len() > 1 && p.first() == p.last() {
                    p.pop();
                }
                p
            };
            if poly.len() < 3 {
                return Err(bad("polygon", "形は3点以上で描いてください"));
            }
            if poly.len() > MAX_VERTICES {
                return Err(bad("polygon", format!("形の頂点は {MAX_VERTICES} 点までです")));
            }
            if poly
                .iter()
                .any(|p| !p.iter().all(|x| x.is_finite()) || !in_japan(*p))
            {
                return Err(bad("polygon", "形が日本の範囲の外にあります"));
            }
            if geom::self_intersects(&poly) {
                return Err(bad("polygon", "形の辺どうしが交わっています"));
            }
            let a = geom::area_m2(&poly);
            if a < 1.0 {
                return Err(bad("polygon", "形の面積がありません"));
            }
            if a > MAX_AREA_M2 {
                return Err(bad("polygon", "形が大きすぎます（100 km² まで）"));
            }
            let c = geom::centroid(&poly);
            (c[0], c[1], a, Some(poly))
        }
        (None, Some(p)) => {
            if !p.iter().all(|x| x.is_finite()) || !in_japan(p) {
                return Err(bad("point", "位置が日本の範囲の外にあります"));
            }
            let a = input.area_m2.unwrap_or(0.0);
            if r.kind != SiteKind::City && !(a > 0.0 && a <= MAX_AREA_M2) {
                return Err(bad(
                    "area_m2",
                    "点で置くときは面積（m²、100 km² まで）を入れてください",
                ));
            }
            if !(0.0..=MAX_AREA_M2).contains(&a) {
                return Err(bad("area_m2", "面積が正しくありません"));
            }
            (p[0], p[1], a, None)
        }
        _ => return Err(bad("polygon", "形（多角形）か点のどちらか一方を指定してください")),
    };
    let name = if input.name.trim().is_empty() {
        default_name
    } else {
        input.name.trim().to_string()
    };
    if name.chars().count() > 60 {
        return Err(bad("name", "名前は60文字までにしてください"));
    }
    Ok(Site {
        id,
        recipe: r.id.clone(),
        name,
        lon,
        lat,
        area_m2: area,
        polygon,
        origin: "drawn".into(),
        underlay_key: None,
        capacity_factor: input.capacity_factor,
        storage_floors: input.storage_floors,
        population,
        active: input.active,
    })
}

fn default_name(sites: &Sites, r: &Recipe) -> String {
    let n = sites.0.values().filter(|s| s.recipe == r.id).count() + 1;
    format!("{}{}", r.name, n)
}

/// 下絵の採用（FT-207・FT-208）。
#[derive(Debug, Clone, Deserialize)]
pub struct AdoptInput {
    /// 下絵の id（下絵DB の underlay.id）
    pub underlay: i64,
    pub recipe: String,
    #[serde(default)]
    pub name: String,
    /// 切った・縮めた形（None は下絵の外周のまま）
    #[serde(default)]
    pub polygon: Option<Vec<LonLat>>,
    #[serde(default = "one")]
    pub capacity_factor: f64,
}

/// 拠点の変更（画面から）。
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SiteEdit {
    Create {
        input: SiteInput,
    },
    Update {
        id: i64,
        input: SiteInput,
    },
    Delete {
        id: i64,
    },
    /// 下絵を採用する（1つ、分けた区画ごと、まとめて）
    Adopt {
        items: Vec<AdoptInput>,
    },
}

/// 下絵を採用して拠点にする（F03 §3.1）。`items` は (入力, 下絵, 下絵の参照)。1回の「元に戻す」で戻る。
pub fn apply_adopt(
    c: &Catalog,
    old: &Sites,
    items: &[(AdoptInput, crate::underlay::UnderlayItem, String)],
) -> ApiResult<(Sites, String, Option<i64>)> {
    if items.is_empty() {
        return Err(bad("items", "採用する下絵がありません"));
    }
    let mut s = old.clone();
    let mut last = None;
    for (input, item, sref) in items {
        let r = c
            .recipes
            .get(&input.recipe)
            .ok_or_else(|| bad("recipe", format!("種類「{}」がありません", input.recipe)))?;
        if r.kind == SiteKind::City {
            return Err(bad(
                "recipe",
                "消費地は下絵から採用できません（点で置いて人口を入れてください）",
            ));
        }
        if !(input.capacity_factor > 0.0 && input.capacity_factor <= 100.0) {
            return Err(bad(
                "capacity_factor",
                "能力の倍率は 0 より大きく 100 以下にしてください",
            ));
        }
        let poly = input.polygon.clone().unwrap_or_else(|| item.polygon.clone());
        if poly.len() < 3 || geom::self_intersects(&poly) {
            return Err(bad(
                "polygon",
                "採用する形が正しくありません（3点以上で、辺が交わらない形）",
            ));
        }
        let area = crate::underlay::adopted_area(item, input.polygon.as_deref())?;
        let id = s.0.keys().next_back().copied().unwrap_or(0) + 1;
        let name = if input.name.trim().is_empty() {
            default_name(&s, r)
        } else {
            input.name.trim().to_string()
        };
        let ctr = geom::centroid(&poly);
        s.0.insert(
            id,
            Site {
                id,
                recipe: r.id.clone(),
                name,
                lon: ctr[0],
                lat: ctr[1],
                area_m2: area,
                polygon: Some(poly),
                origin: "underlay".into(),
                underlay_key: Some(sref.clone()),
                capacity_factor: input.capacity_factor,
                storage_floors: 1,
                population: None,
                active: true,
            },
        );
        last = Some(id);
    }
    let label = match (items.len(), last) {
        (1, Some(id)) => format!("下絵を{}として採用", s.0[&id].name),
        (n, _) => format!("下絵を {n} か所まとめて採用"),
    };
    Ok((s, label, last))
}

/// 変更を当てる。返り値：新しい拠点のまとまり・元に戻す操作の名前・対象の拠点（消したときは None）。
pub fn apply_edit(c: &Catalog, old: &Sites, e: &SiteEdit) -> ApiResult<(Sites, String, Option<i64>)> {
    let mut s = old.clone();
    match e {
        SiteEdit::Create { input } => {
            let id = s.0.keys().next_back().copied().unwrap_or(0) + 1;
            let r = c
                .recipes
                .get(&input.recipe)
                .ok_or_else(|| bad("recipe", format!("種類「{}」がありません", input.recipe)))?;
            let site = build(c, id, input, default_name(&s, r))?;
            let label = format!("{}を置く", site.name);
            s.0.insert(id, site);
            Ok((s, label, Some(id)))
        }
        SiteEdit::Update { id, input } => {
            let cur =
                s.0.get(id)
                    .ok_or_else(|| err(504, format!("拠点 {id} がありません")))?
                    .clone();
            let mut site = build(c, *id, input, cur.name.clone())?;
            // 採用元の記録は残す（形を直しても下絵から採用した拠点のまま）
            site.origin = cur.origin.clone();
            site.underlay_key = cur.underlay_key.clone();
            let label = format!("{}を直す", site.name);
            s.0.insert(*id, site);
            Ok((s, label, Some(*id)))
        }
        SiteEdit::Delete { id } => {
            let cur =
                s.0.remove(id)
                    .ok_or_else(|| err(504, format!("拠点 {id} がありません")))?;
            Ok((s, format!("{}を消す", cur.name), None))
        }
        SiteEdit::Adopt { .. } => Err(err(505, "下絵の採用には下絵データが要ります")),
    }
}

/// 拠点の表示（一覧・地図・選んだ拠点）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SiteView {
    #[serde(flatten)]
    pub site: Site,
    pub recipe_name: String,
    /// "raw" | "processor" | "warehouse" | "consumer" | "city"（種類がなければ null）
    pub kind: Option<SiteKind>,
    pub kind_label: String,
    pub capacity: Option<Capacity>,
    pub warnings: Vec<String>,
}

/// 種類の典型的な面積を超えるときの注意（F03 §3.2。採用はできる）。
pub fn area_warning(r: &Recipe, area_m2: f64) -> Option<String> {
    (r.typical_area_max_m2 > 0.0 && area_m2 > r.typical_area_max_m2).then(|| {
        format!(
            "{}としては広すぎます（典型は {:.0} ha まで、この形は {:.0} ha）。工業団地全体を1工場にしていませんか",
            r.name,
            r.typical_area_max_m2 / 10_000.0,
            area_m2 / 10_000.0
        )
    })
}

fn scale(s: &Site) -> Scale {
    Scale {
        area_m2: s.area_m2,
        capacity_factor: s.capacity_factor,
        floors: s.storage_floors,
        population: s.population.unwrap_or(0),
    }
}

pub fn view_of(c: &Catalog, s: &Site) -> SiteView {
    let r = c.recipes.get(&s.recipe);
    let mut warnings = Vec::new();
    if r.is_none() {
        warnings.push(format!("種類「{}」がありません（調整で消した種類）", s.recipe));
    }
    if !s.active {
        warnings.push("操業を止めています".into());
    }
    if let Some(w) = r.and_then(|r| area_warning(r, s.area_m2)) {
        warnings.push(w);
    }
    SiteView {
        recipe_name: r.map_or_else(|| s.recipe.clone(), |r| r.name.clone()),
        kind: r.map(|r| r.kind),
        kind_label: r.map_or("不明", |r| r.kind.label()).to_string(),
        capacity: r.map(|r| site::capacity(c, r, &scale(s))),
        warnings,
        site: s.clone(),
    }
}

/// 拠点の一覧（画面へ）と、置ける種類。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SitesView {
    pub sites: Vec<SiteView>,
    pub recipes: Vec<RecipeChoice>,
    /// 直前の変更の対象
    pub focus: Option<i64>,
}

/// 置ける種類。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RecipeChoice {
    pub id: String,
    pub name: String,
    pub kind: SiteKind,
    pub kind_label: &'static str,
    pub industry: String,
    /// 面積あたりの能力 [t/(m²・日)]
    pub capacity_t_m2_day: f64,
}

pub fn view(conn: &Connection, focus: Option<i64>) -> ApiResult<SitesView> {
    let c = crate::industry::catalog(conn)?;
    let sites = load(conn)?;
    Ok(SitesView {
        sites: sites.0.values().map(|s| view_of(&c, s)).collect(),
        recipes: c
            .recipes
            .values()
            .map(|r| RecipeChoice {
                id: r.id.clone(),
                name: r.name.clone(),
                kind: r.kind,
                kind_label: r.kind.label(),
                industry: r.industry.clone(),
                capacity_t_m2_day: r.capacity_t_m2_day,
            })
            .collect(),
        focus,
    })
}

/// 拠点の詳細（FT-211）：規模・入出荷と、日ごとの見通し。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SiteDetail {
    #[serde(flatten)]
    pub view: SiteView,
    /// 原料が足りて製品を毎日運び出すとしたときの見通し（開始日から）
    pub outlook: Vec<OutlookDay>,
    /// 倉庫が扱う品目
    pub stores: Vec<String>,
}

pub fn detail(conn: &Connection, id: i64, days: u32) -> ApiResult<SiteDetail> {
    let c = crate::industry::catalog(conn)?;
    let sites = load(conn)?;
    let s = sites
        .0
        .get(&id)
        .ok_or_else(|| err(504, format!("拠点 {id} がありません")))?;
    let v = view_of(&c, s);
    let r = c.recipes.get(&s.recipe);
    let outlook = match r {
        Some(r) if s.active => site::outlook(&c, &Calendar::default(), r, &scale(s), 0, days.min(60)),
        _ => vec![],
    };
    let stores = r.map_or_else(Vec::new, |r| {
        r.stores
            .iter()
            .map(|p| c.products.get(p).map_or_else(|| p.clone(), |x| x.name.clone()))
            .collect()
    });
    Ok(SiteDetail {
        view: v,
        outlook,
        stores,
    })
}

/// 書き込みスレッドで変更を保存し、新しい一覧を返す。
pub fn edit(w: &crate::Writer, underlay: Option<std::path::PathBuf>, e: SiteEdit) -> ApiResult<SitesView> {
    w.call(move |st| {
        let s = st.store.as_mut().ok_or_else(crate::writer::no_project)?;
        let c = crate::industry::catalog(s.conn())?;
        let old = load(s.conn())?;
        let (new, label, focus) = match &e {
            SiteEdit::Adopt { items } => {
                let path = underlay
                    .as_deref()
                    .filter(|p| p.exists())
                    .ok_or_else(|| err(505, "同梱の下絵データがありません"))?;
                let ids: Vec<i64> = items.iter().map(|i| i.underlay).collect();
                let found = crate::underlay::get(s.conn(), Some(path), &ids)?;
                let refs = crate::underlay::source_refs(path, &ids)?;
                let mut triples = Vec::new();
                for i in items {
                    let it = found
                        .iter()
                        .find(|x| x.id == i.underlay)
                        .ok_or_else(|| err(508, format!("下絵 {} がありません", i.underlay)))?;
                    let sref = refs
                        .get(&i.underlay)
                        .ok_or_else(|| err(508, format!("下絵 {} がありません", i.underlay)))?
                        .clone();
                    triples.push((i.clone(), it.clone(), sref));
                }
                apply_adopt(&c, &old, &triples)?
            }
            _ => apply_edit(&c, &old, &e)?,
        };
        let ed = changes(label, &old, &new);
        if !ed.changes.is_empty() {
            st.history.execute(s, Box::new(ed))?;
        }
        view(s.conn(), focus)
    })?
}

pub fn list(w: &crate::Writer) -> ApiResult<SitesView> {
    w.call(|st| {
        let s = st.store.as_ref().ok_or_else(crate::writer::no_project)?;
        view(s.conn(), None)
    })?
}

pub fn get_detail(w: &crate::Writer, id: i64, days: u32) -> ApiResult<SiteDetail> {
    w.call(move |st| {
        let s = st.store.as_ref().ok_or_else(crate::writer::no_project)?;
        detail(s.conn(), id, days)
    })?
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use rail_core::command::History;

    /// 中心 (lon, lat) の w×h m の長方形
    pub(crate) fn rect(c: LonLat, w: f64, h: f64) -> Vec<LonLat> {
        [[-w, -h], [w, -h], [w, h], [-w, h]]
            .iter()
            .map(|q| geom::from_plane(c, [q[0] / 2.0, q[1] / 2.0]))
            .collect()
    }

    fn input(recipe: &str) -> SiteInput {
        SiteInput {
            recipe: recipe.into(),
            capacity_factor: 1.0,
            storage_floors: 1,
            active: true,
            ..Default::default()
        }
    }

    #[test]
    fn create_edit_delete_with_undo() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = crate::netmodel::tests::store(&dir);
        let mut h: History<rail_store::Store> = History::default();
        let c = crate::industry::catalog(s.conn()).unwrap();
        let mut run = |s: &mut rail_store::Store, e: SiteEdit| {
            let old = load(s.conn()).unwrap();
            let (new, label, focus) = apply_edit(&c, &old, &e).unwrap();
            h.execute(s, Box::new(changes(label, &old, &new))).unwrap();
            focus
        };
        // 1) 多角形でセメント工場（1,000 m × 500 m ＝ 50 ha → 2,000 t/日）
        let poly = rect([139.75, 35.5], 1_000.0, 500.0);
        let id = run(
            &mut s,
            SiteEdit::Create {
                input: SiteInput {
                    polygon: Some(poly.clone()),
                    ..input("cement_plant")
                },
            },
        )
        .unwrap();
        let v = view(s.conn(), None).unwrap();
        let x = &v.sites[0];
        assert_eq!(x.site.name, "セメント工場1");
        assert!((x.site.area_m2 - 500_000.0).abs() < 1.0);
        let cap = x.capacity.as_ref().unwrap().capacity_t_day.unwrap();
        assert!((cap - 2_000.0).abs() < 0.01, "{cap}");
        assert!((x.site.lon - 139.75).abs() < 1e-9 && (x.site.lat - 35.5).abs() < 1e-9);
        assert_eq!(x.kind, Some(SiteKind::Processor));
        assert!(v.recipes.iter().any(|r| r.id == "city"));
        // 2) 種類を製紙工場に変え、倍率 2.0（能力 ＝ 面積 × 0.002 × 2 ＝ 2,000 t/日）
        run(
            &mut s,
            SiteEdit::Update {
                id,
                input: SiteInput {
                    polygon: Some(poly.clone()),
                    name: "湾岸製紙".into(),
                    capacity_factor: 2.0,
                    ..input("paper_mill")
                },
            },
        );
        let x = &view(s.conn(), None).unwrap().sites[0];
        assert_eq!(
            (x.site.name.as_str(), x.recipe_name.as_str()),
            ("湾岸製紙", "製紙工場")
        );
        assert!((x.capacity.as_ref().unwrap().capacity_t_day.unwrap() - 2_000.0).abs() < 0.01);
        // 3) 点で消費地（人口20万人）、点で倉庫（1 ha・2階 → 20,000 t）
        let city = run(
            &mut s,
            SiteEdit::Create {
                input: SiteInput {
                    point: Some([139.7, 35.6]),
                    population: Some(200_000),
                    ..input("city")
                },
            },
        )
        .unwrap();
        run(
            &mut s,
            SiteEdit::Create {
                input: SiteInput {
                    point: Some([139.72, 35.55]),
                    area_m2: Some(10_000.0),
                    storage_floors: 2,
                    ..input("warehouse")
                },
            },
        );
        let v = view(s.conn(), None).unwrap();
        assert_eq!(v.sites.len(), 3);
        assert_eq!(v.sites[2].capacity.as_ref().unwrap().storage_t, Some(20_000.0));
        assert_eq!(v.sites[1].site.population, Some(200_000));
        assert!(v.sites[1].site.polygon.is_none());
        // 4) 消す → 元に戻す
        run(&mut s, SiteEdit::Delete { id: city });
        assert_eq!(load(s.conn()).unwrap().0.len(), 2);
        h.undo(&mut s).unwrap();
        let back = load(s.conn()).unwrap();
        assert_eq!(back.0[&city].population, Some(200_000));
        // 全部戻すと空
        for _ in 0..4 {
            h.undo(&mut s).unwrap();
        }
        assert!(load(s.conn()).unwrap().0.is_empty());
        h.redo(&mut s).unwrap();
        let again = load(s.conn()).unwrap();
        assert_eq!(again.0[&id].polygon.as_ref().unwrap().len(), 4);
    }

    #[test]
    fn invalid_inputs_are_rejected() {
        let c = crate::industry::builtin().unwrap();
        let e = |i: SiteInput| build(&c, 1, &i, "x".into()).unwrap_err();
        let poly = rect([139.75, 35.5], 100.0, 100.0);
        assert_eq!(e(input("nope")).entity_ids, ["recipe"]);
        assert_eq!(e(input("cement_plant")).entity_ids, ["polygon"], "形も点もない");
        let both = SiteInput {
            polygon: Some(poly.clone()),
            point: Some([139.7, 35.5]),
            ..input("cement_plant")
        };
        assert_eq!(e(both).code, "E-IND-503");
        let bow = vec![[139.0, 35.0], [139.01, 35.01], [139.01, 35.0], [139.0, 35.01]];
        let x = e(SiteInput {
            polygon: Some(bow),
            ..input("cement_plant")
        });
        assert!(x.message_ja.contains("交わって"));
        let x = e(SiteInput {
            polygon: Some(poly[..2].to_vec()),
            ..input("cement_plant")
        });
        assert!(x.message_ja.contains("3点"));
        let x = e(SiteInput {
            point: Some([-0.1, 51.5]),
            area_m2: Some(1.0),
            ..input("cement_plant")
        });
        assert_eq!(x.entity_ids, ["point"]);
        let x = e(SiteInput {
            point: Some([139.7, 35.5]),
            ..input("cement_plant")
        });
        assert_eq!(x.entity_ids, ["area_m2"]);
        let x = e(SiteInput {
            point: Some([139.7, 35.5]),
            ..input("city")
        });
        assert_eq!(x.entity_ids, ["population"]);
        let x = e(SiteInput {
            point: Some([139.7, 35.5]),
            population: Some(100_000),
            area_m2: Some(MAX_AREA_M2 + 1.0),
            ..input("city")
        });
        assert_eq!(x.entity_ids, ["area_m2"]);
        let x = e(SiteInput {
            polygon: Some(poly.clone()),
            capacity_factor: 0.0,
            ..input("cement_plant")
        });
        assert_eq!(x.entity_ids, ["capacity_factor"]);
        // 閉じた形（最後の点＝最初の点）は開いて保存する
        let mut closed = poly.clone();
        closed.push(closed[0]);
        let ok = build(
            &c,
            1,
            &SiteInput {
                polygon: Some(closed),
                ..input("cement_plant")
            },
            "x".into(),
        )
        .unwrap();
        assert_eq!(ok.polygon.unwrap().len(), 4);
        // ない拠点
        let x = apply_edit(&c, &Sites::default(), &SiteEdit::Delete { id: 9 }).unwrap_err();
        assert_eq!(x.code, "E-IND-504");
    }

    #[test]
    fn detail_has_capacity_and_outlook() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = crate::netmodel::tests::store(&dir);
        let c = crate::industry::catalog(s.conn()).unwrap();
        let old = load(s.conn()).unwrap();
        let (new, label, id) = apply_edit(
            &c,
            &old,
            &SiteEdit::Create {
                input: SiteInput {
                    polygon: Some(rect([139.75, 35.5], 1_000.0, 500.0)),
                    ..input("food_factory")
                },
            },
        )
        .unwrap();
        let mut h: History<rail_store::Store> = History::default();
        h.execute(&mut s, Box::new(changes(label, &old, &new))).unwrap();
        let d = detail(s.conn(), id.unwrap(), 14).unwrap();
        assert_eq!(d.outlook.len(), 14);
        // 食品工場 50 ha：1,000 t/日、日曜（4月4日）は 30%
        assert!((d.outlook[0].produced_t - 1_000.0).abs() < 0.01);
        assert!((d.outlook[3].produced_t - 300.0).abs() < 0.01);
        assert_eq!(d.outlook[3].weekday, 6);
        let cap = d.view.capacity.unwrap();
        assert_eq!(cap.outputs.len(), 2);
        assert!(d.stores.is_empty());
        assert_eq!(detail(s.conn(), 99, 7).unwrap_err().code, "E-IND-504");
    }

    fn underlay_items(s: &rail_store::Store) -> Vec<crate::underlay::UnderlayItem> {
        crate::underlay::query(
            s.conn(),
            Some(&crate::underlay::tests::sample()),
            &crate::underlay::UnderlayQuery {
                west: 139.79,
                south: 35.49,
                east: 139.85,
                north: 35.53,
                zoom: 18.0,
            },
        )
        .unwrap()
        .items
    }

    /// FT-207：下絵をそのまま採用・分けた区画ごとに採用（面積の合計が元と一致）
    #[test]
    fn adopt_whole_and_split_parts() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = crate::netmodel::tests::store(&dir);
        let mut h: History<rail_store::Store> = History::default();
        let c = crate::industry::catalog(s.conn()).unwrap();
        let items = underlay_items(&s);
        let mill = items
            .iter()
            .find(|i| i.hints.first().is_some_and(|h| h.recipe == "steel_mill") && i.parent.is_none())
            .unwrap()
            .clone();
        let sref = |id: i64| crate::underlay::source_ref(&crate::underlay::tests::sample(), id).unwrap();
        let adopt = |inp: Vec<AdoptInput>, old: &Sites| {
            let t: Vec<_> = inp
                .into_iter()
                .map(|i| {
                    let it = items.iter().find(|x| x.id == i.underlay).unwrap().clone();
                    let r = sref(i.underlay);
                    (i, it, r)
                })
                .collect();
            apply_adopt(&c, old, &t)
        };
        let whole = |recipe: &str| AdoptInput {
            underlay: mill.id,
            recipe: recipe.into(),
            name: String::new(),
            polygon: None,
            capacity_factor: 1.0,
        };
        // そのまま採用：面積は下絵の面積、能力 ＝ 面積 × 0.004
        let old = load(s.conn()).unwrap();
        let (new, label, id) = adopt(vec![whole("steel_mill")], &old).unwrap();
        assert!(label.contains("製鉄所1"));
        h.execute(&mut s, Box::new(changes(label, &old, &new))).unwrap();
        let v = view(s.conn(), None).unwrap();
        let x = v.sites.iter().find(|x| Some(x.site.id) == id).unwrap();
        assert_eq!(x.site.area_m2, mill.area_m2);
        assert_eq!(x.site.origin, "underlay");
        assert_eq!(x.site.underlay_key.as_deref(), Some(sref(mill.id).as_str()));
        assert!((x.capacity.as_ref().unwrap().capacity_t_day.unwrap() - mill.area_m2 * 0.004).abs() < 0.01);
        // 採用済みとして下絵に記録される
        assert_eq!(
            underlay_items(&s)
                .iter()
                .find(|i| i.id == mill.id)
                .unwrap()
                .adopted_site,
            id
        );
        // 元に戻して、2つに分けてから区画ごとに採用（製鉄所と電炉）
        h.undo(&mut s).unwrap();
        let ctr = geom::centroid(&mill.polygon);
        let knife = [
            geom::from_plane(ctr, [100.0, -1000.0]),
            geom::from_plane(ctr, [100.0, 1000.0]),
        ];
        let [a, b] = crate::underlay::split(&mill, &mill.polygon, &knife).unwrap();
        let old = load(s.conn()).unwrap();
        let (new, label, _) = adopt(
            vec![
                AdoptInput {
                    polygon: Some(a.polygon.clone()),
                    ..whole("steel_mill")
                },
                AdoptInput {
                    polygon: Some(b.polygon.clone()),
                    ..whole("electric_furnace")
                },
            ],
            &old,
        )
        .unwrap();
        assert!(label.contains("2 か所"));
        h.execute(&mut s, Box::new(changes(label, &old, &new))).unwrap();
        let sites = load(s.conn()).unwrap();
        let total: f64 = sites.0.values().map(|x| x.area_m2).sum();
        assert!(
            (total - mill.area_m2).abs() < 1e-6 * mill.area_m2,
            "{total} {}",
            mill.area_m2
        );
        assert_eq!(sites.0.len(), 2);
        // 消費地は採用できない、ない種類も誤り
        let e = adopt(vec![whole("city")], &old).unwrap_err();
        assert_eq!(e.entity_ids, ["recipe"]);
        assert_eq!(adopt(vec![], &old).unwrap_err().code, "E-IND-503");
    }

    /// FT-208：一覧で除外・種類を変えた結果どおりに作られる
    #[test]
    fn bulk_adopt_follows_the_list() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = crate::netmodel::tests::store(&dir);
        let c = crate::industry::catalog(s.conn()).unwrap();
        let sample = crate::underlay::tests::sample();
        // 工業地帯の全体を囲む範囲
        let area = vec![[139.79, 35.49], [139.85, 35.49], [139.85, 35.53], [139.79, 35.53]];
        let cands = crate::underlay::bulk_candidates(s.conn(), Some(&sample), &area).unwrap();
        assert_eq!(cands.len(), 12);
        // 既定：候補がない・内側の区画を持つ（敷地全体）は含めない
        let default_in: Vec<&crate::underlay::BulkCandidate> = cands.iter().filter(|c| c.include).collect();
        assert!(cands.iter().filter(|c| c.recipe.is_none()).all(|c| !c.include));
        assert!(cands
            .iter()
            .filter(|c| !c.item.children.is_empty())
            .all(|c| !c.include));
        assert!(default_in.len() >= 4);
        // 一覧で：1つ除外、1つの種類を変える
        let mut chosen: Vec<AdoptInput> = default_in
            .iter()
            .map(|c| AdoptInput {
                underlay: c.item.id,
                recipe: c.recipe.clone().unwrap(),
                name: String::new(),
                polygon: None,
                capacity_factor: 1.0,
            })
            .collect();
        let excluded = chosen.remove(0).underlay;
        chosen[0].recipe = "machinery_plant".into();
        let changed = chosen[0].underlay;
        let items = crate::underlay::get(
            s.conn(),
            Some(&sample),
            &chosen.iter().map(|i| i.underlay).collect::<Vec<_>>(),
        )
        .unwrap();
        let t: Vec<_> = chosen
            .iter()
            .map(|i| {
                (
                    i.clone(),
                    items.iter().find(|x| x.id == i.underlay).unwrap().clone(),
                    crate::underlay::source_ref(&sample, i.underlay).unwrap(),
                )
            })
            .collect();
        let old = load(s.conn()).unwrap();
        let (new, label, _) = apply_adopt(&c, &old, &t).unwrap();
        let mut h: History<rail_store::Store> = History::default();
        h.execute(&mut s, Box::new(changes(label, &old, &new))).unwrap();
        let sites = load(s.conn()).unwrap();
        assert_eq!(sites.0.len(), chosen.len());
        let ex_ref = crate::underlay::source_ref(&sample, excluded).unwrap();
        assert!(
            sites
                .0
                .values()
                .all(|x| x.underlay_key.as_deref() != Some(ex_ref.as_str())),
            "除外した下絵は作らない"
        );
        let ch_ref = crate::underlay::source_ref(&sample, changed).unwrap();
        let x = sites
            .0
            .values()
            .find(|x| x.underlay_key.as_deref() == Some(ch_ref.as_str()))
            .unwrap();
        assert_eq!(x.recipe, "machinery_plant");
        // 一度の「元に戻す」ですべて戻る。採用済みは次の一覧で既定で外れる
        let again = crate::underlay::bulk_candidates(s.conn(), Some(&sample), &area).unwrap();
        assert!(again
            .iter()
            .filter(|c| c.item.adopted_site.is_some())
            .all(|c| !c.include));
        h.undo(&mut s).unwrap();
        assert!(load(s.conn()).unwrap().0.is_empty());
    }

    #[test]
    fn typical_area_warning() {
        let c = crate::industry::builtin().unwrap();
        let r = &c.recipes["food_factory"];
        assert!(area_warning(r, 200_000.0).is_none());
        let w = area_warning(r, 1_000_000.0).unwrap();
        assert!(w.contains("工業団地全体") && w.contains("100 ha"), "{w}");
        assert!(area_warning(&c.recipes["city"], 1e12).is_none());
    }
}
