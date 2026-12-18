//! 下絵（工場の輪郭）の表示と採用の下準備（F03 §3.1・§3.2・§3.5、FT-207・FT-208・FT-210）。
//!
//! 下絵は同梱の下絵DB（`underlay.sqlite` の `underlay` 表）から、地図に見えている範囲だけを読む。
//! 下絵DB は名称・社名を持たない（FT-103 で捨てている）ので、ここで返すのは形・面積・種類の候補だけ。
//! 種類の候補は種類の名前（「セメント工場」など）で示し、実在の社名は表示しない（FDAT-008・FSEC-002）。
//!
//! trace: FT-207, FT-208, FT-210

use crate::api::{ApiError, ApiResult};
use crate::industry::err;
use crate::ports::open_underlay;
use freight_world::catalog::{Catalog, SiteKind};
use freight_world::geom::{self, LonLat};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::collections::BTreeMap;
use std::path::Path;

fn db(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(rail_core::ErrorCode::new("DB", 21), "下絵データを読み込めません")
        .with_detail(e.to_string())
}

/// 一度に返す下絵の上限
pub const MAX_ITEMS: usize = 3000;

/// 下絵の種別の名前。
pub fn category_label(c: &str) -> &'static str {
    match c {
        "industrial" => "工業用地・工場",
        "warehouse" => "倉庫・物流",
        "quarry" => "採石場・鉱山",
        "power" => "発電所",
        "oil" => "油槽所",
        _ => "その他",
    }
}

/// 種類の候補。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hint {
    pub recipe: String,
    /// 種類の名前（社名ではない）
    pub name: String,
    pub kind: Option<SiteKind>,
    /// 3 タグ・2 強いキーワード・1 弱いキーワード
    pub strength: u8,
}

/// 下絵1つ。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UnderlayItem {
    pub id: i64,
    pub category: String,
    pub category_label: &'static str,
    /// 簡略化前の測地線面積 [m²]（採用時の面積）
    pub area_m2: f64,
    pub parent: Option<i64>,
    /// 内側の区画（入れ子の子）
    pub children: Vec<i64>,
    pub min_zoom: u8,
    pub hints: Vec<Hint>,
    /// 外周（最も大きい部分の外側の輪）
    pub polygon: Vec<LonLat>,
    /// 穴がある・複数の部分からなる（採用すると外周の形になる）
    pub complex: bool,
    /// 採用した拠点（あれば）
    pub adopted_site: Option<i64>,
}

#[derive(Deserialize)]
struct RawHint {
    recipe: String,
    strength: u8,
}

/// GeoJSON の Polygon / MultiPolygon から、最も大きい部分の外周と「穴・複数の部分があるか」。
pub fn outer_ring(g: &Json) -> Option<(Vec<LonLat>, bool)> {
    let ring = |r: &Json| -> Option<Vec<LonLat>> {
        r.as_array()?
            .iter()
            .map(|p| Some([p.get(0)?.as_f64()?, p.get(1)?.as_f64()?]))
            .collect::<Option<Vec<_>>>()
            .map(|mut v| {
                if v.len() > 1 && v.first() == v.last() {
                    v.pop();
                }
                v
            })
    };
    let polys: Vec<&Json> = match g.get("type")?.as_str()? {
        "Polygon" => vec![g.get("coordinates")?],
        "MultiPolygon" => g.get("coordinates")?.as_array()?.iter().collect(),
        _ => return None,
    };
    let mut best: Option<(Vec<LonLat>, f64)> = None;
    let mut complex = polys.len() > 1;
    for p in polys {
        let rings = p.as_array()?;
        complex |= rings.len() > 1;
        let outer = ring(rings.first()?)?;
        let a = geom::area_m2(&outer);
        if best.as_ref().is_none_or(|(_, b)| a > *b) {
            best = Some((outer, a));
        }
    }
    best.map(|(r, _)| (r, complex))
}

