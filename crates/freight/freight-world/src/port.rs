//! 港（F18、FT-212・FT-213）：ふ頭の既定値と、船の入出港の計算。
//!
//! - ばら積み・液体の輸入：発注点方式（§4.1）。港の在庫＋入港予定量が発注点以下になったら、
//!   今日＋調達リードタイムに1隻（ship_lot）を予定する。入港したら荷役能力の範囲で毎日陸揚げし、
//!   保管が満杯なら陸揚げを止める（滞船）。発注点の自動調整（発注点 ≥ リードタイム × 直近7日の平均引き取り量）を選べる
//! - ばら積み・一般貨物の輸出：たまったら出す方式（§4.3）。1隻分たまると船を呼び（既定 5日後に入港）、
//!   荷役能力の範囲で毎日積む。保管が満杯ならその品目の受け入れを止める
//! - コンテナ：定期便方式（§4.2、FT-213）。曜日固定で入港し翌日出港。入港日に輸入コンテナが一度にヤードに置かれる。
//!   輸出コンテナは入港日の締切（既定 17:00）までに着いたものを積み、遅れたものは次の便に回る（納期遅れ）
//!
//! 重さは kg の整数（生産エンジンと同じ）。
//!
//! trace: FT-212, FT-213

use crate::calendar::{Calendar, Day};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

/// 港湾法上の種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortKind {
    /// 国際戦略港湾
    Strategic,
    /// 国際拠点港湾
    Hub,
    /// 重要港湾
    Major,
    /// 地方港湾
    Local,
}

impl PortKind {
    pub fn code(self) -> &'static str {
        match self {
            Self::Strategic => "strategic",
            Self::Hub => "hub",
            Self::Major => "major",
            Self::Local => "local",
        }
    }

    pub fn from_code(s: &str) -> Option<Self> {
        Some(match s {
            "strategic" => Self::Strategic,
            "hub" => Self::Hub,
            "major" => Self::Major,
            "local" => Self::Local,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Strategic => "国際戦略港湾",
            Self::Hub => "国際拠点港湾",
            Self::Major => "重要港湾",
            Self::Local => "地方港湾",
        }
    }
}

/// ふ頭の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalKind {
    Container,
    Bulk,
    Liquid,
    General,
}

impl TerminalKind {
    pub const ALL: [Self; 4] = [Self::Container, Self::Bulk, Self::Liquid, Self::General];

    pub fn code(self) -> &'static str {
        match self {
            Self::Container => "container",
            Self::Bulk => "bulk",
            Self::Liquid => "liquid",
            Self::General => "general",
        }
    }

    pub fn from_code(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.code() == s)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Container => "コンテナふ頭",
            Self::Bulk => "ばら積みふ頭",
            Self::Liquid => "液体ふ頭",
            Self::General => "一般貨物ふ頭",
        }
    }

    /// 量の単位（コンテナは個、ほかは t）
    pub fn unit(self) -> &'static str {
        if self == Self::Container {
            "個"
        } else {
            "t"
        }
    }
}

/// 輸入か輸出か。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Import,
    Export,
}

/// 品目ごとの取扱（月間の量・1隻の量・リードタイム）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TradeSpec {
    pub direction: Direction,
    pub product: String,
    pub monthly_t: f64,
    pub ship_lot_t: f64,
    pub lead_time_days: u32,
}

