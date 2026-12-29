//! コンテナの形式・個体と、コンテナ車への積付け（F06 §2、FT-302）。
//!
//! 積付けはコンテナ車の「デッキ長」と「最大積載」と、台車への荷重のかたよりで検査する：
//!
//! ```text
//! Σ コンテナの長さ ＋ 間隔 × (個数 − 1) ≤ デッキ長
//! Σ (コンテナ自重 ＋ 積荷) ≤ 貨車の最大積載
//! |重心のデッキ中央からのずれ| ≤ デッキ長 × 10%（「中央寄せ」の簡易規則）
//! ```
//!
//! デッキ 20 m のコンテナ車には 12ft×5・20ft×3・31ft×2 が載る。位置を指定しなければ
//! 並べたコンテナを中央に寄せて置く。
//!
//! 海上コンテナ（F18 §7、FT-307）：20ft は一般のコンテナ車、40ft は 40ft 対応のコンテナ車、40ft 背高は
//! 40ft 対応で低床のコンテナ車に積む（[`check_deck`]）。積んだ状態の高さ（[`loaded_height_m`]）は、線路の
//! 建築限界との照査に使う。
//!
//! 形式名・番号は架空（F15 §3）。
//!
//! trace: FT-302, FT-307

use crate::catalog::{Carrier, Catalog, ContainerKind, Product};
use crate::wagon::{CargoLoad, WagonSpec};
use serde::{Deserialize, Serialize};

/// コンテナの長さの区分。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerSize {
    Ft12,
    Ft20,
    Ft31,
    Ft40,
}

impl ContainerSize {
    pub const ALL: [ContainerSize; 4] = [
        ContainerSize::Ft12,
        ContainerSize::Ft20,
        ContainerSize::Ft31,
        ContainerSize::Ft40,
    ];

    /// 外のり長さ [m]
    pub fn length_m(self) -> f64 {
        match self {
            ContainerSize::Ft12 => 3.715,
            ContainerSize::Ft20 => 6.058,
            ContainerSize::Ft31 => 9.410,
            ContainerSize::Ft40 => 12.192,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ContainerSize::Ft12 => "12ft",
            ContainerSize::Ft20 => "20ft",
            ContainerSize::Ft31 => "31ft",
            ContainerSize::Ft40 => "40ft",
        }
    }
}

pub fn kind_label(k: ContainerKind) -> &'static str {
    match k {
        ContainerKind::Dry => "有蓋",
        ContainerKind::Reefer => "冷蔵",
        ContainerKind::Ventilated => "通風",
        ContainerKind::Tank => "タンク",
        ContainerKind::Bulk => "ばら積み",
        ContainerKind::Special => "特殊",
    }
}

/// 持ち主。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Owner {
    Railway,
    Private,
}

/// コンテナ形式。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContainerSpec {
    pub size: ContainerSize,
    pub kind: ContainerKind,
    /// 自重 [t]
    pub tare_t: f64,
    /// 最大積載 [t]
    pub max_load_t: f64,
    /// 容積 [m³]
    pub volume_m3: f64,
    /// 積める品目を限る（空なら種類に適合するすべて）
    #[serde(default)]
    pub products: Vec<String>,
    pub owner: Owner,
    /// 危険物を積める
    #[serde(default)]
    pub hazmat_ok: bool,
    /// 背高（高さ 9ft6in。40ft の海上コンテナだけ、FT-307）
    #[serde(default)]
    pub high_cube: bool,
    /// 海上コンテナ（20ft・40ft。高さは 8ft6in か、背高なら 9ft6in、FT-307）
    #[serde(default, skip_serializing_if = "is_false")]
    pub marine: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// 見本のコンテナ形式（名前・形式）。全品目のコンテナの種類を1つ以上含む。