fn hints_of(c: &Catalog, raw: &str) -> Vec<Hint> {
    serde_json::from_str::<Vec<RawHint>>(raw)
        .unwrap_or_default()
        .into_iter()
        .map(|h| {
            let r = c.recipes.get(&h.recipe);
            Hint {
                name: r.map_or_else(|| h.recipe.clone(), |r| r.name.clone()),
                kind: r.map(|r| r.kind),
                recipe: h.recipe,
                strength: h.strength,
            }
        })
        .collect()
}

type Row = (i64, String, String, f64, Option<i64>, i64, String, String);

fn read_rows(ul: &Connection, sql: &str, params: &[&dyn rusqlite::ToSql]) -> ApiResult<Vec<Row>> {
    let mut st = ul.prepare(sql).map_err(db)?;
    let rows = st
        .query_map(params, |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
            ))
        })
        .map_err(db)?;
    rows.map(|x| x.map_err(db)).collect()
}

const COLS: &str = "id, source_ref, category, area_m2, parent, min_zoom, hints, geom";

fn items(
    c: &Catalog,
    ul: &Connection,
    rows: Vec<Row>,
    adopted: &BTreeMap<String, i64>,
) -> ApiResult<Vec<UnderlayItem>> {
    let ids: Vec<i64> = rows.iter().map(|r| r.0).collect();
    let mut children: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    if !ids.is_empty() {
        let list = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        let mut st = ul
            .prepare(&format!(
                "SELECT id, parent FROM underlay WHERE parent IN ({list}) ORDER BY id"
            ))
            .map_err(db)?;
        let ch = st
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
            .map_err(db)?;
        for x in ch {
            let (id, p) = x.map_err(db)?;
            children.entry(p).or_default().push(id);
        }
    }
    let mut out = Vec::new();
    for (id, sref, cat, area, parent, mz, hints, g) in rows {
        let gj: Json = serde_json::from_str(&g).map_err(db)?;
        let Some((polygon, complex)) = outer_ring(&gj) else {
            continue;
        };
        out.push(UnderlayItem {
            id,
            category_label: category_label(&cat),
            category: cat,
            area_m2: area,
            parent,
            children: children.remove(&id).unwrap_or_default(),
            min_zoom: mz.clamp(0, 22) as u8,
            hints: hints_of(c, &hints),
            polygon,
            complex,
            adopted_site: adopted.get(&sref).copied(),
        });
    }
    Ok(out)
}

/// プロジェクトで採用済みの下絵（下絵の参照 → 拠点の id）。
pub fn adopted_map(conn: &Connection) -> ApiResult<BTreeMap<String, i64>> {
    let sites = crate::sites::load(conn)?;
    Ok(sites
        .0
        .values()
        .filter_map(|s| s.underlay_key.clone().map(|k| (k, s.id)))
        .collect())
}

