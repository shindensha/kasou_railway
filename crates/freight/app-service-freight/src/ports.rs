//! 港（FT-212・FT-213、F18）：同梱の下絵DB からの取り込み、調整、詳細。
//!
//! 港の位置・港名・種別・港域は同梱データのまま変えない（プレイヤーは新設・移動できない、AC-F18-2）。
//! 変えられるのは、有効・無効、能力の倍率、ふ頭と取扱品目（FPRT-012）。保存は貨物拡張スキーマ v4 の `f_port`。
//!
//! エラーコード（産業）：
//! - E-IND-505 下絵DB（港データ）がない・読めない
//! - E-IND-506 港の調整が正しくない（ふ頭・品目・倍率）
//! - E-IND-507 指定した港がない
//!
//! trace: FT-212, FT-213

use crate::api::{ApiError, ApiResult};
use crate::industry::err;
use crate::netmodel::{diff_tables, Rows, TableList};
use freight_world::calendar::{Calendar, Date};
use freight_world::port::{
    validate_terminals, Direction, ExportSpec, ExportState, ImportSpec, ImportState, LinerSpec, PortDefaults,
    PortKind, Terminal, TerminalKind,
};
use rail_store::edit::RowEdit;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value as Json};
use std::collections::BTreeMap;
use std::path::Path;

fn db(e: impl std::fmt::Display) -> ApiError {
    ApiError::new(rail_core::ErrorCode::new("DB", 21), "港のデータを読み込めません")
        .with_detail(e.to_string())
}

const TABLES: [(&str, &[&str]); 1] = [("f_port", &["id"])];
/// 下絵DB の application_id（'KRFU'）
pub const UNDERLAY_APP_ID: i64 = 0x4B52_4655;
/// 港域がないときの円の半径 [m]（F18 §3.2）
pub const DEFAULT_AREA_RADIUS_M: f64 = 1500.0;
/// 下絵DB がない環境で既存プロジェクトの港を表示するときの出典（AC-F18-7）
const DEFAULT_ATTRIBUTION: &str = "© OpenStreetMap contributors / 国土数値情報（港湾データ）（国土交通省）";

/// 下絵DB の港（読み取りだけ）。
#[derive(Debug, Clone, PartialEq)]
pub struct UnderlayPort {
    pub code: String,
    pub name: String,
    pub kind: PortKind,
    pub enabled: bool,
    pub lon: f64,
    pub lat: f64,
    pub mooring_m: u32,
    pub area: Option<Json>,
}

/// 下絵DB を読み取り専用で開く。
pub fn open_underlay(path: &Path) -> ApiResult<Connection> {
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| {
        err(505, format!("下絵データを開けません：{}", path.display())).with_detail(e.to_string())
    })?;
    let id: i64 = c
        .query_row("PRAGMA application_id", [], |r| r.get(0))
        .map_err(|e| err(505, "下絵データを読めません").with_detail(e.to_string()))?;
    if id != UNDERLAY_APP_ID {
        return Err(err(505, format!("下絵データではありません：{}", path.display())));
    }
    Ok(c)
}

pub fn underlay_ports(ul: &Connection) -> ApiResult<Vec<UnderlayPort>> {
    let mut st = ul
        .prepare("SELECT code, name, kind, enabled, lon, lat, mooring_m, area FROM port ORDER BY code")
        .map_err(db)?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, f64>(4)?,
                r.get::<_, f64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, Option<String>>(7)?,
            ))
        })
        .map_err(db)?;
    let mut out = Vec::new();
    for x in rows {
        let (code, name, kind, en, lon, lat, m, area) = x.map_err(db)?;
        let Some(kind) = PortKind::from_code(&kind) else {
            continue;
        };
        out.push(UnderlayPort {
            code,
            name,
            kind,
            enabled: en != 0,
            lon,
            lat,
            mooring_m: m.max(0) as u32,
            area: area.and_then(|a| serde_json::from_str(&a).ok()),
        });
    }
    Ok(out)
}

/// 出典の表示（AC-F18-7）。
pub fn underlay_attribution(ul: &Connection) -> ApiResult<String> {
    ul.query_row("SELECT value FROM meta WHERE key = 'attribution'", [], |r| {
        r.get(0)
    })
    .map_err(db)
}