pub fn sample_types() -> Vec<(&'static str, ContainerSpec)> {
    let s = |size, kind, tare_t, max_load_t, volume_m3, owner, hazmat_ok| ContainerSpec {
        size,
        kind,
        tare_t,
        max_load_t,
        volume_m3,
        products: Vec::new(),
        owner,
        hazmat_ok,
        high_cube: false,
        marine: false,
    };
    // 海上コンテナ（FT-307）：総重量は 20ft 24 t、40ft 30.5 t まで
    let m = |size, tare_t, max_load_t, volume_m3, high_cube| ContainerSpec {
        high_cube,
        marine: true,
        ..s(
            size,
            ContainerKind::Dry,
            tare_t,
            max_load_t,
            volume_m3,
            Owner::Private,
            false,
        )
    };
    use ContainerKind as K;
    use ContainerSize as Z;
    vec![
        (
            "CA形 12ft 有蓋",
            s(Z::Ft12, K::Dry, 1.6, 5.0, 18.7, Owner::Railway, false),
        ),
        (
            "RA形 12ft 冷蔵",
            s(Z::Ft12, K::Reefer, 2.3, 4.5, 15.0, Owner::Railway, false),
        ),
        (
            "VA形 12ft 通風",
            s(Z::Ft12, K::Ventilated, 1.7, 5.0, 19.0, Owner::Railway, false),
        ),
        (
            "UTA形 20ft タンク",
            s(Z::Ft20, K::Tank, 4.0, 18.0, 20.0, Owner::Private, true),
        ),
        (
            "UMA形 20ft ばら積み",
            s(Z::Ft20, K::Bulk, 3.0, 19.0, 28.0, Owner::Private, false),
        ),
        (
            "UFA形 20ft 特殊",
            s(Z::Ft20, K::Special, 3.2, 20.0, 30.0, Owner::Private, false),
        ),
        (
            "UA形 31ft 有蓋",
            s(Z::Ft31, K::Dry, 3.6, 13.8, 48.0, Owner::Private, false),
        ),
        ("MA形 20ft 海上", m(Z::Ft20, 2.3, 21.7, 33.0, false)),
        ("MB形 40ft 海上", m(Z::Ft40, 3.8, 26.7, 67.0, false)),
        ("MC形 40ft 背高 海上", m(Z::Ft40, 3.9, 26.6, 76.0, true)),
    ]
}

/// 積めない理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerRefusal {
    Kind,
    NotListed,
    Hazmat,
    Overweight,
    Overvolume,
}

impl ContainerRefusal {
    pub fn message_ja(self) -> &'static str {
        match self {
            ContainerRefusal::Kind => "この種類のコンテナでは運べません",
            ContainerRefusal::NotListed => "この形式の積める品目にありません",
            ContainerRefusal::Hazmat => "危険物を積めない形式です",
            ContainerRefusal::Overweight => "コンテナの最大積載を超えます",
            ContainerRefusal::Overvolume => "コンテナの容積を超えます",
        }
    }
}

impl ContainerSpec {
    pub fn length_m(&self) -> f64 {
        self.size.length_m()
    }

    /// 外のり高さ [m]
    pub fn height_m(&self) -> f64 {
        if self.high_cube {
            HEIGHT_HIGH_CUBE_M
        } else if self.marine {
            HEIGHT_MARINE_M
        } else {
            HEIGHT_DOMESTIC_M
        }
    }