/// 範囲（経度・緯度の四角）と拡大率で、見えている下絵。
#[derive(Debug, Clone, Deserialize)]
pub struct UnderlayQuery {
    pub west: f64,
    pub south: f64,
    pub east: f64,
    pub north: f64,
    pub zoom: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UnderlayView {
    pub items: Vec<UnderlayItem>,
    /// 上限で切った
    pub truncated: bool,
    /// 下絵DB がない
    pub missing: bool,
}

pub fn query(conn: &Connection, ul_path: Option<&Path>, q: &UnderlayQuery) -> ApiResult<UnderlayView> {
    let Some(path) = ul_path.filter(|p| p.exists()) else {
        return Ok(UnderlayView {
            items: vec![],
            truncated: false,
            missing: true,
        });
    };
    let ul = open_underlay(path)?;
    let c = crate::industry::catalog(conn)?;
    let adopted = adopted_map(conn)?;
    let rows = read_rows(
        &ul,
        &format!(
            "SELECT {COLS} FROM underlay WHERE lon_max >= ?1 AND lon_min <= ?2 AND lat_max >= ?3 AND lat_min <= ?4 \
             AND min_zoom <= ?5 ORDER BY area_m2 DESC, id LIMIT ?6"
        ),
        &[&q.west, &q.east, &q.south, &q.north, &(q.zoom.floor() as i64), &((MAX_ITEMS + 1) as i64)],
    )?;
    let truncated = rows.len() > MAX_ITEMS;
    let mut items = items(&c, &ul, rows.into_iter().take(MAX_ITEMS).collect(), &adopted)?;
    items.sort_by_key(|i| i.id);
    Ok(UnderlayView {
        items,
        truncated,
        missing: false,
    })
}

/// id を指定して読む。
pub fn get(conn: &Connection, ul_path: Option<&Path>, ids: &[i64]) -> ApiResult<Vec<UnderlayItem>> {
    let path = ul_path
        .filter(|p| p.exists())
        .ok_or_else(|| err(505, "同梱の下絵データがありません"))?;
    let ul = open_underlay(path)?;
    let c = crate::industry::catalog(conn)?;
    let adopted = adopted_map(conn)?;
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let list = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    let rows = read_rows(
        &ul,
        &format!("SELECT {COLS} FROM underlay WHERE id IN ({list}) ORDER BY id"),
        &[],
    )?;
    let found = items(&c, &ul, rows, &adopted)?;
    for id in ids {
        if !found.iter().any(|i| i.id == *id) {
            return Err(err(508, format!("下絵 {id} がありません")));
        }
    }
    Ok(found)
}

/// 下絵の参照（OSM の w<ID> など）。採用した拠点に記録する。
pub fn source_ref(ul_path: &Path, id: i64) -> ApiResult<String> {
    let ul = open_underlay(ul_path)?;
    ul.query_row("SELECT source_ref FROM underlay WHERE id = ?1", [id], |r| {
        r.get(0)
    })
    .map_err(|_| err(508, format!("下絵 {id} がありません")))
}

/// 複数の下絵の参照を1回の接続でまとめて読む。
pub fn source_refs(ul_path: &Path, ids: &[i64]) -> ApiResult<BTreeMap<i64, String>> {
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let ul = open_underlay(ul_path)?;
    let list = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    let sql = format!("SELECT id, source_ref FROM underlay WHERE id IN ({list})");
    let mut st = ul.prepare(&sql).map_err(db)?;
    let rows = st
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .map_err(db)?;
    let mut out = BTreeMap::new();
    for x in rows {
        let (id, sref) = x.map_err(db)?;
        out.insert(id, sref);
    }
    for id in ids {
        if !out.contains_key(id) {
            return Err(err(508, format!("下絵 {id} がありません")));
        }
    }
    Ok(out)
}

/// 範囲を指定した一括採用の候補（FT-208）：範囲の多角形の中に重心がある下絵（未採用）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BulkCandidate {
    #[serde(flatten)]
    pub item: UnderlayItem,
    /// 既定で含める（候補があり、まだ採用していない）
    pub include: bool,
    /// 既定の種類（第1候補）
    pub recipe: Option<String>,
    /// 典型的な面積を超えるときの注意（分割の要否の目安）
    pub warning: Option<String>,
}