/// プロジェクトの港。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Port {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub kind: PortKind,
    pub lon: f64,
    pub lat: f64,
    pub area: Option<Json>,
    pub mooring_m: u32,
    pub enabled: bool,
    pub capacity_factor: f64,
    /// 調整したふ頭（None は既定値）
    pub terminals: Option<Vec<Terminal>>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ports(pub BTreeMap<i64, Port>);

fn obj(v: Json) -> Map<String, Json> {
    match v {
        Json::Object(m) => m,
        _ => Map::new(),
    }
}

impl Ports {
    fn to_rows(&self) -> Rows {
        let mut out = Rows::new();
        for (&id, p) in &self.0 {
            out.insert(
                ("f_port", vec![id]),
                obj(json!({
                    "id": id, "code": p.code, "name": p.name, "kind": p.kind.code(),
                    "lon": p.lon, "lat": p.lat,
                    "area_json": p.area.as_ref().map(|a| a.to_string()),
                    "mooring_m": p.mooring_m, "enabled": i64::from(p.enabled),
                    "capacity_factor": p.capacity_factor,
                    "terminals_json": p.terminals.as_ref().map(|t| serde_json::to_string(t).unwrap_or_default()),
                })),
            );
        }
        out
    }
}

pub fn load(conn: &Connection) -> ApiResult<Ports> {
    let mut st = conn
        .prepare(
            "SELECT id, code, name, kind, lon, lat, area_json, mooring_m, enabled, capacity_factor, terminals_json \
             FROM f_port ORDER BY id",
        )
        .map_err(db)?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, f64>(4)?,
                r.get::<_, f64>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, i64>(8)?,
                r.get::<_, f64>(9)?,
                r.get::<_, Option<String>>(10)?,
            ))
        })
        .map_err(db)?;
    let mut out = Ports::default();
    for x in rows {
        let (id, code, name, kind, lon, lat, area, m, en, f, terms) = x.map_err(db)?;
        out.0.insert(
            id,
            Port {
                id,
                code,
                name,
                kind: PortKind::from_code(&kind).ok_or_else(|| db(format!("港の種別 {kind}")))?,
                lon,
                lat,
                area: match area {
                    Some(a) => Some(serde_json::from_str(&a).map_err(db)?),
                    None => None,
                },
                mooring_m: m.max(0) as u32,
                enabled: en != 0,
                capacity_factor: f,
                terminals: match terms {
                    Some(t) => Some(serde_json::from_str(&t).map_err(db)?),
                    None => None,
                },
            },
        );
    }
    Ok(out)
}

pub fn changes(label: impl Into<String>, old: &Ports, new: &Ports) -> RowEdit {
    let tables: &TableList = &TABLES;
    RowEdit::new(label, diff_tables(tables, &old.to_rows(), &new.to_rows()))
}

/// 下絵DB の港のうち、まだプロジェクトにないものを足す（港湾コードで照合。既にある港は変えない）。
pub fn with_imported(old: &Ports, ul: &[UnderlayPort]) -> Ports {
    let mut s = old.clone();
    let have: Vec<String> = s.0.values().map(|p| p.code.clone()).collect();
    let mut id = s.0.keys().next_back().copied().unwrap_or(0);
    for u in ul {
        if have.contains(&u.code) {
            continue;
        }
        id += 1;
        s.0.insert(
            id,
            Port {
                id,
                code: u.code.clone(),
                name: u.name.clone(),
                kind: u.kind,
                lon: u.lon,
                lat: u.lat,
                area: u.area.clone(),
                mooring_m: u.mooring_m,
                enabled: u.enabled,
                capacity_factor: 1.0,
                terminals: None,
            },
        );
    }
    s
}

/// 港の調整（位置・港名・種別は持たない。知らない項目は受け付けない：AC-F18-2）。
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortUpdate {
    pub id: i64,
    pub enabled: bool,
    pub capacity_factor: f64,
    /// None は既定値に戻す
    #[serde(default)]
    pub terminals: Option<Vec<Terminal>>,
}

/// 港の操作（画面から）。
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum PortEdit {
    /// 同梱の港データを取り込む
    Import,
    Update {
        update: PortUpdate,
    },
}

