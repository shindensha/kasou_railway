//! 品目カタログと種類（レシピ）（F04 §2・§3、FT-201・FT-202）。
//!
//! 既定値は `data/products.toml`・`data/recipes.toml` に書き、バイナリに埋め込む。
//! プレイヤーの調整（FIND-010）は品目・種類ごとに丸ごと置き換える形で重ねる（[`Catalog::with_overrides`]）。
//!
//! 量の単位：重さは kg の整数、比率は 100万分率の整数（[`Ppm`]）にして、生産の計算を決定論にする。
//!
//! trace: FT-201, FT-202

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// 100万分率（1.0 ＝ 1_000_000）。
pub type Ppm = i64;
/// 1.0 の100万分率
pub const PPM: Ppm = 1_000_000;

/// 小数（t/t など）を100万分率にする（四捨五入）。
pub fn to_ppm(x: f64) -> Ppm {
    (x * PPM as f64).round() as Ppm
}

/// 荷姿（F04 §2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Packaging {
    /// ばら積み
    Bulk,
    /// 粉体ばら積み
    Powder,
    /// 液体
    Liquid,
    /// 袋・パレット
    Bag,
    /// 長物・重量物
    Long,
    /// パレット
    Pallet,
    /// 小口
    Small,
    /// 特大
    Oversize,
}

impl Packaging {
    pub fn label(self) -> &'static str {
        match self {
            Self::Bulk => "ばら積み",
            Self::Powder => "粉体ばら積み",
            Self::Liquid => "液体",
            Self::Bag => "袋・パレット",
            Self::Long => "長物・重量物",
            Self::Pallet => "パレット",
            Self::Small => "小口",
            Self::Oversize => "特大",
        }
    }
}

/// 貨車の区分（F06 §1.1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WagonClass {
    /// タンク車
    Tank,
    /// ホッパ車
    Hopper,
    /// 無蓋車
    Open,
    /// 有蓋車
    Covered,
    /// 長物車
    Flat,
    /// 大物車
    Heavy,
}

/// コンテナの種類（F06 §2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerKind {
    Dry,
    Reefer,
    Ventilated,
    Tank,
    Bulk,
    Special,
}

/// 品目を運べる器（貨車の区分か、コンテナの種類）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Carrier {
    Wagon(WagonClass),
    Container(ContainerKind),
}

impl Carrier {
    /// `"hopper"`・`"container:tank"` の形から読む。
    pub fn parse(s: &str) -> Option<Self> {
        let q = |x: &str| format!("\"{x}\"");
        if let Some(k) = s.strip_prefix("container:") {
            serde_json::from_str::<ContainerKind>(&q(k))
                .ok()
                .map(Self::Container)
        } else {
            serde_json::from_str::<WagonClass>(&q(s)).ok().map(Self::Wagon)
        }
    }

    pub fn code(self) -> String {
        let name = |v: serde_json::Result<String>| v.unwrap_or_default().trim_matches('"').to_string();
        match self {
            Self::Wagon(w) => name(serde_json::to_string(&w)),
            Self::Container(c) => format!("container:{}", name(serde_json::to_string(&c))),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Wagon(WagonClass::Tank) => "タンク車",
            Self::Wagon(WagonClass::Hopper) => "ホッパ車",
            Self::Wagon(WagonClass::Open) => "無蓋車",
            Self::Wagon(WagonClass::Covered) => "有蓋車",
            Self::Wagon(WagonClass::Flat) => "長物車",
            Self::Wagon(WagonClass::Heavy) => "大物車",
            Self::Container(ContainerKind::Dry) => "コンテナ（一般）",
            Self::Container(ContainerKind::Reefer) => "コンテナ（冷蔵）",
            Self::Container(ContainerKind::Ventilated) => "コンテナ（通風）",
            Self::Container(ContainerKind::Tank) => "コンテナ（タンク）",
            Self::Container(ContainerKind::Bulk) => "コンテナ（ばら積み）",
            Self::Container(ContainerKind::Special) => "コンテナ（専用）",
        }
    }
}