pub fn bulk_candidates(
    conn: &Connection,
    ul_path: Option<&Path>,
    area: &[LonLat],
) -> ApiResult<Vec<BulkCandidate>> {
    if area.len() < 3 {
        return Err(err(503, "範囲は3点以上で描いてください").with_entity_ids(vec!["polygon".into()]));
    }
    let (mut w, mut s, mut e, mut n) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in area {
        w = w.min(p[0]);
        e = e.max(p[0]);
        s = s.min(p[1]);
        n = n.max(p[1]);
    }
    let v = query(
        conn,
        ul_path,
        &UnderlayQuery {
            west: w,
            south: s,
            east: e,
            north: n,
            zoom: 22.0,
        },
    )?;
    if v.missing {
        return Err(err(505, "同梱の下絵データがありません"));
    }
    let c = crate::industry::catalog(conn)?;
    let mut out: Vec<BulkCandidate> = v
        .items
        .into_iter()
        .filter(|i| geom::contains(area, geom::centroid(&i.polygon)))
        .map(|i| {
            let recipe = i.hints.first().map(|h| h.recipe.clone());
            let warning = recipe
                .as_ref()
                .and_then(|r| c.recipes.get(r))
                .and_then(|r| crate::sites::area_warning(r, i.area_m2));
            BulkCandidate {
                include: recipe.is_some() && i.adopted_site.is_none() && i.children.is_empty(),
                recipe,
                warning,
                item: i,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        b.item
            .area_m2
            .total_cmp(&a.item.area_m2)
            .then(a.item.id.cmp(&b.item.id))
    });
    Ok(out)
}

/// 下絵の形を切る（FT-207）：切った2つの形と、下絵の面積に合わせた面積。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SplitPart {
    pub polygon: Vec<LonLat>,
    pub area_m2: f64,
}

/// `polygon`（下絵の外周か、前に切った区画）を `knife` で2つに切る。面積は下絵の面積の比で配る
/// （区画の面積の合計は、元の下絵の面積と一致する）。
pub fn split(item: &UnderlayItem, polygon: &[LonLat], knife: &[LonLat]) -> ApiResult<[SplitPart; 2]> {
    let o = geom::origin(&item.polygon);
    let base = geom::area_m2_about(&item.polygon, o);
    if base <= 0.0 {
        return Err(err(509, "下絵の形がありません"));
    }
    let [a, b] = geom::split(polygon, knife).map_err(|e| err(509, e.message_ja()))?;
    let ratio = item.area_m2 / base;
    let part = |p: Vec<LonLat>| SplitPart {
        area_m2: geom::area_m2_about(&p, o) * ratio,
        polygon: p,
    };
    Ok([part(a), part(b)])
}

/// 多角形の内側にある代表点（凹多角形で重心が外に出る場合は耳の三角形の重心を使う）。
fn sample_inside(poly: &[LonLat]) -> LonLat {
    let c = geom::centroid(poly);
    if geom::contains(poly, c) {
        return c;
    }
    let n = poly.len();
    for i in 0..n {
        let (a, b, d) = (poly[(i + n - 1) % n], poly[i], poly[(i + 1) % n]);
        let g = [(a[0] + b[0] + d[0]) / 3.0, (a[1] + b[1] + d[1]) / 3.0];
        if geom::contains(poly, g) {
            return g;
        }
    }
    c
}

/// 採用する形の面積（下絵の外周のままなら下絵の面積。切る・縮めた形は下絵の面積の比で）。
/// 形が下絵より大きい・下絵の外にあるときは誤り（トリミングは縮めるだけ）。
pub fn adopted_area(item: &UnderlayItem, polygon: Option<&[LonLat]>) -> ApiResult<f64> {
    let Some(p) = polygon else { return Ok(item.area_m2) };
    let o = geom::origin(&item.polygon);
    let base = geom::area_m2_about(&item.polygon, o);
    let a = geom::area_m2_about(p, o);
    if !(a > 1.0 && a.is_finite()) {
        return Err(err(509, "採用する形の面積が小さすぎます").with_entity_ids(vec!["polygon".into()]));
    }
    if base <= 0.0 || a > base * 1.001 {
        return Err(err(
            509,
            "採用する形は下絵より大きくできません（トリミングは形を縮めるだけです）",
        )
        .with_entity_ids(vec!["polygon".into()]));
    }
    if !geom::contains(&item.polygon, sample_inside(p)) {
        return Err(err(509, "採用する形が下絵の外にあります").with_entity_ids(vec!["polygon".into()]));
    }
    Ok(a * item.area_m2 / base)
}

// ---------------------------------------------------------------- 書き込みスレッド

