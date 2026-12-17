//! 品目・種類（レシピ）のカタログと、プレイヤーの調整の保存（FT-201・FT-202、FIND-010）。
//!
//! 既定値は `freight-world` に同梱し、プロジェクトには調整した品目・種類だけを JSON で丸ごと持つ
//! （貨物拡張スキーマ v2：`f_product`・`f_recipe`）。調整は線路網と同じく行の差分で保存し、元に戻せる。
//! 調整を重ねたカタログに誤り（循環・未定義の品目など）があれば保存しない。
//!
//! エラーコード（産業）：
//! - E-IND-501 調整したカタログに誤りがある（`entity_ids` に品目・種類の ID）
//! - E-IND-502 指定した品目・種類がない
//! - E-IND-503・504 拠点の入力が正しくない・拠点がない（[`crate::sites`]）
//! - E-IND-505〜507 下絵DB がない・港の調整が正しくない・港がない（[`crate::ports`]）
//! - E-IND-508 下絵がない、E-IND-509 下絵を切れない・採用する形が正しくない（[`crate::underlay`]）
//!
//! trace: FT-201, FT-202

use crate::api::{ApiError, ApiResult};
use crate::netmodel::{diff_tables, Rows, TableList};
use freight_world::catalog::{Catalog, Issue, Product, Recipe};
use rail_core::ErrorCode;
use rail_store::edit::RowEdit;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value as Json};
use std::collections::BTreeMap;

pub(crate) fn err(n: u16, msg: impl Into<String>) -> ApiError {
    ApiError::new(ErrorCode::new("IND", n), msg)
}

fn db(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(ErrorCode::new("DB", 21), "品目・種類のデータを読み込めません").with_detail(e.to_string())
}

const TABLES: [(&str, &[&str]); 2] = [("f_product", &["id"]), ("f_recipe", &["id"])];

/// プレイヤーの調整（行の id → (ID, 定義)）。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Overrides {
    pub products: BTreeMap<i64, (String, Product)>,
    pub recipes: BTreeMap<i64, (String, Recipe)>,
}

fn obj(v: Json) -> Map<String, Json> {
    match v {
        Json::Object(m) => m,
        _ => Map::new(),
    }
}

impl Overrides {
    fn to_rows(&self) -> Rows {
        let mut out = Rows::new();
        for (&id, (key, p)) in &self.products {
            let j = serde_json::to_string(p).unwrap_or_default();
            out.insert(
                ("f_product", vec![id]),
                obj(json!({"id": id, "key": key, "json": j})),
            );
        }
        for (&id, (key, r)) in &self.recipes {
            let j = serde_json::to_string(r).unwrap_or_default();
            out.insert(
                ("f_recipe", vec![id]),
                obj(json!({"id": id, "key": key, "json": j})),
            );
        }
        out
    }

    /// 既定値に重ねたカタログ。
    pub fn apply(&self, base: Catalog) -> Catalog {
        base.with_overrides(
            self.products.values().map(|(_, p)| p.clone()),
            self.recipes.values().map(|(_, r)| r.clone()),
        )
    }

    fn put_product(&mut self, p: Product) {
        match self.products.iter_mut().find(|(_, (k, _))| *k == p.id) {
            Some((_, v)) => v.1 = p,
            None => {
                let id = self.products.keys().next_back().copied().unwrap_or(0) + 1;
                self.products.insert(id, (p.id.clone(), p));
            }
        }
    }

    fn put_recipe(&mut self, r: Recipe) {
        match self.recipes.iter_mut().find(|(_, (k, _))| *k == r.id) {
            Some((_, v)) => v.1 = r,
            None => {
                let id = self.recipes.keys().next_back().copied().unwrap_or(0) + 1;
                self.recipes.insert(id, (r.id.clone(), r));
            }
        }
    }
}

/// 同梱の既定値。
pub fn builtin() -> ApiResult<Catalog> {
    Catalog::builtin().map_err(|e| ApiError::internal(e.to_string()))
}

/// 調整を読み込む。
pub fn load(conn: &Connection) -> ApiResult<Overrides> {
    let mut ov = Overrides::default();
    for table in ["f_product", "f_recipe"] {
        let mut st = conn
            .prepare(&format!("SELECT id, key, json FROM {table} ORDER BY id"))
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
            let (id, key, j) = x.map_err(db)?;
            if table == "f_product" {
                let p: Product = serde_json::from_str(&j).map_err(db)?;
                ov.products.insert(id, (key, p));
            } else {
                let r: Recipe = serde_json::from_str(&j).map_err(db)?;
                ov.recipes.insert(id, (key, r));
            }
        }
    }
    Ok(ov)
}

/// 調整を重ねたカタログ。
pub fn catalog(conn: &Connection) -> ApiResult<Catalog> {
    Ok(load(conn)?.apply(builtin()?))
}