pub fn apply_update(
    c: &freight_world::catalog::Catalog,
    old: &Ports,
    u: &PortUpdate,
) -> ApiResult<(Ports, String)> {
    let mut s = old.clone();
    let p =
        s.0.get_mut(&u.id)
            .ok_or_else(|| err(507, format!("港 {} がありません", u.id)))?;
    if !(u.capacity_factor > 0.0 && u.capacity_factor <= 20.0) {
        return Err(err(506, "能力の倍率は 0 より大きく 20 以下にしてください")
            .with_entity_ids(vec!["capacity_factor".into()]));
    }
    if let Some(ts) = &u.terminals {
        let e = validate_terminals(ts, |x| c.products.contains_key(x));
        if !e.is_empty() {
            return Err(err(506, e.join("。")).with_entity_ids(vec!["terminals".into()]));
        }
    }
    p.enabled = u.enabled;
    p.capacity_factor = u.capacity_factor;
    p.terminals = u.terminals.clone();
    let label = format!("{}を調整", p.name);
    Ok((s, label))
}

/// ふ頭（調整したものか既定値）。
pub fn terminals_of(d: &PortDefaults, p: &Port) -> Vec<Terminal> {
    p.terminals
        .clone()
        .unwrap_or_else(|| d.terminals_for(p.kind, p.mooring_m, p.capacity_factor))
}

/// 港の表示（一覧・地図）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PortView {
    #[serde(flatten)]
    pub port: Port,
    pub kind_label: &'static str,
    /// 港の規模（種別の倍率 × 係留施設延長の補正）
    pub scale: f64,
    pub terminal_kinds: Vec<TerminalKind>,
    pub custom_terminals: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PortsView {
    pub ports: Vec<PortView>,
    /// 同梱の下絵DB があり、まだ取り込んでいない港の数
    pub importable: usize,
    /// 出典の表示（AC-F18-7）
    pub attribution: Option<String>,
    pub focus: Option<i64>,
}

fn defaults() -> ApiResult<PortDefaults> {
    PortDefaults::builtin().map_err(ApiError::internal)
}

pub fn view_of(d: &PortDefaults, p: &Port) -> PortView {
    PortView {
        kind_label: p.kind.label(),
        scale: d.scale(p.kind, p.mooring_m),
        terminal_kinds: terminals_of(d, p).iter().map(|t| t.kind).collect(),
        custom_terminals: p.terminals.is_some(),
        port: p.clone(),
    }
}

pub fn view(conn: &Connection, underlay: Option<&Path>, focus: Option<i64>) -> ApiResult<PortsView> {
    let d = defaults()?;
    let ports = load(conn)?;
    let (importable, attribution) = match underlay {
        Some(path) if path.exists() => {
            let ul = open_underlay(path)?;
            let all = underlay_ports(&ul)?;
            let have: Vec<&str> = ports.0.values().map(|p| p.code.as_str()).collect();
            (
                all.iter().filter(|u| !have.contains(&u.code.as_str())).count(),
                underlay_attribution(&ul).ok(),
            )
        }
        _ => (
            0,
            (!ports.0.is_empty()).then(|| DEFAULT_ATTRIBUTION.to_string()),
        ),
    };
    Ok(PortsView {
        ports: ports.0.values().map(|p| view_of(&d, p)).collect(),
        importable,
        attribution,
        focus,
    })
}

// ---------------------------------------------------------------- 詳細

/// 品目ごとの見通し（60日、内陸の引き取り・持ち込みが月間の量の 1/30 ずつ毎日あるとき）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TradeOutlook {
    pub direction: Direction,
    pub product: String,
    pub name: String,
    pub monthly_t: f64,
    pub ship_lot_t: f64,
    pub lead_time_days: u32,
    /// 期間中の入港（輸入）・出港（輸出）の隻数
    pub ships: u32,
    /// 輸入：在庫切れの日数
    pub stockout_days: u32,
    /// 輸入：最も少ない在庫・平均の在庫 [t]（在庫日数 ＝ 在庫 ÷ 1日の量）
    pub min_stock_t: f64,
    pub avg_stock_t: f64,
    /// 最初の入港予定日
    pub first_eta: Option<Date>,
}

