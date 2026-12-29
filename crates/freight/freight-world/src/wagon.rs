//! 貨車の形式（区分・積める品目・換算両数など）と、貨車個体の状態の追跡（F06 §1、FT-301）。
//!
//! 走行計算に使う長さ・自重・最大積載・最高速度は、共有の車両形式（`vehicle_type`）が持つ。
//! ここでは貨物に固有の項目だけを持ち、形式の ID で結び付ける。
//!
//! 個体は「状態（空車・積込中・積車・取卸中・検修・予約）」「いる場所」「積荷」を持ち、
//! 状態はここに定めた手順でだけ変わる（積む前に取り卸せない、積車のまま検修に入れない、など）。
//!
//! 実在の形式記号（タキ・ホキ・コキなど）は分類名として使う。形式名・番号は架空（F15 §3）。
//!
//! trace: FT-301, FT-307

use crate::catalog::{Carrier, Catalog, ContainerKind, Product, WagonClass};
use serde::{Deserialize, Serialize};

/// 貨車の区分（F06 §1.1。コンテナ車を含む）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WagonCategory {
    Tank,
    Hopper,
    Open,
    Covered,
    Flat,
    Heavy,
    Container,
}

impl WagonCategory {
    pub const ALL: [WagonCategory; 7] = [
        WagonCategory::Tank,
        WagonCategory::Hopper,
        WagonCategory::Open,
        WagonCategory::Covered,
        WagonCategory::Flat,
        WagonCategory::Heavy,
        WagonCategory::Container,
    ];

    /// 分類記号（UI の表示）
    pub fn symbol(self) -> &'static str {
        match self {
            WagonCategory::Tank => "タキ",
            WagonCategory::Hopper => "ホキ",
            WagonCategory::Open => "トキ",
            WagonCategory::Covered => "ワム",
            WagonCategory::Flat => "チキ",
            WagonCategory::Heavy => "シキ",
            WagonCategory::Container => "コキ",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            WagonCategory::Tank => "タンク車",
            WagonCategory::Hopper => "ホッパ車",
            WagonCategory::Open => "無蓋車",
            WagonCategory::Covered => "有蓋車",
            WagonCategory::Flat => "長物車",
            WagonCategory::Heavy => "大物車",
            WagonCategory::Container => "コンテナ車",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            WagonCategory::Tank => "tank",
            WagonCategory::Hopper => "hopper",
            WagonCategory::Open => "open",
            WagonCategory::Covered => "covered",
            WagonCategory::Flat => "flat",
            WagonCategory::Heavy => "heavy",
            WagonCategory::Container => "container",
        }
    }

    pub fn from_code(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.code() == s)
    }

    /// 品目の「適合」に書く貨車の区分（コンテナ車は None：コンテナに積む）
    pub fn class(self) -> Option<WagonClass> {
        Some(match self {
            WagonCategory::Tank => WagonClass::Tank,
            WagonCategory::Hopper => WagonClass::Hopper,
            WagonCategory::Open => WagonClass::Open,
            WagonCategory::Covered => WagonClass::Covered,
            WagonCategory::Flat => WagonClass::Flat,
            WagonCategory::Heavy => WagonClass::Heavy,
            WagonCategory::Container => return None,
        })
    }
}

/// 貨車形式の貨物の項目（F06 §1 `WagonType` のうち共有の車両形式にないもの）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WagonSpec {
    pub category: WagonCategory,
    /// 積める品目を限る（空なら区分に適合するすべての品目）。専用貨車に使う
    #[serde(default)]
    pub products: Vec<String>,
    /// 荷室の容積 [m³]（かさ高物の制約。None は制約なし）
    #[serde(default)]
    pub volume_m3: Option<f64>,
    /// コンテナ車のデッキ長 [m]
    #[serde(default)]
    pub deck_m: Option<f64>,
    /// コンテナ車に載せられるコンテナの種類（空ならすべて）
    #[serde(default)]
    pub container_kinds: Vec<ContainerKind>,
    /// コンテナ車のデッキの高さ（レール面から）[m]。None は標準の [`DECK_HEIGHT_M`]（FT-307）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deck_height_m: Option<f64>,
    /// 40ft コンテナを固定できる（FT-307）
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ft40_ok: bool,
    /// 危険物を積める
    #[serde(default)]
    pub hazmat_ok: bool,
    /// 突放できる（入換で転がしてよい）
    #[serde(default = "yes")]
    pub kickable: bool,
    /// 換算両数（空車・積車、FWAG-009）
    pub conv_empty: f64,
    pub conv_loaded: f64,
}