pub fn run_query(
    w: &crate::Writer,
    ul: Option<std::path::PathBuf>,
    q: UnderlayQuery,
) -> ApiResult<UnderlayView> {
    w.call(move |st| {
        let s = st.store.as_ref().ok_or_else(crate::writer::no_project)?;
        query(s.conn(), ul.as_deref(), &q)
    })?
}

pub fn run_split(
    w: &crate::Writer,
    ul: Option<std::path::PathBuf>,
    id: i64,
    polygon: Vec<LonLat>,
    knife: Vec<LonLat>,
) -> ApiResult<[SplitPart; 2]> {
    w.call(move |st| {
        let s = st.store.as_ref().ok_or_else(crate::writer::no_project)?;
        let items = get(s.conn(), ul.as_deref(), &[id])?;
        let item = items
            .first()
            .ok_or_else(|| err(508, format!("下絵 {id} がありません")))?;
        split(item, &polygon, &knife)
    })?
}

pub fn run_get(
    w: &crate::Writer,
    ul: Option<std::path::PathBuf>,
    ids: Vec<i64>,
) -> ApiResult<Vec<UnderlayItem>> {
    w.call(move |st| {
        let s = st.store.as_ref().ok_or_else(crate::writer::no_project)?;
        get(s.conn(), ul.as_deref(), &ids)
    })?
}