/// 品目の表示。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProductView {
    #[serde(flatten)]
    pub product: Product,
    pub packaging_label: &'static str,
    pub carrier_labels: Vec<&'static str>,
    /// 既定値から調整している
    pub adjusted: bool,
    /// 新しく足した（既定値にない）
    pub custom: bool,
}

/// 種類の表示。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RecipeView {
    #[serde(flatten)]
    pub recipe: Recipe,
    pub kind_label: &'static str,
    pub adjusted: bool,
    pub custom: bool,
}

/// カタログの表示（画面へ）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CatalogView {
    pub products: Vec<ProductView>,
    pub recipes: Vec<RecipeView>,
    pub issues: Vec<Issue>,
}

pub fn view(conn: &Connection) -> ApiResult<CatalogView> {
    let base = builtin()?;
    let ov = load(conn)?;
    let c = ov.apply(base.clone());
    let adj_p: Vec<&str> = ov.products.values().map(|(k, _)| k.as_str()).collect();
    let adj_r: Vec<&str> = ov.recipes.values().map(|(k, _)| k.as_str()).collect();
    Ok(CatalogView {
        products: c
            .products
            .values()
            .map(|p| ProductView {
                packaging_label: p.packaging.label(),
                carrier_labels: p.carriers.iter().map(|x| x.label()).collect(),
                adjusted: adj_p.contains(&p.id.as_str()) && base.products.contains_key(&p.id),
                custom: !base.products.contains_key(&p.id),
                product: p.clone(),
            })
            .collect(),
        recipes: c
            .recipes
            .values()
            .map(|r| RecipeView {
                kind_label: r.kind.label(),
                adjusted: adj_r.contains(&r.id.as_str()) && base.recipes.contains_key(&r.id),
                custom: !base.recipes.contains_key(&r.id),
                recipe: r.clone(),
            })
            .collect(),
        issues: c.validate(),
    })
}

/// 調整の変更（画面から）。
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum CatalogEdit {
    /// 品目を調整する（同じ ID は丸ごと置き換え、新しい ID は追加）
    SetProduct {
        product: Product,
    },
    /// 種類を調整する
    SetRecipe {
        recipe: Recipe,
    },
    /// 品目の調整をやめて既定値に戻す（足した品目は消す）
    ResetProduct {
        id: String,
    },
    ResetRecipe {
        id: String,
    },
}

/// 変更を当てた調整（検証込み）と、元に戻す操作の名前。
pub fn apply_edit(old: &Overrides, e: &CatalogEdit) -> ApiResult<(Overrides, String)> {
    let mut ov = old.clone();
    let label = match e {
        CatalogEdit::SetProduct { product } => {
            if product.id.trim().is_empty() {
                return Err(err(501, "品目の ID がありません"));
            }
            ov.put_product(product.clone());
            format!("品目「{}」を調整", product.name)
        }
        CatalogEdit::SetRecipe { recipe } => {
            if recipe.id.trim().is_empty() {
                return Err(err(501, "種類の ID がありません"));
            }
            ov.put_recipe(recipe.clone());
            format!("種類「{}」を調整", recipe.name)
        }
        CatalogEdit::ResetProduct { id } => {
            let n = ov.products.len();
            ov.products.retain(|_, (k, _)| k != id);
            if ov.products.len() == n {
                return Err(err(502, format!("調整した品目「{id}」がありません")));
            }
            format!("品目「{id}」を既定値に戻す")
        }
        CatalogEdit::ResetRecipe { id } => {
            let n = ov.recipes.len();
            ov.recipes.retain(|_, (k, _)| k != id);
            if ov.recipes.len() == n {
                return Err(err(502, format!("調整した種類「{id}」がありません")));
            }
            format!("種類「{id}」を既定値に戻す")
        }
    };
    let errors: Vec<Issue> = ov
        .apply(builtin()?)
        .validate()
        .into_iter()
        .filter(|i| i.error)
        .collect();
    if !errors.is_empty() {
        let mut ids: Vec<String> = errors.iter().map(|i| i.id.clone()).collect();
        ids.dedup();
        return Err(err(
            501,
            errors
                .iter()
                .map(|i| format!("{}：{}", i.id, i.message))
                .collect::<Vec<_>>()
                .join("。"),
        )
        .with_entity_ids(ids));
    }
    Ok((ov, label))
}

/// 調整の差分（1回の元に戻す操作）。
pub fn changes(label: impl Into<String>, old: &Overrides, new: &Overrides) -> RowEdit {
    let tables: &TableList = &TABLES;
    RowEdit::new(label, diff_tables(tables, &old.to_rows(), &new.to_rows()))
}