/// ふ頭（規模を掛けた後の値）。コンテナふ頭の保管・荷役は個数、ほかは t。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Terminal {
    pub kind: TerminalKind,
    pub storage: f64,
    pub handling_per_day: f64,
    pub gate_per_day: f64,
    pub free_time_days: u32,
    pub trades: Vec<TradeSpec>,
    /// 定期便の入港の曜日（0 ＝ 月曜、コンテナふ頭）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub liner_weekday: Option<u32>,
    /// 輸出の締切（入港日の 0 時からの分、コンテナふ頭）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cutoff_minute: Option<u32>,
    /// 1個あたりの重さ [t]（コンテナふ頭）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub box_t: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct KindDef {
    scale: f64,
    mooring_ref_m: f64,
    terminals: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct TerminalDef {
    storage: f64,
    handling_per_day: f64,
    gate_per_day: f64,
    free_time_days: u32,
    #[serde(default)]
    liner_weekday: Option<u32>,
    #[serde(default)]
    cutoff_minute: Option<u32>,
    #[serde(default)]
    box_t: Option<f64>,
    #[serde(default)]
    trade: Vec<TradeSpec>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct DefaultsFile {
    kind: BTreeMap<String, KindDef>,
    terminal: BTreeMap<String, TerminalDef>,
}

/// 港の既定値（`data/ports.toml`）。
#[derive(Debug, Clone, PartialEq)]
pub struct PortDefaults {
    kinds: BTreeMap<PortKind, KindDef>,
    terminals: BTreeMap<TerminalKind, TerminalDef>,
}

pub const PORTS_TOML: &str = include_str!("../data/ports.toml");

impl PortDefaults {
    pub fn from_toml(s: &str) -> Result<Self, String> {
        let f: DefaultsFile = toml::from_str(s).map_err(|e| e.to_string())?;
        let mut kinds = BTreeMap::new();
        for (k, v) in f.kind {
            let kind = PortKind::from_code(&k).ok_or_else(|| format!("港の種別「{k}」が正しくありません"))?;
            for t in &v.terminals {
                if TerminalKind::from_code(t).is_none() {
                    return Err(format!("ふ頭の種類「{t}」が正しくありません"));
                }
            }
            kinds.insert(kind, v);
        }
        let mut terminals = BTreeMap::new();
        for (k, v) in f.terminal {
            let kind =
                TerminalKind::from_code(&k).ok_or_else(|| format!("ふ頭の種類「{k}」が正しくありません"))?;
            terminals.insert(kind, v);
        }
        for k in [
            PortKind::Strategic,
            PortKind::Hub,
            PortKind::Major,
            PortKind::Local,
        ] {
            if !kinds.contains_key(&k) {
                return Err(format!("港の種別「{}」の既定値がありません", k.code()));
            }
        }
        Ok(Self { kinds, terminals })
    }

    pub fn builtin() -> Result<Self, String> {
        Self::from_toml(PORTS_TOML)
    }

    /// 港の規模（種別の倍率 × 係留施設延長による補正 0.5〜2.0。延長が 0 なら補正しない）。
    pub fn scale(&self, kind: PortKind, mooring_m: u32) -> f64 {
        let Some(k) = self.kinds.get(&kind) else {
            return 1.0;
        };
        let corr = if mooring_m == 0 || k.mooring_ref_m <= 0.0 {
            1.0
        } else {
            (f64::from(mooring_m) / k.mooring_ref_m).clamp(0.5, 2.0)
        };
        k.scale * corr
    }

    /// 種別と係留施設延長・能力の倍率から、既定のふ頭。
    pub fn terminals_for(&self, kind: PortKind, mooring_m: u32, factor: f64) -> Vec<Terminal> {
        let s = self.scale(kind, mooring_m) * factor;
        let Some(k) = self.kinds.get(&kind) else {
            return vec![];
        };
        k.terminals
            .iter()
            .filter_map(|t| TerminalKind::from_code(t))
            .filter_map(|tk| self.terminal(tk, s))
            .collect()
    }

    /// ふ頭の既定値を規模 `s` で（ふ頭を足すときにも使う）。
    pub fn terminal(&self, tk: TerminalKind, s: f64) -> Option<Terminal> {
        let d = self.terminals.get(&tk)?;
        Some(Terminal {
            kind: tk,
            storage: (d.storage * s).round().max(1.0),
            handling_per_day: (d.handling_per_day * s).round().max(1.0),
            gate_per_day: (d.gate_per_day * s).round().max(1.0),
            free_time_days: d.free_time_days,
            trades: d
                .trade
                .iter()
                .map(|x| TradeSpec {
                    monthly_t: (x.monthly_t * s).round(),
                    ..x.clone()
                })
                .collect(),
            liner_weekday: d.liner_weekday,
            cutoff_minute: d.cutoff_minute,
            box_t: d.box_t,
        })
    }
}

/// ふ頭の設定の検証（プレイヤーの調整、FPRT-012）。誤りの一覧。
pub fn validate_terminals(ts: &[Terminal], known_product: impl Fn(&str) -> bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut kinds = Vec::new();
    for t in ts {
        let l = t.kind.label();
        if kinds.contains(&t.kind) {
            out.push(format!("{l}が2つあります"));
        }
        kinds.push(t.kind);
        for (v, what) in [
            (t.storage, "保管容量"),
            (t.handling_per_day, "荷役能力"),
            (t.gate_per_day, "陸側の能力"),
        ] {
            if !(v > 0.0 && v.is_finite()) {
                out.push(format!("{l}の{what}は 0 より大きくしてください"));
            }
        }
        if t.kind == TerminalKind::Container {
            if !t.liner_weekday.is_some_and(|w| w < 7) {
                out.push(format!("{l}の定期便の曜日がありません"));
            }
            if !t.cutoff_minute.is_some_and(|m| m < 1440) {
                out.push(format!("{l}の締切の時刻が正しくありません"));
            }
            if !t.box_t.is_some_and(|b| b > 0.0 && b.is_finite()) {
                out.push(format!("{l}の1個あたりの重さがありません"));
            }
        }
        let mut seen = Vec::new();
        for x in &t.trades {
            if !known_product(&x.product) {
                out.push(format!("{l}の品目「{}」がありません", x.product));
            }
            if seen.contains(&(x.direction, x.product.as_str())) {
                out.push(format!("{l}の品目「{}」が重複しています", x.product));
            }
            seen.push((x.direction, x.product.as_str()));
            if !(x.monthly_t >= 0.0 && x.monthly_t.is_finite())
                || !(x.ship_lot_t > 0.0 && x.ship_lot_t.is_finite())
                || kg(x.ship_lot_t) <= 0
            {
                out.push(format!("{l}の「{}」の量が正しくありません", x.product));
            }
            if x.lead_time_days > 120 {
                out.push(format!("{l}の「{}」のリードタイムは 120 日までです", x.product));
            }
        }
    }
    out
}

fn kg(t: f64) -> i64 {
    (t * 1000.0).round() as i64
}

// ---------------------------------------------------------------- ばら積み・液体の輸入（発注点方式）

/// 輸入の仕様（1品目）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportSpec {
    /// 船からの荷役能力 [kg/日]
    pub handling_kg: i64,
    /// 保管容量 [kg]
    pub storage_kg: i64,
    /// 1隻の量 [kg]
    pub ship_lot_kg: i64,
    pub lead_time_days: u32,
    /// 発注点 [kg]（既定 ＝ 月間の量 × 0.5）
    pub reorder_point_kg: i64,
    /// 発注点を「リードタイム × 直近7日の平均引き取り量」以上に引き上げる
    pub auto_reorder: bool,
}