    /// 大きさの表示（「40ft 背高」など）
    pub fn size_label(&self) -> &'static str {
        if self.high_cube && self.size == ContainerSize::Ft40 {
            "40ft 背高"
        } else {
            self.size.label()
        }
    }

    /// 入力の検査。誤りは（項目名, 説明）の並び。
    pub fn validate(&self, c: &Catalog) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        let pos = |x: f64| x.is_finite() && x > 0.0;
        if !pos(self.tare_t) || self.tare_t > 10.0 {
            out.push((
                "tare_t",
                "自重は 0 より大きく 10 t 以下にしてください".to_string(),
            ));
        }
        if !pos(self.max_load_t) || self.max_load_t > 40.0 {
            out.push((
                "max_load_t",
                "最大積載は 0 より大きく 40 t 以下にしてください".to_string(),
            ));
        }
        if !pos(self.volume_m3) || self.volume_m3 > 100.0 {
            out.push((
                "volume_m3",
                "容積は 0 より大きく 100 m³ 以下にしてください".to_string(),
            ));
        }
        if self.marine && !matches!(self.size, ContainerSize::Ft20 | ContainerSize::Ft40) {
            out.push(("marine", "海上コンテナは 20ft か 40ft にしてください".to_string()));
        }
        if self.high_cube && !(self.marine && self.size == ContainerSize::Ft40) {
            out.push((
                "high_cube",
                "背高にできるのは 40ft の海上コンテナだけです".to_string(),
            ));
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

    /// 品目をこの形式で運べるか（量は見ない）。
    pub fn carries(&self, p: &Product) -> Result<(), ContainerRefusal> {
        if !p.carriers.contains(&Carrier::Container(self.kind)) {
            return Err(ContainerRefusal::Kind);
        }
        if !self.products.is_empty() && !self.products.contains(&p.id) {
            return Err(ContainerRefusal::NotListed);
        }
        if p.hazmat.is_some() && !self.hazmat_ok {
            return Err(ContainerRefusal::Hazmat);
        }
        Ok(())
    }

    /// 量も含めて積めるか。
    pub fn can_load(&self, p: &Product, tonnes: f64) -> Result<(), ContainerRefusal> {
        self.carries(p)?;
        if !(tonnes.is_finite() && tonnes > 0.0 && tonnes <= self.max_load_t + 1e-9) {
            return Err(ContainerRefusal::Overweight);
        }
        if p.density_t_m3 > 0.0
            && (!self.volume_m3.is_finite() || tonnes / p.density_t_m3 > self.volume_m3 + 1e-9)
        {
            return Err(ContainerRefusal::Overvolume);
        }
        Ok(())
    }
}

/// コンテナの状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerStatus {
    Empty,
    Loaded,
}

impl ContainerStatus {
    pub fn label(self) -> &'static str {
        match self {
            ContainerStatus::Empty => "空",
            ContainerStatus::Loaded => "積載",
        }
    }
}

/// いる場所。コンテナは常にちょうど1か所にいる（AC-F06-6）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ContainerLocation {
    Unplaced,
    /// コンテナ車の上。`slot` は前から何番目か、`start_m` はデッキの前端からの位置
    OnWagon {
        wagon: i64,
        slot: usize,
        start_m: f64,
    },
    AtStation {
        station: i64,
    },
    AtSite {
        site: i64,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContainerState {
    pub status: ContainerStatus,
    pub location: ContainerLocation,
    #[serde(default)]
    pub load: Option<CargoLoad>,
}

impl Default for ContainerState {
    fn default() -> Self {
        Self {
            status: ContainerStatus::Empty,
            location: ContainerLocation::Unplaced,
            load: None,
        }
    }
}

impl ContainerState {
    /// 総重量（自重＋積荷）[t]
    pub fn gross_t(&self, spec: &ContainerSpec) -> f64 {
        spec.tare_t + self.load.as_ref().map_or(0.0, |l| l.tonnes)
    }
}

// ---- 高さとコンテナ車の条件（FT-307、F18 §7） ----

/// 国内用のコンテナの高さ [m]
pub const HEIGHT_DOMESTIC_M: f64 = 2.5;
/// 海上コンテナ（8ft6in）の高さ [m]
pub const HEIGHT_MARINE_M: f64 = 2.591;
/// 背高の海上コンテナ（9ft6in）の高さ [m]
pub const HEIGHT_HIGH_CUBE_M: f64 = 2.896;
/// 箱形の積荷の肩の余裕 [m]。トンネルなどの断面は上ほど狭く、四角いコンテナは上の角が先に当たるので、
/// その分だけ高いものとして建築限界と比べる
pub const SHOULDER_M: f64 = 0.3;

/// コンテナ車にこの形式を載せられない理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DeckRefusal {
    #[error("40ft 対応のコンテナ車が必要です")]
    Needs40ft,
    #[error("背高コンテナには低床のコンテナ車（デッキの高さ {LOW_FLOOR_M} m 以下）が必要です")]
    NeedsLowFloor,
    #[error("このコンテナ車には載せられない種類のコンテナです")]
    Kind,
}