fn yes() -> bool {
    true
}

/// コンテナ車の標準のデッキの高さ [m]
pub const DECK_HEIGHT_M: f64 = 1.0;
/// 低床とみなすデッキの高さの上限 [m]
pub const LOW_FLOOR_M: f64 = 0.8;

impl WagonSpec {
    /// 区分の既定値。
    pub fn default_for(category: WagonCategory) -> Self {
        let (conv_empty, conv_loaded, hazmat_ok, kickable, deck_m) = match category {
            WagonCategory::Tank => (1.6, 4.4, true, false, None),
            WagonCategory::Hopper => (1.4, 4.0, false, true, None),
            WagonCategory::Open => (1.4, 4.0, false, true, None),
            WagonCategory::Covered => (1.2, 3.2, false, true, None),
            WagonCategory::Flat => (1.6, 4.0, false, true, None),
            WagonCategory::Heavy => (4.0, 12.0, false, false, None),
            WagonCategory::Container => (1.8, 5.0, false, false, Some(20.0)),
        };
        Self {
            category,
            products: Vec::new(),
            volume_m3: None,
            deck_m,
            container_kinds: Vec::new(),
            deck_height_m: None,
            ft40_ok: false,
            hazmat_ok,
            kickable,
            conv_empty,
            conv_loaded,
        }
    }

    /// デッキの高さ [m]
    pub fn deck_height(&self) -> f64 {
        self.deck_height_m.unwrap_or(DECK_HEIGHT_M)
    }

    /// 低床か（背高コンテナを積める）
    pub fn low_floor(&self) -> bool {
        self.deck_height() <= LOW_FLOOR_M + 1e-9
    }

    /// 入力の検査。誤りは（項目名, 説明）の並び。
    pub fn validate(&self, c: &Catalog) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        let pos = |x: f64| x.is_finite() && x > 0.0;
        if !pos(self.conv_empty) || !pos(self.conv_loaded) || self.conv_loaded < self.conv_empty {
            out.push((
                "conv",
                "換算両数は正の値で、積車は空車以上にしてください".to_string(),
            ));
        }
        if self.volume_m3.is_some_and(|v| !pos(v)) {
            out.push(("volume_m3", "容積は正の値にしてください".to_string()));
        }
        match (self.category, self.deck_m) {
            (WagonCategory::Container, Some(d)) if pos(d) && d <= 40.0 => {}
            (WagonCategory::Container, _) => {
                out.push(("deck_m", "デッキ長は 0 より大きく 40 m 以下にしてください".into()))
            }
            (_, Some(_)) => out.push(("deck_m", "デッキ長はコンテナ車だけに設定できます".into())),
            (_, None) => {}
        }
        if self.category != WagonCategory::Container && !self.container_kinds.is_empty() {
            out.push((
                "container_kinds",
                "コンテナの種類はコンテナ車だけに設定できます".into(),
            ));
        }
        if self.category != WagonCategory::Container {
            if self.deck_height_m.is_some() {
                out.push((
                    "deck_height_m",
                    "デッキの高さはコンテナ車だけに設定できます".into(),
                ));
            }
            if self.ft40_ok {
                out.push(("ft40_ok", "40ft 対応はコンテナ車だけに設定できます".into()));
            }
        } else {
            if self.deck_height_m.is_some_and(|h| !(0.3..=1.5).contains(&h)) {
                out.push(("deck_height_m", "デッキの高さは 0.3〜1.5 m にしてください".into()));
            }
            let ft40 = crate::container::ContainerSize::Ft40.length_m();
            if self.ft40_ok && self.deck_m.is_none_or(|d| d < ft40) {
                out.push((
                    "ft40_ok",
                    format!("40ft 対応にはデッキ長が {ft40:.1} m 以上要ります"),
                ));
            }
        }
        if self.category == WagonCategory::Container && !self.products.is_empty() {
            out.push(("products", "コンテナ車の品目はコンテナで決まります".into()));
        }
        for p in &self.products {
            match c.products.get(p) {
                None => out.push(("products", format!("品目 {p} がありません"))),
                Some(prod) => {
                    if let Err(r) = self.carries(prod) {
                        out.push(("products", format!("{}：{}", prod.name, r.message_ja())));
                    }
                }
            }
        }
        out
    }

    /// 品目をこの形式で（コンテナ車ならコンテナに入れて）運べるか（FWAG-007）。
    pub fn carries(&self, p: &Product) -> Result<(), Refusal> {
        let fits = p.carriers.iter().any(|c| match (c, self.category.class()) {
            (Carrier::Wagon(w), Some(cls)) => *w == cls,
            (Carrier::Container(k), None) => {
                self.container_kinds.is_empty() || self.container_kinds.contains(k)
            }
            _ => false,
        });
        if !fits {
            return Err(Refusal::Category);
        }
        if !self.products.is_empty() && !self.products.contains(&p.id) {
            return Err(Refusal::NotListed);
        }
        if p.hazmat.is_some() && !self.hazmat_ok && self.category != WagonCategory::Container {
            return Err(Refusal::Hazmat);
        }
        Ok(())
    }
}