impl ImportSpec {
    pub fn from_trade(t: &Terminal, x: &TradeSpec, auto_reorder: bool) -> Self {
        Self {
            handling_kg: kg(t.handling_per_day),
            storage_kg: kg(t.storage),
            ship_lot_kg: kg(x.ship_lot_t),
            lead_time_days: x.lead_time_days,
            reorder_point_kg: kg(x.monthly_t * 0.5),
            auto_reorder,
        }
    }
}

/// 入港予定。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShipCall {
    pub eta: Day,
    pub qty_kg: i64,
}

/// 輸入の状態。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ImportState {
    pub stock_kg: i64,
    /// 入港予定（早い順）
    pub calls: VecDeque<ShipCall>,
    /// 岸壁で陸揚げを待つ量 [kg]
    pub at_berth_kg: i64,
    /// 直近の引き取りの要求 [kg/日]（最大7日）
    pub demand_hist: VecDeque<i64>,
    /// 累計：滞船の日数、在庫切れの日数、頼んだ船の数
    pub stalled_days: u32,
    pub stockout_days: u32,
    pub ships_ordered: u32,
}

/// 輸入の1日の結果。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ImportDay {
    pub day: Day,
    pub arrived_kg: i64,
    pub unloaded_kg: i64,
    pub out_kg: i64,
    pub short_kg: i64,
    pub stock_kg: i64,
    /// 今日頼んだ船の入港予定日
    pub ordered_eta: Option<Day>,
    pub stalled: bool,
}

impl ImportState {
    pub fn pending_kg(&self) -> i64 {
        self.calls.iter().map(|c| c.qty_kg).sum::<i64>() + self.at_berth_kg
    }

    /// 今の発注点（自動調整を含む）。
    pub fn reorder_point(&self, spec: &ImportSpec) -> i64 {
        if !spec.auto_reorder || self.demand_hist.is_empty() {
            return spec.reorder_point_kg;
        }
        let avg = self.demand_hist.iter().sum::<i64>() / self.demand_hist.len() as i64;
        spec.reorder_point_kg.max(avg * i64::from(spec.lead_time_days))
    }