impl Serialize for Carrier {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.code())
    }
}

impl<'de> Deserialize<'de> for Carrier {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Self::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("不明な貨車・コンテナ：{s}")))
    }
}

/// 温度管理。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Temperature {
    #[default]
    None,
    Chilled,
    Ventilated,
}

/// 価値区分（評価用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueClass {
    Low,
    #[default]
    Mid,
    High,
}

/// 品目（FIND-004）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Product {
    pub id: String,
    pub name: String,
    pub packaging: Packaging,
    /// 適合する貨車・コンテナ（FWAG-007）
    pub carriers: Vec<Carrier>,
    /// 出荷ロットの標準の大きさ [t]
    pub lot_t: f64,
    /// かさ密度 [t/m³]
    pub density_t_m3: f64,
    /// 危険物の区分（国連の分類番号）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hazmat: Option<String>,
    #[serde(default)]
    pub temperature: Temperature,
    #[serde(default)]
    pub value: ValueClass,
    /// 納期の厳しさ 0〜1
    #[serde(default)]
    pub strictness: f64,
}

/// 拠点の振る舞い（F04 §1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SiteKind {
    /// 原料拠点：入力なしで生産する（FIND-001）
    Raw,
    /// 加工工場（FIND-002/003）
    Processor,
    /// 倉庫（FIND-006）
    Warehouse,
    /// 消費する拠点（発電所など）：能力に応じて原料を消費する
    Consumer,
    /// 消費地：人口に応じて消費・発生する（FIND-009）
    City,
}

impl SiteKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Raw => "原料拠点",
            Self::Processor => "加工工場",
            Self::Warehouse => "倉庫",
            Self::Consumer => "消費する拠点",
            Self::City => "消費地",
        }
    }
}

/// 種類（レシピ、FIND-005）。数値はすべて t 単位の小数で持ち、計算の時に整数にする。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recipe {
    pub id: String,
    pub name: String,
    pub kind: SiteKind,
    #[serde(default)]
    pub industry: String,
    /// 製品の割合（合計 1）
    #[serde(default)]
    pub outputs: BTreeMap<String, f64>,
    /// 製品1tあたりの原料 [t]（consumer は能力1tあたりの1日の消費量）
    #[serde(default)]
    pub inputs: BTreeMap<String, f64>,
    /// 任意の原料（拡張用、今は使わない）
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub optional_inputs: BTreeMap<String, f64>,
    #[serde(default)]
    pub lead_time_days: u32,
    /// 面積あたりの能力 c_k [t/(m²・日)]
    #[serde(default)]
    pub capacity_t_m2_day: f64,
    #[serde(default)]
    pub input_stock_days: u32,
    #[serde(default)]
    pub output_stock_days: u32,
    /// 曜日の変動の型
    #[serde(default = "default_weekday")]
    pub weekday: String,
    /// 倉庫が扱う品目
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stores: Vec<String>,
    /// 倉庫の保管密度 [t/m²]
    #[serde(default, skip_serializing_if = "is_zero")]
    pub storage_t_m2: f64,
    /// 消費地の1人1日あたりの消費量 [kg]
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub per_capita_kg_day: BTreeMap<String, f64>,
    /// 消費地の1人1日あたりの発生量 [kg]
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub per_capita_out_kg_day: BTreeMap<String, f64>,
    /// 典型的な面積の上限 [m²]（0 は照査しない、F03 §3.2）
    #[serde(default, skip_serializing_if = "is_zero")]
    pub typical_area_max_m2: f64,
}

fn is_zero(x: &f64) -> bool {
    *x == 0.0
}

fn default_weekday() -> String {
    "factory".into()
}

impl Recipe {
    /// 面積 [m²] と倍率から、1日の能力 [kg]（F03 §4：能力＝面積×c_k×倍率）。
    pub fn capacity_kg_day(&self, area_m2: f64, factor: f64) -> i64 {
        (area_m2 * self.capacity_t_m2_day * factor * 1000.0)
            .round()
            .max(0.0) as i64
    }