/// 積めない理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// 区分（荷姿）が合わない
    Category,
    /// 専用貨車の品目にない
    NotListed,
    /// 危険物を積めない
    Hazmat,
    /// コンテナ車には直接積めない（コンテナに積む）
    NeedsContainer,
    /// 最大積載を超える
    Overweight,
    /// 容積を超える（かさ高物）
    Overvolume,
}

impl Refusal {
    pub fn message_ja(self) -> &'static str {
        match self {
            Refusal::Category => "この区分の貨車では運べません",
            Refusal::NotListed => "この形式の積める品目にありません",
            Refusal::Hazmat => "危険物を積めない形式です",
            Refusal::NeedsContainer => "コンテナ車にはコンテナに入れて積みます",
            Refusal::Overweight => "最大積載を超えます",
            Refusal::Overvolume => "荷室の容積を超えます",
        }
    }
}

/// 貨車個体の状態（F06 §1 `Wagon.status`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WagonStatus {
    Empty,
    Loading,
    Loaded,
    Unloading,
    Maintenance,
    /// 貨物ロットに予約済み（M6 の輸送計画で使う）
    Reserved {
        lot: i64,
    },
}

impl WagonStatus {
    pub fn label(self) -> &'static str {
        match self {
            WagonStatus::Empty => "空車",
            WagonStatus::Loading => "積込中",
            WagonStatus::Loaded => "積車",
            WagonStatus::Unloading => "取卸中",
            WagonStatus::Maintenance => "検修",
            WagonStatus::Reserved { .. } => "予約",
        }
    }
}

/// いる場所。編成に入っているときは編成の側が正（[`WagonLocation::InConsist`] は表示用に作る）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WagonLocation {
    /// 置き場所を決めていない
    Unplaced,
    InConsist {
        consist: i64,
        position: usize,
    },
    /// 線路（留置線など）の上
    OnTrack {
        segment: i64,
        offset_m: f64,
    },
    /// 駅（所属や留置の目安）
    AtStation {
        station: i64,
    },
    /// 拠点（工場・港）の荷役場所
    AtSite {
        site: i64,
    },
}

/// 積荷。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CargoLoad {
    pub product: String,
    pub tonnes: f64,
}