/// ふ頭の詳細。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TerminalDetail {
    pub kind: TerminalKind,
    pub storage: f64,
    pub handling_per_day: f64,
    pub gate_per_day: f64,
    pub free_time_days: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub liner_weekday: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cutoff_minute: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub box_t: Option<f64>,
    pub label: &'static str,
    pub unit: &'static str,
    pub trades: Vec<TradeOutlook>,
    /// コンテナ：次の入港日・出港日・締切（"水 17:00"）・1便の輸入個数
    pub next_call: Option<Date>,
    pub next_departure: Option<Date>,
    pub cutoff: Option<String>,
    pub import_boxes_per_call: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PortDetail {
    #[serde(flatten)]
    pub view: PortView,
    /// ふ頭ごとの詳細（`terminals` は調整の値なので別の名前）
    pub terminal_details: Vec<TerminalDetail>,
    /// 足せるふ頭（この港の規模の既定値）
    pub available_terminals: Vec<Terminal>,
    /// 品目 ID → 表示名（ふ頭を追加した直後の表示にも使う）
    pub product_names: BTreeMap<String, String>,
    pub outlook_days: u32,
}

const WD: [&str; 7] = ["月", "火", "水", "木", "金", "土", "日"];

pub fn detail_of(c: &freight_world::catalog::Catalog, d: &PortDefaults, p: &Port, days: u32) -> PortDetail {
    let cal = Calendar::default();
    let name = |x: &str| {
        c.products
            .get(x)
            .map_or_else(|| x.to_string(), |y| y.name.clone())
    };
    let mut terms = Vec::new();
    for t in terminals_of(d, p) {
        let mut trades = Vec::new();
        for x in &t.trades {
            let per_day_kg = (x.monthly_t * 1000.0 / 30.0).round() as i64;
            let mut o = TradeOutlook {
                direction: x.direction,
                product: x.product.clone(),
                name: name(&x.product),
                monthly_t: x.monthly_t,
                ship_lot_t: x.ship_lot_t,
                lead_time_days: x.lead_time_days,
                ships: 0,
                stockout_days: 0,
                min_stock_t: 0.0,
                avg_stock_t: 0.0,
                first_eta: None,
            };
            if t.kind != TerminalKind::Container {
                match x.direction {
                    Direction::Import => {
                        let spec = ImportSpec::from_trade(&t, x, true);
                        let mut s = ImportState {
                            stock_kg: spec.reorder_point_kg.min(spec.storage_kg),
                            ..Default::default()
                        };
                        let mut min = i64::MAX;
                        let mut sum = 0i64;
                        let mut arrivals = 0;
                        for day in 0..i64::from(days) {
                            let r = s.daily_step(&spec, day, per_day_kg);
                            if r.arrived_kg > 0 {
                                arrivals += 1;
                            }
                            if o.first_eta.is_none() {
                                o.first_eta = r.ordered_eta.map(|e| cal.date(e));
                            }
                            min = min.min(r.stock_kg);
                            sum += r.stock_kg;
                        }
                        o.ships = arrivals;
                        o.stockout_days = s.stockout_days;
                        o.min_stock_t = if days == 0 { 0.0 } else { min as f64 / 1000.0 };
                        o.avg_stock_t = sum as f64 / 1000.0 / f64::from(days.max(1));
                    }
                    Direction::Export => {
                        let spec = ExportSpec::from_trade(&t, x);
                        let mut s = ExportState::default();
                        let mut sum = 0i64;
                        for day in 0..i64::from(days) {
                            s.receive(&spec, per_day_kg);
                            s.daily_step(&spec, day);
                            if o.first_eta.is_none() {
                                o.first_eta = s.call_eta.map(|e| cal.date(e));
                            }
                            sum += s.stock_kg;
                        }
                        o.ships = s.ships;
                        o.avg_stock_t = sum as f64 / 1000.0 / f64::from(days.max(1));
                    }
                }
            }
            trades.push(o);
        }
        let liner = LinerSpec::from_terminal(&t);
        let (next_call, next_departure, cutoff, boxes) = match &liner {
            Some(l) => {
                let c0 = l.next_call(&cal, 0);
                (
                    Some(cal.date(c0)),
                    Some(cal.date(c0 + 1)),
                    Some(format!(
                        "{} {:02}:{:02}",
                        WD[l.weekday as usize % 7],
                        l.cutoff_minute / 60,
                        l.cutoff_minute % 60
                    )),
                    Some(l.import_boxes.values().sum()),
                )
            }
            None => (None, None, None, None),
        };
        terms.push(TerminalDetail {
            kind: t.kind,
            storage: t.storage,
            handling_per_day: t.handling_per_day,
            gate_per_day: t.gate_per_day,
            free_time_days: t.free_time_days,
            liner_weekday: t.liner_weekday,
            cutoff_minute: t.cutoff_minute,
            box_t: t.box_t,
            label: t.kind.label(),
            unit: t.kind.unit(),
            trades,
            next_call,
            next_departure,
            cutoff,
            import_boxes_per_call: boxes,
        });
    }
    let have: Vec<TerminalKind> = terms.iter().map(|t| t.kind).collect();
    let scale = d.scale(p.kind, p.mooring_m) * p.capacity_factor;
    let product_names = c
        .products
        .iter()
        .map(|(k, v)| (k.clone(), v.name.clone()))
        .collect();
    PortDetail {
        view: view_of(d, p),
        available_terminals: TerminalKind::ALL
            .into_iter()
            .filter(|k| !have.contains(k))
            .filter_map(|k| d.terminal(k, scale))
            .collect(),
        terminal_details: terms,
        product_names,
        outlook_days: days,
    }
}