/// 低床とみなすデッキの高さの上限 [m]
pub const LOW_FLOOR_M: f64 = crate::wagon::LOW_FLOOR_M;

/// コンテナ車の設備（40ft 対応・低床・載せられる種類）の検査。長さと重さは [`stow`]。
pub fn check_deck(c: &ContainerSpec, w: &WagonSpec) -> Result<(), DeckRefusal> {
    if !w.container_kinds.is_empty() && !w.container_kinds.contains(&c.kind) {
        return Err(DeckRefusal::Kind);
    }
    if c.size == ContainerSize::Ft40 && !w.ft40_ok {
        return Err(DeckRefusal::Needs40ft);
    }
    if c.high_cube && !w.low_floor() {
        return Err(DeckRefusal::NeedsLowFloor);
    }
    Ok(())
}

/// 積んだ状態の高さ（レール面から、肩の余裕を含む）[m]。線路の建築限界と比べる。
pub fn loaded_height_m(c: &ContainerSpec, w: &WagonSpec) -> f64 {
    w.deck_height() + c.height_m() + SHOULDER_M
}

// ---- 積付け ----

/// 積付けの規則。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StowRules {
    /// コンテナどうしの間隔 [m]
    pub gap_m: f64,
    /// 重心のずれの上限（デッキ長に対する割合）
    pub max_offset_ratio: f64,
}

impl Default for StowRules {
    fn default() -> Self {
        Self {
            gap_m: 0.2,
            max_offset_ratio: 0.1,
        }
    }
}

/// 積付けるコンテナ1個。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StowItem {
    pub length_m: f64,
    pub gross_t: f64,
    /// デッキの前端からの位置（None なら全体を中央に寄せて並べる）
    #[serde(default)]
    pub start_m: Option<f64>,
}

/// 積付けの結果。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StowPlan {
    /// 各コンテナの前端の位置 [m]
    pub starts: Vec<f64>,
    /// 使ったデッキ長 [m]（間隔を含む）
    pub used_m: f64,
    pub gross_t: f64,
    /// 重心のデッキ中央からのずれ [m]（前が負）
    pub offset_m: f64,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StowError {
    #[error("デッキ長を超えます（{used_m:.1} m ＞ {deck_m:.1} m）")]
    TooLong { used_m: f64, deck_m: f64 },
    #[error("貨車の最大積載を超えます（{gross_t:.1} t ＞ {max_t:.1} t）")]
    Overweight { gross_t: f64, max_t: f64 },
    #[error("荷重が片側にかたよります（重心のずれ {offset_m:.1} m ＞ {limit_m:.1} m）")]
    Unbalanced { offset_m: f64, limit_m: f64 },
    #[error("コンテナどうしが重なるか、デッキからはみ出します")]
    Overlap,
}