/// 書き込みスレッドで調整を変えて保存し、新しい表示を返す。
pub fn edit(w: &crate::Writer, e: CatalogEdit) -> ApiResult<CatalogView> {
    w.call(move |st| {
        let s = st.store.as_mut().ok_or_else(crate::writer::no_project)?;
        let old = load(s.conn())?;
        let (new, label) = apply_edit(&old, &e)?;
        let ed = changes(label, &old, &new);
        if !ed.changes.is_empty() {
            st.history.execute(s, Box::new(ed))?;
        }
        view(s.conn())
    })?
}

/// 書き込みスレッドで表示を作る。
pub fn read(w: &crate::Writer) -> ApiResult<CatalogView> {
    w.call(|st| {
        let s = st.store.as_ref().ok_or_else(crate::writer::no_project)?;
        view(s.conn())
    })?
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use rail_core::command::History;

    #[test]
    fn overrides_roundtrip_undo_and_validation() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = crate::netmodel::tests::store(&dir);
        let mut h: History<rail_store::Store> = History::default();
        let v = view(s.conn()).unwrap();
        assert_eq!(v.products.len(), 22);
        assert!(v.issues.iter().all(|i| !i.error));
        assert!(v
            .products
            .iter()
            .all(|p| !p.adjusted && !p.custom && !p.carrier_labels.is_empty()));
        let cem = v.recipes.iter().find(|r| r.recipe.id == "cement_plant").unwrap();
        assert_eq!(cem.kind_label, "加工工場");

        // セメント工場の石炭の比率を 0.15 に、リードタイムを 2 日に（FIND-010）
        let mut r = builtin().unwrap().recipes["cement_plant"].clone();
        r.inputs.insert("coal".into(), 0.15);
        r.lead_time_days = 2;
        let old = load(s.conn()).unwrap();
        let (new, label) = apply_edit(&old, &CatalogEdit::SetRecipe { recipe: r.clone() }).unwrap();
        assert!(label.contains("セメント工場"));
        h.execute(&mut s, Box::new(changes(label, &old, &new))).unwrap();
        let c = catalog(s.conn()).unwrap();
        assert_eq!(c.recipes["cement_plant"], r);
        let v = view(s.conn()).unwrap();
        assert!(
            v.recipes
                .iter()
                .find(|x| x.recipe.id == "cement_plant")
                .unwrap()
                .adjusted
        );

        // 新しい品目を足す（ただしどこでも使わない → 注意だけ）
        let mut p = builtin().unwrap().products["paper"].clone();
        p.id = "toilet_paper".into();
        p.name = "家庭紙".into();
        let old = load(s.conn()).unwrap();
        let (new, label) = apply_edit(&old, &CatalogEdit::SetProduct { product: p }).unwrap();
        h.execute(&mut s, Box::new(changes(label, &old, &new))).unwrap();
        let v = view(s.conn()).unwrap();
        assert!(
            v.products
                .iter()
                .find(|x| x.product.id == "toilet_paper")
                .unwrap()
                .custom
        );
        assert_eq!(load(s.conn()).unwrap().products.len(), 1);

        // 循環になる調整・未定義の品目は保存しない（E-IND-501）
        let mut bad = r.clone();
        bad.outputs = BTreeMap::from([("limestone".into(), 1.0)]);
        bad.inputs = BTreeMap::from([("limestone".into(), 1.0)]);
        let e = apply_edit(&load(s.conn()).unwrap(), &CatalogEdit::SetRecipe { recipe: bad }).unwrap_err();
        assert_eq!(e.code, "E-IND-501");
        assert!(
            e.entity_ids.contains(&"cement_plant".to_string()),
            "{:?}",
            e.entity_ids
        );
        let mut bad = r.clone();
        bad.inputs.insert("gold".into(), 1.0);
        let e = apply_edit(&load(s.conn()).unwrap(), &CatalogEdit::SetRecipe { recipe: bad }).unwrap_err();
        assert!(e.message_ja.contains("gold"));
        let e = apply_edit(
            &load(s.conn()).unwrap(),
            &CatalogEdit::ResetRecipe { id: "farm".into() },
        )
        .unwrap_err();
        assert_eq!(e.code, "E-IND-502");

        // 既定値に戻す → 元に戻す
        let old = load(s.conn()).unwrap();
        let (new, label) = apply_edit(
            &old,
            &CatalogEdit::ResetRecipe {
                id: "cement_plant".into(),
            },
        )
        .unwrap();
        h.execute(&mut s, Box::new(changes(label, &old, &new))).unwrap();
        assert_eq!(
            catalog(s.conn()).unwrap().recipes["cement_plant"].lead_time_days,
            3
        );
        h.undo(&mut s).unwrap();
        assert_eq!(
            catalog(s.conn()).unwrap().recipes["cement_plant"].lead_time_days,
            2
        );
        h.undo(&mut s).unwrap();
        h.undo(&mut s).unwrap();
        assert_eq!(load(s.conn()).unwrap(), Overrides::default());
    }
}