pub fn detail(conn: &Connection, id: i64, days: u32) -> ApiResult<PortDetail> {
    let c = crate::industry::catalog(conn)?;
    let ports = load(conn)?;
    let p = ports
        .0
        .get(&id)
        .ok_or_else(|| err(507, format!("港 {id} がありません")))?;
    Ok(detail_of(&c, &defaults()?, p, days.clamp(7, 120)))
}

// ---------------------------------------------------------------- 書き込みスレッド

pub fn list(w: &crate::Writer, underlay: Option<std::path::PathBuf>) -> ApiResult<PortsView> {
    w.call(move |st| {
        let s = st.store.as_ref().ok_or_else(crate::writer::no_project)?;
        view(s.conn(), underlay.as_deref(), None)
    })?
}

pub fn edit(w: &crate::Writer, underlay: Option<std::path::PathBuf>, e: PortEdit) -> ApiResult<PortsView> {
    w.call(move |st| {
        let s = st.store.as_mut().ok_or_else(crate::writer::no_project)?;
        let old = load(s.conn())?;
        let (new, label, focus) = match &e {
            PortEdit::Import => {
                let path = underlay
                    .as_deref()
                    .filter(|p| p.exists())
                    .ok_or_else(|| err(505, "同梱の下絵データ（港データ）がありません"))?;
                let ul = open_underlay(path)?;
                let new = with_imported(&old, &underlay_ports(&ul)?);
                let n = new.0.len() - old.0.len();
                (new, format!("港データを取り込む（{n} 港）"), None)
            }
            PortEdit::Update { update } => {
                let c = crate::industry::catalog(s.conn())?;
                let (new, label) = apply_update(&c, &old, update)?;
                (new, label, Some(update.id))
            }
        };
        let ed = changes(label, &old, &new);
        if !ed.changes.is_empty() {
            st.history.execute(s, Box::new(ed))?;
        }
        view(s.conn(), underlay.as_deref(), focus)
    })?
}