/// コンテナ車（デッキ長 `deck_m`、最大積載 `max_payload_t`）に `items` を前から順に積む。
pub fn stow(
    deck_m: f64,
    max_payload_t: f64,
    items: &[StowItem],
    r: &StowRules,
) -> Result<StowPlan, StowError> {
    if !(deck_m.is_finite() && deck_m > 0.0) {
        return Err(StowError::TooLong {
            used_m: 0.0,
            deck_m: 0.0,
        });
    }
    let gap_m = if r.gap_m.is_finite() {
        r.gap_m.max(0.0)
    } else {
        0.0
    };
    let ratio = if r.max_offset_ratio.is_finite() {
        r.max_offset_ratio.max(0.0)
    } else {
        0.0
    };
    if items
        .iter()
        .any(|i| !(i.length_m.is_finite() && i.length_m > 0.0))
    {
        return Err(StowError::Overlap);
    }
    if items.iter().any(|i| !(i.gross_t.is_finite() && i.gross_t >= 0.0))
        || !(max_payload_t.is_finite() && max_payload_t >= 0.0)
    {
        return Err(StowError::Overweight {
            gross_t: f64::INFINITY,
            max_t: max_payload_t,
        });
    }
    let n = items.len();
    let total_len: f64 = items.iter().map(|i| i.length_m).sum();
    let used_m = total_len + gap_m * n.saturating_sub(1) as f64;
    if !used_m.is_finite() || used_m > deck_m + 1e-9 {
        return Err(StowError::TooLong { used_m, deck_m });
    }
    let gross_t: f64 = items.iter().map(|i| i.gross_t).sum();
    if !gross_t.is_finite() || gross_t > max_payload_t + 1e-9 {
        return Err(StowError::Overweight {
            gross_t,
            max_t: max_payload_t,
        });
    }
    let starts: Vec<f64> = if items.iter().all(|i| i.start_m.is_none()) {
        let mut x = (deck_m - used_m) / 2.0;
        items
            .iter()
            .map(|i| {
                let s = x;
                x += i.length_m + gap_m;
                s
            })
            .collect()
    } else {
        // 位置の指定がないものは、前のコンテナのすぐ後ろ
        let mut x = 0.0;
        items
            .iter()
            .map(|i| {
                let s = i.start_m.unwrap_or(x);
                x = s + i.length_m + gap_m;
                s
            })
            .collect()
    };
    for (k, (s, i)) in starts.iter().zip(items).enumerate() {
        if !(s.is_finite() && *s >= -1e-9 && s + i.length_m <= deck_m + 1e-9) {
            return Err(StowError::Overlap);
        }
        if k > 0 && *s < starts[k - 1] + items[k - 1].length_m - 1e-9 {
            return Err(StowError::Overlap);
        }
    }
    let offset_m = if gross_t > 0.0 {
        starts
            .iter()
            .zip(items)
            .map(|(s, i)| (s + i.length_m / 2.0) * i.gross_t)
            .sum::<f64>()
            / gross_t
            - deck_m / 2.0
    } else {
        0.0
    };
    let limit_m = deck_m * ratio;
    if !offset_m.is_finite() || offset_m.abs() > limit_m + 1e-9 {
        return Err(StowError::Unbalanced { offset_m, limit_m });
    }
    Ok(StowPlan {
        starts,
        used_m,
        gross_t,
        offset_m,
    })
}