pub fn run_bulk(
    w: &crate::Writer,
    ul: Option<std::path::PathBuf>,
    area: Vec<LonLat>,
) -> ApiResult<Vec<BulkCandidate>> {
    w.call(move |st| {
        let s = st.store.as_ref().ok_or_else(crate::writer::no_project)?;
        bulk_candidates(s.conn(), ul.as_deref(), &area)
    })?
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(crate) mod tests {
    use super::*;
    use std::path::PathBuf;

    pub(crate) fn sample() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/freight/underlay-test.sqlite")
    }

    /// 試験用の下絵DB の架空の名称（freight-data の synthetic.py と同じ）。どこにも出てはいけない
    pub(crate) const NAMES: [&str; 8] = [
        "架空製鉄所",
        "湾岸工場",
        "食品容器",
        "ダミー運輸",
        "サンプル工業",
        "架空セメント",
        "第二製鋼工場",
        "架空火力発電所",
    ];

    #[test]
    fn query_by_view_and_no_names() {
        let dir = tempfile::tempdir().unwrap();
        let s = crate::netmodel::tests::store(&dir);
        // 東京湾岸の架空の工業地帯（139.80, 35.50 の周り）
        let q = |zoom: f64| UnderlayQuery {
            west: 139.79,
            south: 35.49,
            east: 139.85,
            north: 35.53,
            zoom,
        };
        let all = query(s.conn(), Some(&sample()), &q(18.0)).unwrap();
        assert!(!all.missing && !all.truncated);
        assert_eq!(all.items.len(), 12, "合成の下絵すべて");
        // 表示を始める拡大率より引いた表示では小さい輪郭を出さない
        let far = query(s.conn(), Some(&sample()), &q(11.0)).unwrap();
        assert!(far.items.len() < all.items.len() && far.items.iter().all(|i| i.min_zoom <= 11));
        // 入れ子：製鉄所の敷地（600,000 m²）の内側に製鋼工場
        let mill = all
            .items
            .iter()
            .find(|i| (i.area_m2 - 600_000.0).abs() < 6_000.0)
            .unwrap();
        assert_eq!(mill.children.len(), 1);
        assert_eq!(mill.hints[0].name, "製鉄所");
        assert_eq!(mill.category_label, "工業用地・工場");
        // 穴のあるマルチポリゴンは complex
        assert!(all.items.iter().any(|i| i.complex));
        // FT-210：どこにも名称（社名）が出ない
        let json = serde_json::to_string(&all).unwrap();
        for n in NAMES {
            assert!(!json.contains(n), "{n}");
        }
        // 下絵DB がなければ空
        let none = query(s.conn(), None, &q(18.0)).unwrap();
        assert!(none.missing && none.items.is_empty());
    }

    #[test]
    fn split_and_trim_areas_match_the_underlay() {
        let dir = tempfile::tempdir().unwrap();
        let s = crate::netmodel::tests::store(&dir);
        let all = query(
            s.conn(),
            Some(&sample()),
            &UnderlayQuery {
                west: 139.79,
                south: 35.49,
                east: 139.85,
                north: 35.53,
                zoom: 18.0,
            },
        )
        .unwrap();
        let mill = all
            .items
            .iter()
            .find(|i| (i.area_m2 - 600_000.0).abs() < 6_000.0)
            .unwrap();
        // 敷地を東西に切る：中央を南北に通る線
        let c = geom::centroid(&mill.polygon);
        let knife = [
            geom::from_plane(c, [0.0, -1000.0]),
            geom::from_plane(c, [0.0, 1000.0]),
        ];
        let [a, b] = split(mill, &mill.polygon, &knife).unwrap();
        assert!(
            (a.area_m2 + b.area_m2 - mill.area_m2).abs() < 1e-6 * mill.area_m2,
            "{} {}",
            a.area_m2 + b.area_m2,
            mill.area_m2
        );
        // 片方をさらに切っても合計は同じ
        let k2 = [
            geom::from_plane(c, [-1000.0, 0.0]),
            geom::from_plane(c, [1000.0, 0.0]),
        ];
        let [a1, a2] = split(mill, &a.polygon, &k2).unwrap();
        assert!((a1.area_m2 + a2.area_m2 + b.area_m2 - mill.area_m2).abs() < 1e-6 * mill.area_m2);
        assert_eq!(adopted_area(mill, Some(&a1.polygon)).unwrap(), a1.area_m2);
        assert_eq!(adopted_area(mill, None).unwrap(), mill.area_m2);
        // 大きくする・外へ動かすのは誤り
        let big: Vec<LonLat> = mill
            .polygon
            .iter()
            .map(|p| [c[0] + (p[0] - c[0]) * 1.2, c[1] + (p[1] - c[1]) * 1.2])
            .collect();
        assert_eq!(adopted_area(mill, Some(&big)).unwrap_err().code, "E-IND-509");
        let away: Vec<LonLat> = a1.polygon.iter().map(|p| [p[0] + 0.1, p[1]]).collect();
        assert_eq!(adopted_area(mill, Some(&away)).unwrap_err().code, "E-IND-509");
        let miss = [
            geom::from_plane(c, [5000.0, 0.0]),
            geom::from_plane(c, [6000.0, 0.0]),
        ];
        assert!(split(mill, &mill.polygon, &miss)
            .unwrap_err()
            .message_ja
            .contains("2回"));
        assert_eq!(
            get(s.conn(), Some(&sample()), &[9999]).unwrap_err().code,
            "E-IND-508"
        );
        // 退化多角形（面積 0）は拒否、細い L 字（重心が外に出る凹多角形）の縮めた形は通る
        let flat = vec![
            c,
            geom::from_plane(c, [10.0, 0.0]),
            geom::from_plane(c, [20.0, 0.0]),
        ];
        assert_eq!(adopted_area(mill, Some(&flat)).unwrap_err().code, "E-IND-509");
        let l_pts = |s: f64| -> Vec<LonLat> {
            [
                [0.0, 0.0],
                [200.0 * s, 0.0],
                [200.0 * s, 40.0 * s],
                [40.0 * s, 40.0 * s],
                [40.0 * s, 200.0 * s],
                [0.0, 200.0 * s],
            ]
            .into_iter()
            .map(|q| geom::from_plane(c, q))
            .collect()
        };
        let mut l_item = mill.clone();
        l_item.polygon = l_pts(1.0);
        l_item.area_m2 = geom::area_m2(&l_item.polygon);
        let l_small = l_pts(0.8);
        assert!(!geom::contains(&l_item.polygon, geom::centroid(&l_small)));
        assert!(adopted_area(&l_item, Some(&l_small)).unwrap() > 0.0);
    }
}