pub fn get_detail(w: &crate::Writer, id: i64, days: u32) -> ApiResult<PortDetail> {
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
    use std::path::PathBuf;

    fn sample() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures/freight/underlay-test.sqlite")
    }

    #[test]
    fn import_from_underlay_and_adjust_with_undo() {
        let ul = open_underlay(&sample()).unwrap();
        let ups = underlay_ports(&ul).unwrap();
        // 合成の港：国際戦略・国際拠点・重要・地方 1 港ずつ（56条港湾は収録しない）
        assert_eq!(ups.len(), 4);
        assert!(underlay_attribution(&ul).unwrap().contains("OpenStreetMap"));
        let dir = tempfile::tempdir().unwrap();
        let mut s = crate::netmodel::tests::store(&dir);
        let mut h: History<rail_store::Store> = History::default();
        let v = view(s.conn(), Some(&sample()), None).unwrap();
        assert_eq!((v.ports.len(), v.importable), (0, 4));
        // 取り込む
        let old = load(s.conn()).unwrap();
        let new = with_imported(&old, &ups);
        h.execute(&mut s, Box::new(changes("取り込む", &old, &new)))
            .unwrap();
        let v = view(s.conn(), Some(&sample()), None).unwrap();
        assert_eq!((v.ports.len(), v.importable), (4, 0));
        let a = v.ports.iter().find(|p| p.port.code == "13001").unwrap();
        assert_eq!((a.port.name.as_str(), a.kind_label), ("架空湾港", "国際戦略港湾"));
        assert!(a.port.area.is_some() && a.port.enabled);
        let local = v.ports.iter().find(|p| p.port.kind == PortKind::Local).unwrap();
        assert!(!local.port.enabled, "地方港湾は既定で無効");
        assert_eq!(local.terminal_kinds, [TerminalKind::General]);
        // 2回取り込んでも増えない
        let again = with_imported(&load(s.conn()).unwrap(), &ups);
        assert_eq!(again, load(s.conn()).unwrap());
        // 調整：地方港湾を有効に、倍率 2、ふ頭を一般貨物＋ばら積みに
        let c = crate::industry::catalog(s.conn()).unwrap();
        let d = PortDefaults::builtin().unwrap();
        let mut ts = d.terminals_for(PortKind::Local, 0, 2.0);
        ts.push(
            d.terminals_for(PortKind::Major, 0, 1.0)
                .into_iter()
                .find(|t| t.kind == TerminalKind::Bulk)
                .unwrap(),
        );
        let old = load(s.conn()).unwrap();
        let (new, label) = apply_update(
            &c,
            &old,
            &PortUpdate {
                id: local.port.id,
                enabled: true,
                capacity_factor: 2.0,
                terminals: Some(ts.clone()),
            },
        )
        .unwrap();
        h.execute(&mut s, Box::new(changes(label, &old, &new))).unwrap();
        let p = load(s.conn()).unwrap().0[&local.port.id].clone();
        assert!(p.enabled && p.capacity_factor == 2.0);
        assert_eq!(p.terminals.as_ref().unwrap(), &ts);
        assert_eq!(
            (p.lon, p.lat),
            (local.port.lon, local.port.lat),
            "位置は変わらない"
        );
        // 誤り
        let bad = |u: PortUpdate| apply_update(&c, &load(s.conn()).unwrap(), &u).unwrap_err();
        assert_eq!(
            bad(PortUpdate {
                id: 99,
                enabled: true,
                capacity_factor: 1.0,
                terminals: None
            })
            .code,
            "E-IND-507"
        );
        assert_eq!(
            bad(PortUpdate {
                id: 1,
                enabled: true,
                capacity_factor: 0.0,
                terminals: None
            })
            .code,
            "E-IND-506"
        );
        let mut t2 = ts.clone();
        t2[0].trades[0].product = "gold".into();
        let e = bad(PortUpdate {
            id: 1,
            enabled: true,
            capacity_factor: 1.0,
            terminals: Some(t2),
        });
        assert!(e.message_ja.contains("gold"));
        // 元に戻す → 取り込む前まで戻る
        h.undo(&mut s).unwrap();
        assert!(load(s.conn()).unwrap().0[&local.port.id].terminals.is_none());
        h.undo(&mut s).unwrap();
        assert!(load(s.conn()).unwrap().0.is_empty());
    }

    /// AC-F18-2：港は新設・移動できない（位置・港名・種別を含む調整は受け付けない）
    #[test]
    fn ports_cannot_be_created_or_moved() {
        let ok: PortEdit =
            serde_json::from_str(r#"{"op":"update","update":{"id":1,"enabled":true,"capacity_factor":1.0}}"#)
                .unwrap();
        assert!(matches!(ok, PortEdit::Update { .. }));
        for bad in [
            r#"{"op":"update","update":{"id":1,"enabled":true,"capacity_factor":1.0,"lon":139.0,"lat":35.0}}"#,
            r#"{"op":"update","update":{"id":1,"enabled":true,"capacity_factor":1.0,"kind":"strategic"}}"#,
            r#"{"op":"create","port":{"name":"新しい港","lon":139.0,"lat":35.0}}"#,
            r#"{"op":"move","id":1,"lon":139.0,"lat":35.0}"#,
        ] {
            assert!(serde_json::from_str::<PortEdit>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn detail_has_terminals_and_liner() {
        let c = crate::industry::builtin().unwrap();
        let d = PortDefaults::builtin().unwrap();
        let p = Port {
            id: 1,
            code: "13003".into(),
            name: "第三架空港".into(),
            kind: PortKind::Major,
            lon: 139.9,
            lat: 35.5,
            area: None,
            mooring_m: 0,
            enabled: true,
            capacity_factor: 1.0,
            terminals: None,
        };
        let x = detail_of(&c, &d, &p, 60);
        assert_eq!(x.terminal_details.len(), 3);
        let avail: Vec<TerminalKind> = x.available_terminals.iter().map(|t| t.kind).collect();
        assert_eq!(avail, [TerminalKind::Liquid]);
        let ct = &x.terminal_details[0];
        assert_eq!(ct.kind, TerminalKind::Container);
        assert_eq!(ct.cutoff.as_deref(), Some("水 17:00"));
        assert_eq!(ct.next_call, Some(Date { y: 2027, m: 4, d: 7 }));
        assert_eq!(ct.next_departure, Some(Date { y: 2027, m: 4, d: 8 }));
        assert_eq!(ct.import_boxes_per_call, Some(140 + 93));
        let bulk = x
            .terminal_details
            .iter()
            .find(|t| t.kind == TerminalKind::Bulk)
            .unwrap();
        let coal = bulk.trades.iter().find(|t| t.product == "coal").unwrap();
        assert_eq!(coal.name, "石炭");
        // 石炭 120,000 t/月（4,000 t/日）・1隻 60,000 t：自動調整の発注点で60日に数隻入港
        assert!(coal.ships >= 2, "{}", coal.ships);
        let cement = bulk.trades.iter().find(|t| t.product == "cement").unwrap();
        assert!(cement.ships >= 2, "{}", cement.ships);
        assert_eq!(detail_of(&c, &d, &p, 60), detail_of(&c, &d, &p, 60));
        // JSON に重複キー "trades" が出ないこと、および追加用ふ頭の品目名も含まれること
        let raw = serde_json::to_string(&x.terminal_details).unwrap();
        assert_eq!(raw.matches("\"trades\":").count(), x.terminal_details.len());
        assert_eq!(x.product_names.get("crude_oil").map(String::as_str), Some("原油"));
    }

    #[test]
    fn underlay_app_id_check_and_fallback_attribution() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("wrong.sqlite");
        let conn = Connection::open(&bad).unwrap();
        conn.execute("PRAGMA application_id = 1234", []).unwrap();
        drop(conn);
        let e = open_underlay(&bad).unwrap_err();
        assert_eq!(e.code, "E-IND-505");
        // 取り込み済みの港があれば下絵DB がなくても出典が落ちない
        let mut s = crate::netmodel::tests::store(&dir);
        let ul = open_underlay(&sample()).unwrap();
        let old = load(s.conn()).unwrap();
        let new = with_imported(&old, &underlay_ports(&ul).unwrap());
        let mut h: History<rail_store::Store> = History::default();
        h.execute(&mut s, Box::new(changes("取り込む", &old, &new)))
            .unwrap();
        let v = view(s.conn(), None, None).unwrap();
        assert!(v.attribution.as_deref().unwrap().contains("OpenStreetMap"));
        // 月間量 0 の輸入品目は見通しで船が来ない
        let c = crate::industry::builtin().unwrap();
        let d = PortDefaults::builtin().unwrap();
        let mut p = v.ports[0].port.clone();
        let mut ts = d.terminals_for(p.kind, p.mooring_m, 1.0);
        for t in &mut ts {
            for x in &mut t.trades {
                x.monthly_t = 0.0;
            }
        }
        p.terminals = Some(ts);
        let det = detail_of(&c, &d, &p, 60);
        let bulk = det
            .terminal_details
            .iter()
            .find(|t| t.kind == TerminalKind::Bulk)
            .unwrap();
        assert!(bulk.trades.iter().all(|x| x.ships == 0 && x.first_eta.is_none()));
    }
}