/// すべての品目に、貨車か見本のコンテナのどれかで運べるものがあるか（AC-F06-1 のコンテナ側）。
pub fn products_without_container(c: &Catalog, types: &[ContainerSpec]) -> Vec<String> {
    c.products
        .values()
        .filter(|p| p.carriers.iter().any(|x| matches!(x, Carrier::Container(_))))
        .filter(|p| !types.iter().any(|t| t.carries(p).is_ok()))
        .map(|p| p.id.clone())
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// 海上コンテナ（F18 §7）：20ft は一般のコンテナ車、40ft は対応車、背高は低床車だけ。
    /// 積んだ高さは、背高だけが狭小の限界（3.90 m）を超える
    #[test]
    fn marine_containers_need_the_right_wagon() {
        use crate::wagon::{WagonCategory, WagonSpec};
        let t = sample_types();
        let of = |p: &str| t.iter().find(|x| x.0.starts_with(p)).unwrap().1.clone();
        let (ft12, m20, m40, hc) = (of("CA"), of("MA"), of("MB"), of("MC"));
        let plain = WagonSpec::default_for(WagonCategory::Container);
        let ft40 = WagonSpec {
            ft40_ok: true,
            ..plain.clone()
        };
        let low = WagonSpec {
            deck_height_m: Some(0.74),
            ..ft40.clone()
        };
        assert_eq!(check_deck(&m20, &plain), Ok(()));
        assert_eq!(check_deck(&m40, &plain), Err(DeckRefusal::Needs40ft));
        assert_eq!(check_deck(&m40, &ft40), Ok(()));
        assert_eq!(check_deck(&hc, &plain), Err(DeckRefusal::Needs40ft));
        assert_eq!(check_deck(&hc, &ft40), Err(DeckRefusal::NeedsLowFloor));
        for c in [&ft12, &m20, &m40, &hc] {
            assert_eq!(check_deck(c, &low), Ok(()));
        }
        let reefer_only = WagonSpec {
            container_kinds: vec![ContainerKind::Reefer],
            ..low.clone()
        };
        assert_eq!(check_deck(&m20, &reefer_only), Err(DeckRefusal::Kind));
        // 狭小 3.90 m・標準 4.10 m・大型 4.50 m
        assert!((loaded_height_m(&ft12, &plain) - 3.8).abs() < 1e-9);
        assert!(loaded_height_m(&m40, &ft40) < 3.90);
        let h = loaded_height_m(&hc, &low);
        assert!(h > 3.90 && h < 4.10, "{h}");
        assert!(loaded_height_m(&hc, &ft40) > 4.10);
        // 入力の検査
        let cat = Catalog::builtin().unwrap();
        for (_, s) in &t {
            assert!(s.validate(&cat).is_empty(), "{s:?}");
        }
        let fields = |s: ContainerSpec| s.validate(&cat).iter().map(|x| x.0).collect::<Vec<_>>();
        let bad = ContainerSpec {
            size: ContainerSize::Ft31,
            ..m40.clone()
        };
        assert_eq!(fields(bad), ["marine"]);
        let bad = ContainerSpec {
            high_cube: true,
            ..m20.clone()
        };
        assert_eq!(fields(bad), ["high_cube"]);
        // 前の版で保存した形（marine がない）も読める。海上でなければ書き出しも同じ形
        let json = serde_json::to_string(&ft12).unwrap();
        assert!(!json.contains("marine"));
        assert_eq!(serde_json::from_str::<ContainerSpec>(&json).unwrap(), ft12);
    }

    fn items(size: ContainerSize, n: usize, gross: f64) -> Vec<StowItem> {
        vec![
            StowItem {
                length_m: size.length_m(),
                gross_t: gross,
                start_m: None
            };
            n
        ]
    }

    /// F06 §2 の例：デッキ 20 m → 12ft×5・31ft×2・20ft×3
    #[test]
    fn deck_20m_examples() {
        let r = StowRules::default();
        for (size, n) in [
            (ContainerSize::Ft12, 5),
            (ContainerSize::Ft31, 2),
            (ContainerSize::Ft20, 3),
        ] {
            let p = stow(20.0, 40.5, &items(size, n, 6.0), &r).unwrap();
            assert!(p.used_m <= 20.0);
            assert!(p.offset_m.abs() < 1e-9);
            // 1個増やすと長さの違反
            assert!(matches!(
                stow(20.0, 40.5, &items(size, n + 1, 1.0), &r),
                Err(StowError::TooLong { .. })
            ));
        }
        // 40ft ＋ 12ft は 16.1 m で載る
        let mixed = [
            StowItem {
                length_m: ContainerSize::Ft40.length_m(),
                gross_t: 20.0,
                start_m: None,
            },
            StowItem {
                length_m: ContainerSize::Ft12.length_m(),
                gross_t: 5.0,
                start_m: None,
            },
        ];
        assert!(stow(20.0, 40.5, &mixed, &r).is_ok());
    }

    #[test]
    fn weight_and_balance() {
        let r = StowRules::default();
        // 12ft×5 を 9 t ずつ（45 t）は最大積載 40.5 t を超える
        let e = stow(20.0, 40.5, &items(ContainerSize::Ft12, 5, 9.0), &r).unwrap_err();
        assert!(matches!(e, StowError::Overweight { .. }));
        assert!(e.to_string().contains("45.0 t"));
        // 31ft の積車と空車を並べると重心が前に 3 m ずれる（上限 2 m）
        let lopsided = [
            StowItem {
                length_m: ContainerSize::Ft31.length_m(),
                gross_t: 17.0,
                start_m: None,
            },
            StowItem {
                length_m: ContainerSize::Ft31.length_m(),
                gross_t: 3.6,
                start_m: None,
            },
        ];
        assert!(matches!(
            stow(20.0, 40.5, &lopsided, &r),
            Err(StowError::Unbalanced { .. })
        ));
        // 大型1個を片側に寄せない：31ft 1個を前端に置くとかたより、指定なしなら中央
        let one = StowItem {
            length_m: ContainerSize::Ft31.length_m(),
            gross_t: 15.0,
            start_m: Some(0.0),
        };
        assert!(matches!(
            stow(20.0, 40.5, &[one], &r),
            Err(StowError::Unbalanced { .. })
        ));
        let p = stow(20.0, 40.5, &[StowItem { start_m: None, ..one }], &r).unwrap();
        assert!((p.starts[0] - (20.0 - 9.41) / 2.0).abs() < 1e-9);
        // 重なり・はみ出し
        let a = StowItem {
            length_m: 6.058,
            gross_t: 5.0,
            start_m: Some(7.0),
        };
        let b = StowItem {
            length_m: 6.058,
            gross_t: 5.0,
            start_m: Some(10.0),
        };
        assert_eq!(stow(20.0, 40.5, &[a, b], &r), Err(StowError::Overlap));
        let c = StowItem {
            length_m: 6.058,
            gross_t: 5.0,
            start_m: Some(15.0),
        };
        assert_eq!(stow(20.0, 40.5, &[c], &r), Err(StowError::Overlap));
        // 何も積まなければ空の計画
        assert_eq!(stow(20.0, 40.5, &[], &r).unwrap().gross_t, 0.0);
        // NaN の位置・重さはすり抜けず拒否される
        let nan_pos = StowItem {
            length_m: 3.715,
            gross_t: 5.0,
            start_m: Some(f64::NAN),
        };
        assert_eq!(stow(20.0, 40.5, &[nan_pos], &r), Err(StowError::Overlap));
        let nan_wt = StowItem {
            length_m: 3.715,
            gross_t: f64::NAN,
            start_m: None,
        };
        assert!(matches!(
            stow(20.0, 40.5, &[nan_wt], &r),
            Err(StowError::Overweight { .. })
        ));
    }

    #[test]
    fn types_cover_products_and_loading_rules() {
        let c = Catalog::builtin().unwrap();
        let types: Vec<ContainerSpec> = sample_types().into_iter().map(|(_, s)| s).collect();
        assert!(products_without_container(&c, &types).is_empty());
        for (name, t) in sample_types() {
            assert!(t.validate(&c).is_empty(), "{name}");
        }
        let dry = &sample_types()[0].1;
        let reefer = &sample_types()[1].1;
        let paper = c
            .products
            .values()
            .find(|p| p.carriers.contains(&Carrier::Container(ContainerKind::Dry)))
            .unwrap();
        assert_eq!(dry.carries(paper), Ok(()));
        if !paper
            .carriers
            .contains(&Carrier::Container(ContainerKind::Reefer))
        {
            assert_eq!(reefer.carries(paper), Err(ContainerRefusal::Kind));
        }
        assert_eq!(dry.can_load(paper, 6.0), Err(ContainerRefusal::Overweight));
        let only = ContainerSpec {
            products: vec!["nope".into()],
            tare_t: 0.0,
            ..dry.clone()
        };
        let fields: Vec<_> = only.validate(&c).into_iter().map(|(f, _)| f).collect();
        assert_eq!(fields, vec!["tare_t", "products"]);
        let st = ContainerState {
            load: Some(CargoLoad {
                product: paper.id.clone(),
                tonnes: 4.0,
            }),
            ..ContainerState::default()
        };
        assert!((st.gross_t(dry) - 5.6).abs() < 1e-9);
        let j = serde_json::to_string(&st).unwrap();
        assert_eq!(serde_json::from_str::<ContainerState>(&j).unwrap(), st);
    }
}