/// 貨車個体の貨物の状態（走行距離・番号・形式は共有の個体が持つ）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WagonState {
    /// 常備駅（所属）
    #[serde(default)]
    pub home: Option<i64>,
    pub status: WagonStatus,
    pub location: WagonLocation,
    #[serde(default)]
    pub load: Option<CargoLoad>,
}

impl Default for WagonState {
    fn default() -> Self {
        Self {
            home: None,
            status: WagonStatus::Empty,
            location: WagonLocation::Unplaced,
            load: None,
        }
    }
}

/// 個体に対する操作。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WagonAction {
    /// 積込を始める（空車・予約から）
    StartLoading {
        product: String,
        tonnes: f64,
    },
    FinishLoading,
    /// 取卸を始める（積車から）
    StartUnloading,
    FinishUnloading,
    /// 検修に入る・出る（空車だけ）
    Maintenance {
        on: bool,
    },
    Reserve {
        lot: i64,
    },
    Release,
    /// 置き場所（編成に入っていないとき）
    Place {
        location: WagonLocation,
    },
    SetHome {
        station: Option<i64>,
    },
}

/// 操作できない理由。
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ActionError {
    #[error("「{0}」の貨車にはこの操作ができません")]
    Status(&'static str),
    #[error("品目 {0} がありません")]
    NoProduct(String),
    #[error("{}", .0.message_ja())]
    Refused(Refusal),
    #[error("積む量は 0 より大きくしてください")]
    BadTonnes,
    #[error("編成に入っている貨車は、編成の側で動かします")]
    InConsist,
    #[error("置き場所に編成は指定できません")]
    BadLocation,
}

impl WagonState {
    /// 操作を当てる。`in_consist` は編成に入っているか、`max_payload_t` は形式の最大積載。
    pub fn apply(
        &mut self,
        a: &WagonAction,
        spec: &WagonSpec,
        max_payload_t: f64,
        catalog: &Catalog,
        in_consist: bool,
    ) -> Result<(), ActionError> {
        use WagonStatus as S;
        let st = self.status;
        match a {
            WagonAction::StartLoading { product, tonnes } => {
                if !matches!(st, S::Empty | S::Reserved { .. }) {
                    return Err(ActionError::Status(st.label()));
                }
                let p = catalog
                    .products
                    .get(product)
                    .ok_or_else(|| ActionError::NoProduct(product.clone()))?;
                if spec.category == WagonCategory::Container {
                    return Err(ActionError::Refused(Refusal::NeedsContainer));
                }
                spec.carries(p).map_err(ActionError::Refused)?;
                if !(tonnes.is_finite() && *tonnes > 0.0) {
                    return Err(ActionError::BadTonnes);
                }
                if *tonnes > max_payload_t + 1e-9 {
                    return Err(ActionError::Refused(Refusal::Overweight));
                }
                if let Some(v) = spec.volume_m3 {
                    if p.density_t_m3 > 0.0 && tonnes / p.density_t_m3 > v + 1e-9 {
                        return Err(ActionError::Refused(Refusal::Overvolume));
                    }
                }
                self.load = Some(CargoLoad {
                    product: product.clone(),
                    tonnes: *tonnes,
                });
                self.status = S::Loading;
            }
            WagonAction::FinishLoading => {
                if st != S::Loading {
                    return Err(ActionError::Status(st.label()));
                }
                self.status = S::Loaded;
            }
            WagonAction::StartUnloading => {
                if st != S::Loaded {
                    return Err(ActionError::Status(st.label()));
                }
                self.status = S::Unloading;
            }
            WagonAction::FinishUnloading => {
                if st != S::Unloading {
                    return Err(ActionError::Status(st.label()));
                }
                self.status = S::Empty;
                self.load = None;
            }
            WagonAction::Maintenance { on } => match (on, st) {
                (true, S::Empty) => self.status = S::Maintenance,
                (false, S::Maintenance) => self.status = S::Empty,
                _ => return Err(ActionError::Status(st.label())),
            },
            WagonAction::Reserve { lot } => {
                if st != S::Empty {
                    return Err(ActionError::Status(st.label()));
                }
                self.status = S::Reserved { lot: *lot };
            }
            WagonAction::Release => {
                if !matches!(st, S::Reserved { .. }) {
                    return Err(ActionError::Status(st.label()));
                }
                self.status = S::Empty;
            }
            WagonAction::Place { location } => {
                if in_consist {
                    return Err(ActionError::InConsist);
                }
                if matches!(location, WagonLocation::InConsist { .. }) {
                    return Err(ActionError::BadLocation);
                }
                self.location = location.clone();
            }
            WagonAction::SetHome { station } => self.home = *station,
        }
        Ok(())
    }

    /// 換算両数（積車・積込中・取卸中は積車の値）
    pub fn conversion(&self, spec: &WagonSpec) -> f64 {
        if self.load.is_some() {
            spec.conv_loaded
        } else {
            spec.conv_empty
        }
    }

    /// 走行計算に使う積荷の重さ [t]
    pub fn load_t(&self) -> f64 {
        self.load.as_ref().map_or(0.0, |l| l.tonnes)
    }
}

/// すべての品目に、既定の区分（コンテナ車はコンテナ経由）で運べる貨車があるか（AC-F06-1）。
/// 運べない品目の ID を返す。
pub fn uncovered_products(c: &Catalog, specs: &[WagonSpec]) -> Vec<String> {
    c.products
        .values()
        .filter(|p| !specs.iter().any(|s| s.carries(p).is_ok()))
        .map(|p| p.id.clone())
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn cat() -> Catalog {
        Catalog::builtin().unwrap()
    }

    fn defaults() -> Vec<WagonSpec> {
        WagonCategory::ALL
            .into_iter()
            .map(WagonSpec::default_for)
            .collect()
    }

    #[test]
    fn every_product_has_a_wagon() {
        let c = cat();
        assert!(uncovered_products(&c, &defaults()).is_empty());
        for s in defaults() {
            assert!(
                s.validate(&c).is_empty(),
                "{:?}: {:?}",
                s.category,
                s.validate(&c)
            );
        }
    }

    #[test]
    fn carries_by_category_list_and_hazmat() {
        let c = cat();
        let tank = WagonSpec::default_for(WagonCategory::Tank);
        let hopper = WagonSpec::default_for(WagonCategory::Hopper);
        let lime = &c.products["limestone"];
        assert_eq!(tank.carries(lime), Err(Refusal::Category));
        assert_eq!(hopper.carries(lime), Ok(()));
        // 専用貨車：石灰石だけ
        let dedicated = WagonSpec {
            products: vec!["limestone".into()],
            ..hopper.clone()
        };
        assert!(dedicated.validate(&c).is_empty());
        let cement = &c.products["cement"];
        assert_eq!(hopper.carries(cement), Ok(()));
        assert_eq!(dedicated.carries(cement), Err(Refusal::NotListed));
        // 危険物の品目（原油）は危険物を積めないタンク車では運べない
        let crude = &c.products["crude_oil"];
        assert_eq!(tank.carries(crude), Ok(()));
        let no = WagonSpec {
            hazmat_ok: false,
            ..tank.clone()
        };
        assert_eq!(no.carries(crude), Err(Refusal::Hazmat));
        // 区分に合わない品目を専用に指定すると検査で誤り
        let bad = WagonSpec {
            products: vec!["limestone".into(), "nope".into()],
            ..tank
        };
        let e = bad.validate(&c);
        assert_eq!(e.len(), 2);
        let bad = WagonSpec {
            deck_m: Some(20.0),
            conv_loaded: 0.5,
            ..hopper
        };
        let fields: Vec<_> = bad.validate(&c).into_iter().map(|(f, _)| f).collect();
        assert_eq!(fields, vec!["conv", "deck_m"]);
    }

    #[test]
    fn lifecycle_and_tracking() {
        let c = cat();
        let spec = WagonSpec {
            volume_m3: Some(30.0),
            ..WagonSpec::default_for(WagonCategory::Hopper)
        };
        let mut w = WagonState::default();
        let load = |p: &str, t: f64| WagonAction::StartLoading {
            product: p.into(),
            tonnes: t,
        };
        // 取卸は積む前にできない
        assert_eq!(
            w.apply(&WagonAction::StartUnloading, &spec, 35.0, &c, false),
            Err(ActionError::Status("空車"))
        );
        assert_eq!(
            w.apply(&load("limestone", 36.0), &spec, 35.0, &c, false),
            Err(ActionError::Refused(Refusal::Overweight))
        );
        // 石灰石 1.6 t/m³：35 t は 21.9 m³ で入る。石炭（かさ密度が小さい）は容積で制限
        assert_eq!(
            w.apply(&load("limestone", 0.0), &spec, 35.0, &c, false),
            Err(ActionError::BadTonnes)
        );
        let coal = &c.products["coal"];
        let limit = 30.0 * coal.density_t_m3;
        assert!(limit < 35.0);
        assert_eq!(
            w.apply(&load("coal", limit + 1.0), &spec, 35.0, &c, false),
            Err(ActionError::Refused(Refusal::Overvolume))
        );
        w.apply(&load("limestone", 35.0), &spec, 35.0, &c, false).unwrap();
        assert_eq!(w.status, WagonStatus::Loading);
        assert_eq!(w.conversion(&spec), spec.conv_loaded);
        // 積車のまま検修には入れない
        w.apply(&WagonAction::FinishLoading, &spec, 35.0, &c, false)
            .unwrap();
        assert!(w
            .apply(&WagonAction::Maintenance { on: true }, &spec, 35.0, &c, false)
            .is_err());
        assert_eq!(w.load_t(), 35.0);
        w.apply(&WagonAction::StartUnloading, &spec, 35.0, &c, false)
            .unwrap();
        w.apply(&WagonAction::FinishUnloading, &spec, 35.0, &c, false)
            .unwrap();
        assert_eq!((w.status, w.load_t()), (WagonStatus::Empty, 0.0));
        w.apply(&WagonAction::Maintenance { on: true }, &spec, 35.0, &c, false)
            .unwrap();
        w.apply(&WagonAction::Maintenance { on: false }, &spec, 35.0, &c, false)
            .unwrap();
        w.apply(&WagonAction::Reserve { lot: 7 }, &spec, 35.0, &c, false)
            .unwrap();
        assert_eq!(w.status, WagonStatus::Reserved { lot: 7 });
        w.apply(&WagonAction::Release, &spec, 35.0, &c, false).unwrap();
        // 置き場所：編成に入っているときは動かせない
        let at = WagonAction::Place {
            location: WagonLocation::AtStation { station: 3 },
        };
        assert_eq!(w.apply(&at, &spec, 35.0, &c, true), Err(ActionError::InConsist));
        w.apply(&at, &spec, 35.0, &c, false).unwrap();
        assert_eq!(w.location, WagonLocation::AtStation { station: 3 });
        let bad = WagonAction::Place {
            location: WagonLocation::InConsist {
                consist: 1,
                position: 0,
            },
        };
        assert_eq!(
            w.apply(&bad, &spec, 35.0, &c, false),
            Err(ActionError::BadLocation)
        );
        w.apply(&WagonAction::SetHome { station: Some(3) }, &spec, 35.0, &c, false)
            .unwrap();
        assert_eq!(w.home, Some(3));
        // コンテナ車には直接積めない
        let koki = WagonSpec::default_for(WagonCategory::Container);
        let mut k = WagonState::default();
        assert_eq!(
            k.apply(&load("limestone", 10.0), &koki, 40.0, &c, false),
            Err(ActionError::Refused(Refusal::NeedsContainer))
        );
        // 保存の形（JSON）が往復する
        let j = serde_json::to_string(&w).unwrap();
        assert_eq!(serde_json::from_str::<WagonState>(&j).unwrap(), w);
        assert_eq!(WagonCategory::from_code("covered"), Some(WagonCategory::Covered));
        assert_eq!(WagonCategory::Covered.symbol(), "ワム");
    }
}