    /// 1日の処理：入港 → 陸揚げ → 搬出（鉄道・トラック）→ 発注。`demand_kg` は内陸からの引き取りの要求。
    pub fn daily_step(&mut self, spec: &ImportSpec, day: Day, demand_kg: i64) -> ImportDay {
        let mut arrived = 0;
        while self.calls.front().is_some_and(|c| c.eta <= day) {
            if let Some(c) = self.calls.pop_front() {
                arrived += c.qty_kg;
                self.at_berth_kg += c.qty_kg;
            }
        }
        let room = (spec.storage_kg - self.stock_kg).max(0);
        let unload = spec.handling_kg.min(self.at_berth_kg).min(room).max(0);
        let stalled = self.at_berth_kg > 0 && unload < spec.handling_kg.min(self.at_berth_kg);
        self.at_berth_kg -= unload;
        self.stock_kg += unload;
        if stalled {
            self.stalled_days += 1;
        }
        let demand = demand_kg.max(0);
        let out = demand.min(self.stock_kg);
        self.stock_kg -= out;
        if out < demand {
            self.stockout_days += 1;
        }
        self.demand_hist.push_back(demand);
        while self.demand_hist.len() > 7 {
            self.demand_hist.pop_front();
        }
        let mut ordered = None;
        let rp = self.reorder_point(spec);
        if (rp > 0 || demand > 0) && spec.ship_lot_kg > 0 && self.stock_kg + self.pending_kg() <= rp {
            let eta = day + i64::from(spec.lead_time_days);
            self.calls.push_back(ShipCall {
                eta,
                qty_kg: spec.ship_lot_kg,
            });
            self.ships_ordered += 1;
            ordered = Some(eta);
        }
        ImportDay {
            day,
            arrived_kg: arrived,
            unloaded_kg: unload,
            out_kg: out,
            short_kg: demand - out,
            stock_kg: self.stock_kg,
            ordered_eta: ordered,
            stalled,
        }
    }
}

// ---------------------------------------------------------------- ばら積み・一般貨物の輸出（たまったら出す）

/// 輸出の仕様（1品目）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportSpec {
    pub handling_kg: i64,
    pub storage_kg: i64,
    pub ship_lot_kg: i64,
    /// 船を呼んでから入港までの日数（既定 5）
    pub lead_time_days: u32,
}

impl ExportSpec {
    pub fn from_trade(t: &Terminal, x: &TradeSpec) -> Self {
        Self {
            handling_kg: kg(t.handling_per_day),
            storage_kg: kg(t.storage),
            ship_lot_kg: kg(x.ship_lot_t),
            lead_time_days: x.lead_time_days,
        }
    }
}

/// 輸出の状態。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ExportState {
    pub stock_kg: i64,
    /// 呼んだ船の入港予定日
    pub call_eta: Option<Day>,
    /// 岸壁の船にまだ積む量
    pub loading_left_kg: i64,
    pub shipped_kg: i64,
    pub ships: u32,
    /// 保管が満杯で受け入れなかった量
    pub refused_kg: i64,
}

impl ExportState {
    /// 内陸から届いた貨物を受け入れる（保管容量まで）。受け入れた量を返す。
    pub fn receive(&mut self, spec: &ExportSpec, kg: i64) -> i64 {
        let take = kg.clamp(0, (spec.storage_kg - self.stock_kg).max(0));
        self.stock_kg += take;
        self.refused_kg += kg.max(0) - take;
        take
    }

    /// 1日の処理：入港 → 積込み（1隻分積んだら出港）→ 1隻分たまっていれば船を呼ぶ。今日積んだ量を返す。
    pub fn daily_step(&mut self, spec: &ExportSpec, day: Day) -> i64 {
        if self.call_eta.is_some_and(|e| e <= day) && self.loading_left_kg == 0 {
            self.call_eta = None;
            self.loading_left_kg = spec.ship_lot_kg;
        }
        let load = spec
            .handling_kg
            .min(self.stock_kg)
            .min(self.loading_left_kg)
            .max(0);
        self.stock_kg -= load;
        self.loading_left_kg -= load;
        self.shipped_kg += load;
        if load > 0 && self.loading_left_kg == 0 {
            self.ships += 1;
        }
        if self.call_eta.is_none()
            && self.loading_left_kg == 0
            && spec.ship_lot_kg > 0
            && self.stock_kg >= spec.ship_lot_kg
        {
            self.call_eta = Some(day + i64::from(spec.lead_time_days));
        }
        load
    }
}