    /// 倉庫の保管能力 [kg]（面積×保管密度×階数）。
    pub fn storage_kg(&self, area_m2: f64, floors: u32) -> i64 {
        (area_m2 * self.storage_t_m2 * f64::from(floors.max(1)) * 1000.0)
            .round()
            .max(0.0) as i64
    }

    /// 最初の製品（季節の係数に使う）。
    pub fn primary_output(&self) -> Option<&str> {
        self.outputs
            .iter()
            .max_by(|a, b| a.1.total_cmp(b.1).then(b.0.cmp(a.0)))
            .map(|(k, _)| k.as_str())
    }
}

/// 季節・曜日の変動の定義（F04 §8、FT-205）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Seasons {
    /// 品目ごとの 1〜12月 の係数
    #[serde(default)]
    pub month: BTreeMap<String, Vec<f64>>,
    /// 曜日の変動の型
    #[serde(default)]
    pub weekday: BTreeMap<String, WeekdayProfile>,
    #[serde(default)]
    pub holiday: Vec<Holiday>,
}

/// 曜日の変動の型。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeekdayProfile {
    /// 月〜日の係数
    pub days: Vec<f64>,
    /// 連休の日の係数（曜日の係数の代わり）
    pub holidays: f64,
}

/// 連休の期間（年をまたいでよい）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Holiday {
    pub name: String,
    /// [月, 日]
    pub from: [u32; 2],
    pub to: [u32; 2],
}

/// カタログの問題。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Issue {
    /// 誤り（true）か注意（false）
    pub error: bool,
    /// 品目か種類の ID
    pub id: String,
    pub message: String,
}

/// 品目・種類・季節の定義のまとまり。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    pub products: BTreeMap<String, Product>,
    pub recipes: BTreeMap<String, Recipe>,
    pub seasons: Seasons,
}

/// 読み込みの誤り。
#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    #[error("{file} を読めません：{msg}")]
    Parse { file: &'static str, msg: String },
    #[error("{0} が重複しています")]
    Duplicate(String),
}

#[derive(Deserialize)]
struct ProductsFile {
    product: Vec<Product>,
}

#[derive(Deserialize)]
struct RecipesFile {
    recipe: Vec<Recipe>,
}

/// 既定のデータ（埋め込み）
pub const PRODUCTS_TOML: &str = include_str!("../data/products.toml");
pub const RECIPES_TOML: &str = include_str!("../data/recipes.toml");
pub const SEASONS_TOML: &str = include_str!("../data/seasons.toml");

impl Catalog {
    /// TOML の文字列から読む。
    pub fn from_toml(products: &str, recipes: &str, seasons: &str) -> Result<Self, CatalogError> {
        let p: ProductsFile = toml::from_str(products).map_err(|e| CatalogError::Parse {
            file: "products.toml",
            msg: e.to_string(),
        })?;
        let r: RecipesFile = toml::from_str(recipes).map_err(|e| CatalogError::Parse {
            file: "recipes.toml",
            msg: e.to_string(),
        })?;
        let seasons: Seasons = toml::from_str(seasons).map_err(|e| CatalogError::Parse {
            file: "seasons.toml",
            msg: e.to_string(),
        })?;
        let mut products = BTreeMap::new();
        for x in p.product {
            if products.insert(x.id.clone(), x.clone()).is_some() {
                return Err(CatalogError::Duplicate(format!("品目 {}", x.id)));
            }
        }
        let mut recipes = BTreeMap::new();
        for x in r.recipe {
            if recipes.insert(x.id.clone(), x.clone()).is_some() {
                return Err(CatalogError::Duplicate(format!("種類 {}", x.id)));
            }
        }
        Ok(Self {
            products,
            recipes,
            seasons,
        })
    }

    /// 同梱の既定値。
    pub fn builtin() -> Result<Self, CatalogError> {
        Self::from_toml(PRODUCTS_TOML, RECIPES_TOML, SEASONS_TOML)
    }