// ---------------------------------------------------------------- コンテナの定期便（FT-213）

/// 定期便の仕様。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinerSpec {
    /// 入港の曜日（0 ＝ 月曜）。出港は翌日
    pub weekday: u32,
    /// 輸出の締切（入港日の 0 時からの分）
    pub cutoff_minute: u32,
    /// 1便で届く輸入コンテナ（品目 → 個数）
    pub import_boxes: BTreeMap<String, u32>,
}

impl LinerSpec {
    /// コンテナふ頭の設定から（月間の量 ÷ 1個の重さ × 7/30 を1便の個数に）。
    pub fn from_terminal(t: &Terminal) -> Option<Self> {
        if t.kind != TerminalKind::Container {
            return None;
        }
        let box_t = t.box_t.filter(|b| *b > 0.0)?;
        Some(Self {
            weekday: t.liner_weekday? % 7,
            cutoff_minute: t.cutoff_minute.unwrap_or(1020),
            import_boxes: t
                .trades
                .iter()
                .filter(|x| x.direction == Direction::Import)
                .map(|x| {
                    (
                        x.product.clone(),
                        (x.monthly_t / box_t * 7.0 / 30.0).round() as u32,
                    )
                })
                .collect(),
        })
    }

    /// `day` 以降で最初の入港日。
    pub fn next_call(&self, cal: &Calendar, day: Day) -> Day {
        let w = cal.weekday(day) as i64;
        day + (i64::from(self.weekday) - w).rem_euclid(7)
    }

    /// `day` の `minute` に港に着いた輸出コンテナが積まれる便の出港日（締切に間に合う最初の便）。
    pub fn departure_for(&self, cal: &Calendar, day: Day, minute: u32) -> Day {
        let c = self.next_call(cal, day);
        if c == day && minute > self.cutoff_minute {
            // 入港日の締切の後：次の便
            c + 7 + 1
        } else {
            c + 1
        }
    }
}

/// 輸出コンテナ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportBox {
    pub id: u64,
    pub product: String,
    pub arrive_day: Day,
    pub arrive_minute: u32,
    /// 荷主が予定していた便の出港日（遅れの判定）
    pub due_departure: Day,
    /// 積む便の出港日
    pub departure: Day,
}

/// 定期便の状態。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LinerState {
    /// ヤードの輸入コンテナ（品目 → 個数）
    pub import_yard: BTreeMap<String, u32>,
    /// ヤードで便を待つ輸出コンテナ
    pub export_yard: Vec<ExportBox>,
    /// 積んだ輸出コンテナ（id, 出港日）
    pub shipped: Vec<(u64, Day)>,
    /// 締切に遅れて次の便に回ったコンテナの id（納期遅れ）
    pub late: Vec<u64>,
}

/// 定期便の1日の結果。
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct LinerDay {
    pub day: Day,
    /// 入港した（輸入コンテナが置かれた）
    pub arrived: bool,
    pub imported: u32,
    /// 出港した便に積んだ輸出コンテナ
    pub loaded: u32,
}

impl LinerState {
    /// 輸出コンテナが `(日, 分)` に港に着く。`due_departure` は荷主が予定していた便（None なら着いた日の次の便）。
    /// 締切に間に合わなければ次の便に回し、予定より遅れたら納期遅れに数える。
    pub fn receive_export(
        &mut self,
        spec: &LinerSpec,
        cal: &Calendar,
        id: u64,
        product: &str,
        (day, minute): (Day, u32),
        due_departure: Option<Day>,
    ) -> Day {
        let departure = spec.departure_for(cal, day, minute);
        let due = due_departure.unwrap_or(spec.next_call(cal, day) + 1);
        if departure > due {
            self.late.push(id);
        }
        self.export_yard.push(ExportBox {
            id,
            product: product.to_string(),
            arrive_day: day,
            arrive_minute: minute,
            due_departure: due,
            departure,
        });
        departure
    }

    /// 1日の処理：入港日なら輸入コンテナを一度に置き、出港日なら締切までに着いた輸出コンテナを積む。
    pub fn daily_step(&mut self, spec: &LinerSpec, cal: &Calendar, day: Day) -> LinerDay {
        let mut r = LinerDay {
            day,
            ..Default::default()
        };
        let w = cal.weekday(day) as u32;
        if w == spec.weekday {
            r.arrived = true;
            for (p, n) in &spec.import_boxes {
                *self.import_yard.entry(p.clone()).or_default() += n;
                r.imported += n;
            }
        }
        if w == (spec.weekday + 1) % 7 {
            let (go, stay): (Vec<_>, Vec<_>) = std::mem::take(&mut self.export_yard)
                .into_iter()
                .partition(|b| b.departure <= day);
            r.loaded = go.len() as u32;
            self.shipped.extend(go.iter().map(|b| (b.id, day)));
            self.export_yard = stay;
        }
        r
    }

    /// 内陸へ輸入コンテナを出す。出した個数を返す。
    pub fn take_import(&mut self, product: &str, n: u32) -> u32 {
        let Some(have) = self.import_yard.get_mut(product) else {
            return 0;
        };
        let take = n.min(*have);
        *have -= take;
        take
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::calendar::Date;

    const T: i64 = 1000;

    /// F18 §5：X 港の石炭ふ頭（陸揚げ 12,000 t/日、野積場 150,000 t、1隻 60,000 t、リードタイム 20日、発注点 50,000 t）
    fn coal(auto: bool) -> ImportSpec {
        ImportSpec {
            handling_kg: 12_000 * T,
            storage_kg: 150_000 * T,
            ship_lot_kg: 60_000 * T,
            lead_time_days: 20,
            reorder_point_kg: 50_000 * T,
            auto_reorder: auto,
        }
    }

    #[test]
    fn coal_import_reproduces_the_worked_example() {
        let spec = coal(false);
        let mut s = ImportState {
            stock_kg: 60_000 * T,
            ..Default::default()
        };
        let days: Vec<ImportDay> = (0..26).map(|d| s.daily_step(&spec, d, 8_000 * T)).collect();
        let t = |kg: i64| kg / T;
        // 0日目：搬出 8,000、在庫 52,000、予定なし
        assert_eq!(
            (t(days[0].out_kg), t(days[0].stock_kg), days[0].ordered_eta),
            (8_000, 52_000, None)
        );
        // 1日目：在庫 44,000 ≤ 50,000 で発注 → 21日目に 60,000
        assert_eq!((t(days[1].stock_kg), days[1].ordered_eta), (44_000, Some(21)));
        // 7日目：4,000 だけ搬出（在庫切れ）、在庫 0
        assert_eq!(
            (t(days[7].out_kg), t(days[7].short_kg), t(days[7].stock_kg)),
            (4_000, 4_000, 0)
        );
        // 8〜20日目は搬出できない
        assert!(days[8..=20]
            .iter()
            .all(|d| d.out_kg == 0 && d.short_kg == 8_000 * T));
        // 21日目：入港、12,000 陸揚げ、8,000 搬出、在庫 4,000
        assert_eq!(t(days[21].arrived_kg), 60_000);
        assert_eq!(
            (t(days[21].unloaded_kg), t(days[21].out_kg), t(days[21].stock_kg)),
            (12_000, 8_000, 4_000)
        );
        // 22〜25日目：12,000/日 陸揚げ、8,000/日 搬出、在庫 8,000 → 20,000（陸揚げは5日で終わる）
        let stocks: Vec<i64> = days[22..=25].iter().map(|d| t(d.stock_kg)).collect();
        assert_eq!(stocks, [8_000, 12_000, 16_000, 20_000]);
        assert!(days[21..=25].iter().all(|d| d.unloaded_kg == 12_000 * T));
        assert_eq!(s.at_berth_kg, 0);
        assert_eq!(s.stockout_days, 14, "7日目〜20日目");
        assert_eq!(s.stalled_days, 0);
    }

    /// TC-FPRT-002：発注点の自動調整（≥ リードタイム × 直近7日の平均）で在庫切れが減り、落ち着けば切れない
    #[test]
    fn auto_reorder_point_prevents_later_stockouts() {
        let run = |auto| {
            let spec = coal(auto);
            let mut s = ImportState {
                stock_kg: 60_000 * T,
                ..Default::default()
            };
            let days: Vec<ImportDay> = (0..120).map(|d| s.daily_step(&spec, d, 8_000 * T)).collect();
            (s, days)
        };
        let (manual, md) = run(false);
        let (auto, ad) = run(true);
        // 自動調整：0日目に発注（8,000 × 20 ＝ 160,000 が発注点）
        assert_eq!(ad[0].ordered_eta, Some(20));
        assert!(
            auto.stockout_days < manual.stockout_days,
            "{} < {}",
            auto.stockout_days,
            manual.stockout_days
        );
        assert!(
            ad[40..].iter().all(|d| d.short_kg == 0),
            "40日目以降は在庫切れなし"
        );
        assert!(
            md[40..].iter().any(|d| d.short_kg > 0),
            "自動調整なしは繰り返し在庫切れ"
        );
        // 保管容量を超えて陸揚げしない（滞船になりうる）
        assert!(ad.iter().all(|d| d.stock_kg <= 150_000 * T));
    }

    #[test]
    fn berth_stalls_when_storage_is_full() {
        let spec = ImportSpec {
            storage_kg: 20_000 * T,
            ..coal(false)
        };
        let mut s = ImportState {
            stock_kg: 15_000 * T,
            calls: VecDeque::from([ShipCall {
                eta: 0,
                qty_kg: 60_000 * T,
            }]),
            ..Default::default()
        };
        let d = s.daily_step(&spec, 0, 0);
        assert_eq!(d.unloaded_kg, 5_000 * T);
        assert!(d.stalled);
        assert_eq!(s.at_berth_kg, 55_000 * T);
    }

    #[test]
    fn export_ships_when_a_lot_accumulates() {
        let spec = ExportSpec {
            handling_kg: 5_000 * T,
            storage_kg: 25_000 * T,
            ship_lot_kg: 10_000 * T,
            lead_time_days: 5,
        };
        let mut s = ExportState::default();
        let mut loaded = Vec::new();
        for d in 0..12 {
            s.receive(&spec, 3_000 * T);
            loaded.push(s.daily_step(&spec, d) / T);
        }
        // 3日目に 12,000（≥ 10,000）→ 8日目に入港、8・9日目に 5,000 ずつ積んで出港
        assert_eq!(loaded, [0, 0, 0, 0, 0, 0, 0, 0, 5_000, 5_000, 0, 0]);
        assert_eq!(s.ships, 1);
        assert_eq!(s.shipped_kg, 10_000 * T);
        // 10日目の終わりに次の船を呼んでいる（在庫 ≥ 1隻分）
        assert!(s.call_eta.is_some());
        // 保管容量を超える分は受け入れない
        let mut full = ExportState::default();
        assert_eq!(full.receive(&spec, 30_000 * T), 25_000 * T);
        assert_eq!(full.refused_kg, 5_000 * T);
    }

    /// FT-213：入港で輸入コンテナが一度に置かれ、締切後に着いた輸出コンテナは次の便に回る
    #[test]
    fn liner_imports_at_once_and_late_exports_roll_over() {
        let d = PortDefaults::builtin().unwrap();
        let t = d.terminals_for(PortKind::Major, 0, 1.0);
        let ct = t.iter().find(|x| x.kind == TerminalKind::Container).unwrap();
        let spec = LinerSpec::from_terminal(ct).unwrap();
        // 毎週水曜入港・木曜出港、締切は水曜 17:00
        assert_eq!((spec.weekday, spec.cutoff_minute), (2, 1020));
        // 日用品 6,000 t/月 ÷ 10 t × 7/30 ＝ 140 個/便
        assert_eq!(spec.import_boxes["consumer"], 140);
        let cal = Calendar::default(); // 0日目 ＝ 2027-04-01（木）
        assert_eq!(spec.next_call(&cal, 0), 6, "4月7日（水）");
        let mut s = LinerState::default();
        // 4/6（火）10:00 着 → 4/8（木）の便。4/7（水）16:59 着 → 同じ便。17:30 着 → 次の便（4/15）、遅れ
        assert_eq!(s.receive_export(&spec, &cal, 1, "machinery", (5, 600), None), 7);
        assert_eq!(s.receive_export(&spec, &cal, 2, "machinery", (6, 1019), None), 7);
        assert_eq!(
            s.receive_export(&spec, &cal, 3, "machinery", (6, 1050), Some(7)),
            14
        );
        assert_eq!(s.late, [3]);
        let mut days = Vec::new();
        for day in 0..15 {
            days.push(s.daily_step(&spec, &cal, day));
        }
        // 6日目（水）に入港：輸入コンテナが一度に置かれる
        let total: u32 = spec.import_boxes.values().sum();
        assert!(days[6].arrived && days[6].imported == total);
        assert!(days.iter().filter(|d| d.arrived).count() == 2 && days[13].arrived);
        assert_eq!(s.import_yard["consumer"], 280);
        // 7日目（木）の出港で 2 個、14日目（木）で遅れた 1 個
        assert_eq!(days[7].loaded, 2);
        assert_eq!(days[14].loaded, 1);
        assert_eq!(s.shipped, [(1, 7), (2, 7), (3, 14)]);
        assert!(s.export_yard.is_empty());
        assert_eq!(s.take_import("consumer", 300), 280);
        assert_eq!(cal.date(6), Date { y: 2027, m: 4, d: 7 });
    }

    #[test]
    fn defaults_scale_by_kind_and_mooring() {
        let d = PortDefaults::builtin().unwrap();
        assert_eq!(d.scale(PortKind::Major, 0), 1.0);
        assert_eq!(d.scale(PortKind::Major, 8_000), 2.0);
        assert_eq!(d.scale(PortKind::Major, 100), 0.5);
        assert_eq!(d.scale(PortKind::Strategic, 15_000), 4.0);
        let ts = d.terminals_for(PortKind::Hub, 8_000, 1.5);
        assert_eq!(ts.len(), 4);
        let bulk = ts.iter().find(|t| t.kind == TerminalKind::Bulk).unwrap();
        // 2.0 × 1.0 × 1.5 ＝ 3 倍：荷役 36,000 t/日、石炭 360,000 t/月、1隻は 60,000 t のまま
        assert_eq!(bulk.handling_per_day, 36_000.0);
        let coal = bulk.trades.iter().find(|x| x.product == "coal").unwrap();
        assert_eq!((coal.monthly_t, coal.ship_lot_t), (360_000.0, 60_000.0));
        let local = d.terminals_for(PortKind::Local, 0, 1.0);
        assert_eq!(
            local.iter().map(|t| t.kind).collect::<Vec<_>>(),
            [TerminalKind::General]
        );
        // 既定の品目はすべてカタログにある
        let c = crate::catalog::Catalog::builtin().unwrap();
        for k in [
            PortKind::Strategic,
            PortKind::Hub,
            PortKind::Major,
            PortKind::Local,
        ] {
            let ts = d.terminals_for(k, 0, 1.0);
            assert!(validate_terminals(&ts, |p| c.products.contains_key(p)).is_empty());
        }
        // 検証
        let mut bad = ts.clone();
        bad[0].storage = 0.0;
        bad.push(bad[1].clone());
        bad[2].trades[0].product = "gold".into();
        let e = validate_terminals(&bad, |p| c.products.contains_key(p));
        assert!(e.iter().any(|m| m.contains("保管容量")), "{e:?}");
        assert!(e.iter().any(|m| m.contains("2つ")), "{e:?}");
        assert!(e.iter().any(|m| m.contains("gold")), "{e:?}");
        assert!(
            PortDefaults::from_toml("[kind.x]\nscale=1\nmooring_ref_m=1\nterminals=[]\n[terminal]\n")
                .is_err()
        );
    }

    #[test]
    fn zero_monthly_import_does_not_order_and_tiny_scale_stays_valid() {
        // 月間量 0・需要 0 では船を発注しない
        let spec = ImportSpec {
            reorder_point_kg: 0,
            ..coal(true)
        };
        let mut s = ImportState::default();
        for day in 0..60 {
            let r = s.daily_step(&spec, day, 0);
            assert_eq!(r.ordered_eta, None);
            assert_eq!(r.arrived_kg, 0);
        }
        assert_eq!(s.ships_ordered, 0);
        // 極小倍率でも既定ふ頭の能力は 0 に丸められず検証を通る
        let d = PortDefaults::builtin().unwrap();
        let c = crate::catalog::Catalog::builtin().unwrap();
        let tiny = d.terminals_for(PortKind::Local, 100, 0.0001);
        assert!(validate_terminals(&tiny, |p| c.products.contains_key(p)).is_empty());
        // 非有限の box_t や 1 kg 未満の ship_lot_t は検証で弾く
        let mut ct = d.terminal(TerminalKind::Container, 1.0).unwrap();
        ct.box_t = Some(f64::INFINITY);
        ct.trades[0].ship_lot_t = 0.0001;
        let errs = validate_terminals(&[ct], |p| c.products.contains_key(p));
        assert!(errs.iter().any(|m| m.contains("重さ")), "{errs:?}");
        assert!(
            errs.iter().any(|m| m.contains("量が正しくありません")),
            "{errs:?}"
        );
    }
}