    /// プレイヤーの調整を重ねる（同じ ID は丸ごと置き換え、新しい ID は追加、FIND-010）。
    pub fn with_overrides(
        mut self,
        products: impl IntoIterator<Item = Product>,
        recipes: impl IntoIterator<Item = Recipe>,
    ) -> Self {
        for p in products {
            self.products.insert(p.id.clone(), p);
        }
        for r in recipes {
            self.recipes.insert(r.id.clone(), r);
        }
        self
    }

    /// 検証する（AC-F04-3：循環・未定義の品目がない。FT-201：全品目に適合する器がある）。
    pub fn validate(&self) -> Vec<Issue> {
        let mut out = Vec::new();
        let mut err = |error: bool, id: &str, m: String| {
            out.push(Issue {
                error,
                id: id.to_string(),
                message: m,
            })
        };
        for p in self.products.values() {
            if p.id.trim().is_empty() || p.id != p.id.trim() {
                err(true, &p.id, "品目の ID が正しくありません".into());
            }
            if p.name.trim().is_empty() {
                err(true, &p.id, "品目の名前がありません".into());
            }
            if p.carriers.is_empty() {
                err(true, &p.id, "適合する貨車・コンテナがありません".into());
            }
            if !(p.lot_t > 0.0 && p.lot_t.is_finite()) {
                err(true, &p.id, "出荷ロットは 0 より大きくしてください".into());
            }
            if !(p.density_t_m3 > 0.0 && p.density_t_m3.is_finite()) {
                err(true, &p.id, "かさ密度は 0 より大きくしてください".into());
            }
            if !(0.0..=1.0).contains(&p.strictness) {
                err(true, &p.id, "納期の厳しさは 0〜1 にしてください".into());
            }
            if p.packaging == Packaging::Liquid
                && !p.carriers.iter().all(|c| {
                    matches!(
                        c,
                        Carrier::Wagon(WagonClass::Tank) | Carrier::Container(ContainerKind::Tank)
                    )
                })
            {
                err(
                    true,
                    &p.id,
                    "液体はタンク車かタンクコンテナでしか運べません".into(),
                );
            }
        }
        let known = |x: &str| self.products.contains_key(x);
        let pos = |x: f64| x > 0.0 && x.is_finite();
        for r in self.recipes.values() {
            let id = r.id.as_str();
            if r.id.trim().is_empty() || r.id != r.id.trim() {
                err(true, id, "種類の ID が正しくありません".into());
            }
            if r.name.trim().is_empty() {
                err(true, id, "種類の名前がありません".into());
            }
            for (map, what) in [
                (&r.outputs, "製品"),
                (&r.inputs, "原料"),
                (&r.optional_inputs, "任意の原料"),
                (&r.per_capita_kg_day, "消費する品目"),
                (&r.per_capita_out_kg_day, "発生する品目"),
            ] {
                for (p, v) in map {
                    if !known(p) {
                        err(true, id, format!("{what}「{p}」は品目にありません"));
                    }
                    if !(pos(*v) || (what == "任意の原料" && *v == 0.0)) {
                        err(true, id, format!("{what}「{p}」の量は 0 より大きくしてください"));
                    }
                }
            }
            for p in &r.stores {
                if !known(p) {
                    err(true, id, format!("保管する品目「{p}」は品目にありません"));
                }
            }
            if !(r.typical_area_max_m2 >= 0.0 && r.typical_area_max_m2.is_finite()) {
                err(true, id, "典型的な面積の上限は 0 以上にしてください".into());
            }
            if !self.seasons.weekday.contains_key(&r.weekday) {
                err(true, id, format!("曜日の変動の型「{}」がありません", r.weekday));
            }
            let share: f64 = r.outputs.values().sum();
            match r.kind {
                SiteKind::Raw | SiteKind::Processor => {
                    if r.outputs.is_empty() {
                        err(true, id, "製品がありません".into());
                    } else if (share - 1.0).abs() > 1e-6 {
                        err(
                            true,
                            id,
                            format!("製品の割合の合計が 1 ではありません（{share}）"),
                        );
                    }
                    if !pos(r.capacity_t_m2_day) {
                        err(true, id, "面積あたりの能力は 0 より大きくしてください".into());
                    }
                    if r.output_stock_days == 0 {
                        err(true, id, "製品在庫の上限（日数）は 1 以上にしてください".into());
                    }
                    if r.kind == SiteKind::Raw && !r.inputs.is_empty() {
                        err(true, id, "原料拠点に原料は指定できません".into());
                    }
                    if r.kind == SiteKind::Processor {
                        if r.inputs.is_empty() {
                            err(true, id, "加工工場に原料がありません".into());
                        }
                        if r.input_stock_days == 0 {
                            err(true, id, "原料在庫の上限（日数）は 1 以上にしてください".into());
                        }
                        for p in r.inputs.keys() {
                            if r.outputs.contains_key(p) {
                                err(true, id, format!("「{p}」が原料と製品の両方にあります"));
                            }
                        }
                    }
                }
                SiteKind::Consumer => {
                    if r.inputs.is_empty() {
                        err(true, id, "消費する品目がありません".into());
                    }
                    if !pos(r.capacity_t_m2_day) {
                        err(true, id, "面積あたりの能力は 0 より大きくしてください".into());
                    }
                    if r.input_stock_days == 0 {
                        err(true, id, "原料在庫の上限（日数）は 1 以上にしてください".into());
                    }
                }
                SiteKind::Warehouse => {
                    if r.stores.is_empty() {
                        err(true, id, "倉庫が扱う品目がありません".into());
                    }
                    if !pos(r.storage_t_m2) {
                        err(true, id, "保管密度は 0 より大きくしてください".into());
                    }
                }
                SiteKind::City => {
                    if r.per_capita_kg_day.is_empty() {
                        err(true, id, "消費地が消費する品目がありません".into());
                    }
                    if r.input_stock_days == 0 {
                        err(true, id, "目標の在庫日数は 1 以上にしてください".into());
                    }
                    if !r.per_capita_out_kg_day.is_empty() && r.output_stock_days == 0 {
                        err(
                            true,
                            id,
                            "発生品目の在庫上限（日数）は 1 以上にしてください".into(),
                        );
                    }
                }
            }
        }
        // 季節
        for (p, m) in &self.seasons.month {
            if !known(p) {
                err(true, p, "季節の係数の品目が品目にありません".into());
            }
            if m.len() != 12 || m.iter().any(|x| !(*x >= 0.0 && x.is_finite())) {
                err(true, p, "季節の係数は 0 以上の数を 12か月分書いてください".into());
            }
        }
        for (k, w) in &self.seasons.weekday {
            if w.days.len() != 7
                || w.days
                    .iter()
                    .chain([&w.holidays])
                    .any(|x| !(*x >= 0.0 && x.is_finite()))
            {
                err(true, k, "曜日の係数は 0 以上の数を 7日分書いてください".into());
            }
        }
        for h in &self.seasons.holiday {
            if !valid_md(h.from) || !valid_md(h.to) {
                err(true, &h.name, "連休の月日が正しくありません".into());
            }
        }
        // 循環（原料 → 製品の向き）
        if let Some(cycle) = self.find_cycle() {
            err(
                true,
                &cycle[0],
                format!("品目の連鎖が循環しています：{}", cycle.join(" → ")),
            );
        }
        // 生産する種類のない品目（注意：港の輸入やイベントで供給する）
        let made: BTreeSet<&str> = self
            .recipes
            .values()
            .flat_map(|r| r.outputs.keys().chain(r.per_capita_out_kg_day.keys()))
            .map(String::as_str)
            .collect();
        let used: BTreeSet<&str> = self
            .recipes
            .values()
            .flat_map(|r| {
                r.inputs
                    .keys()
                    .chain(r.optional_inputs.keys())
                    .chain(r.per_capita_kg_day.keys())
                    .chain(r.stores.iter())
            })
            .map(String::as_str)
            .collect();
        for p in self.products.keys() {
            if !made.contains(p.as_str()) {
                err(
                    false,
                    p,
                    "生産する種類がありません（港の輸入かイベントで供給します）".into(),
                );
            }
            if !used.contains(p.as_str()) && made.contains(p.as_str()) {
                err(
                    false,
                    p,
                    "使う種類がありません（港の輸出かイベントで需要が出ます）".into(),
                );
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// 原料 → 製品の向きのグラフ（原料拠点・加工工場）で循環を探す。見つかれば品目の列。
    pub fn find_cycle(&self) -> Option<Vec<String>> {
        let mut edges: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for r in self.recipes.values() {
            if r.kind != SiteKind::Processor {
                continue;
            }
            for i in r.inputs.keys() {
                for o in r.outputs.keys() {
                    edges.entry(i.as_str()).or_default().insert(o.as_str());
                }
            }
        }
        // 0 未訪問、1 探索中、2 済み
        let mut mark: BTreeMap<&str, u8> = BTreeMap::new();
        let mut stack: Vec<&str> = Vec::new();
        fn dfs<'a>(
            n: &'a str,
            edges: &BTreeMap<&'a str, BTreeSet<&'a str>>,
            mark: &mut BTreeMap<&'a str, u8>,
            stack: &mut Vec<&'a str>,
        ) -> Option<Vec<String>> {
            mark.insert(n, 1);
            stack.push(n);
            for &m in edges.get(n).into_iter().flatten() {
                match mark.get(m).copied().unwrap_or(0) {
                    1 => {
                        let i = stack.iter().position(|x| *x == m).unwrap_or(0);
                        let mut c: Vec<String> = stack[i..].iter().map(|s| s.to_string()).collect();
                        c.push(m.to_string());
                        return Some(c);
                    }
                    0 => {
                        if let Some(c) = dfs(m, edges, mark, stack) {
                            return Some(c);
                        }
                    }
                    _ => {}
                }
            }
            stack.pop();
            mark.insert(n, 2);
            None
        }
        let nodes: Vec<&str> = edges.keys().copied().collect();
        for n in nodes {
            if mark.get(n).copied().unwrap_or(0) == 0 {
                if let Some(c) = dfs(n, &edges, &mut mark, &mut stack) {
                    return Some(c);
                }
            }
        }
        None
    }

    /// 品目を運べる器が `c` に含まれるか（FWAG-007）。
    pub fn carries(&self, product: &str, c: Carrier) -> bool {
        self.products
            .get(product)
            .is_some_and(|p| p.carriers.contains(&c))
    }
}

fn valid_md([m, d]: [u32; 2]) -> bool {
    (1..=12).contains(&m) && d >= 1 && d <= crate::calendar::days_in_month(2001, m)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn builtin_catalog_is_valid() {
        let c = Catalog::builtin().unwrap();
        let errors: Vec<_> = c.validate().into_iter().filter(|i| i.error).collect();
        assert!(errors.is_empty(), "{errors:#?}");
        // F04 §2 の品目（＋鉄鉱石）
        assert_eq!(c.products.len(), 22);
        assert!(c.products.values().all(|p| !p.carriers.is_empty()));
        assert!(c.recipes.len() >= 20);
        assert!(c.find_cycle().is_none());
        // 注意：輸入品（原油・鉄鉱石）と特大貨物は生産する種類がない
        let warn: Vec<_> = c
            .validate()
            .into_iter()
            .filter(|i| !i.error && i.message.starts_with("生産する"))
            .map(|i| i.id)
            .collect();
        assert_eq!(warn, ["crude_oil", "iron_ore", "oversize"]);
    }

    #[test]
    fn carriers_and_packaging() {
        let c = Catalog::builtin().unwrap();
        assert!(c.carries("cement", Carrier::Wagon(WagonClass::Hopper)));
        assert!(c.carries("cement", Carrier::Container(ContainerKind::Tank)));
        assert!(!c.carries("cement", Carrier::Wagon(WagonClass::Tank)));
        assert!(c.carries("crude_oil", Carrier::Wagon(WagonClass::Tank)));
        assert_eq!(c.products["crude_oil"].hazmat.as_deref(), Some("3"));
        assert_eq!(c.products["agri"].temperature, Temperature::Ventilated);
        assert_eq!(
            Carrier::parse("container:reefer"),
            Some(Carrier::Container(ContainerKind::Reefer))
        );
        assert_eq!(
            Carrier::Container(ContainerKind::Reefer).code(),
            "container:reefer"
        );
        assert_eq!(Carrier::parse("wing"), None);
        // JSON で往復できる（保存の形）
        let p = &c.products["cement"];
        let back: Product = serde_json::from_str(&serde_json::to_string(p).unwrap()).unwrap();
        assert_eq!(&back, p);
        let r = &c.recipes["cement_plant"];
        let back: Recipe = serde_json::from_str(&serde_json::to_string(r).unwrap()).unwrap();
        assert_eq!(&back, r);
    }

    #[test]
    fn validation_finds_cycles_and_undefined_products() {
        let c = Catalog::builtin().unwrap();
        // 製品 → 原料 へ戻る種類を足すと循環（セメント → 石灰石）
        let mut r = c.recipes["cement_plant"].clone();
        r.id = "reverse".into();
        r.outputs = BTreeMap::from([("limestone".into(), 1.0)]);
        r.inputs = BTreeMap::from([("cement".into(), 1.0)]);
        let bad = c.clone().with_overrides([], [r]);
        let cyc = bad.find_cycle().unwrap();
        assert_eq!(cyc.first(), cyc.last());
        assert!(cyc.contains(&"cement".to_string()) && cyc.contains(&"limestone".to_string()));
        assert!(bad
            .validate()
            .iter()
            .any(|i| i.error && i.message.contains("循環")));
        // 未定義の品目・割合・液体の器
        let mut r = c.recipes["cement_plant"].clone();
        r.inputs.insert("unobtainium".into(), 1.0);
        r.outputs.insert("coal".into(), 0.5);
        let mut p = c.products["petroleum"].clone();
        p.carriers = vec![Carrier::Wagon(WagonClass::Hopper)];
        let bad = c.clone().with_overrides([p], [r]);
        let msgs: Vec<_> = bad
            .validate()
            .into_iter()
            .filter(|i| i.error)
            .map(|i| i.message)
            .collect();
        assert!(msgs.iter().any(|m| m.contains("unobtainium")), "{msgs:?}");
        assert!(msgs.iter().any(|m| m.contains("割合の合計")), "{msgs:?}");
        assert!(msgs.iter().any(|m| m.contains("タンク車")), "{msgs:?}");
        // 器のない品目・消費する拠点の在庫日数 0・消費地の発生在庫日数 0・空白付き ID
        let mut p = c.products["steel"].clone();
        p.carriers.clear();
        let mut bad_id = c.products["coal"].clone();
        bad_id.id = " coal ".into();
        let mut pp = c.recipes["power_plant"].clone();
        pp.input_stock_days = 0;
        let mut ct = c.recipes["city"].clone();
        ct.output_stock_days = 0;
        let bad = c.with_overrides([p, bad_id], [pp, ct]);
        let errs = bad.validate();
        let has = |id, m| {
            errs.iter()
                .any(|i| i.error && i.id == id && i.message.contains(m))
        };
        assert!(has("steel", "適合"));
        assert!(has(" coal ", "ID が正しくありません"));
        assert!(has("power_plant", "在庫の上限"));
        assert!(has("city", "在庫上限"));
    }

    #[test]
    fn capacity_is_area_times_coefficient() {
        let c = Catalog::builtin().unwrap();
        let r = &c.recipes["cement_plant"];
        // 50 ha × 0.004 t/(m²・日) ＝ 2,000 t/日、倍率 1.5 で 3,000 t/日
        assert_eq!(r.capacity_kg_day(500_000.0, 1.0), 2_000_000);
        assert_eq!(r.capacity_kg_day(500_000.0, 1.5), 3_000_000);
        let w = &c.recipes["warehouse"];
        assert_eq!(w.storage_kg(10_000.0, 3), 30_000_000);
        assert_eq!(c.recipes["food_factory"].primary_output(), Some("food"));
        assert_eq!(to_ppm(1.3), 1_300_000);
        assert_eq!(to_ppm(0.12), 120_000);
    }
}
