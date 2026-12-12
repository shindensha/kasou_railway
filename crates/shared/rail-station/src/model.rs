//! 駅・線路の役割・ホーム（04章 §2.1・§2.3、CR-02）。
//!
//! trace: T-201, T-202, T-204, FT-003

use rail_track::SegmentId;
use serde::{Deserialize, Serialize};

/// 駅の種別（04章 §2.1 ＋ CR-02 の貨物の種別）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StationKind {
    /// 旅客駅
    Passenger,
    /// 貨物駅
    Freight,
    /// 信号場（旅客扱いなし、STN-018）
    SignalBox,
    /// 分岐点
    Junction,
    /// 車両基地
    Depot,
    /// 操車場（CR-02）
    Yard,
    /// 引き込み線・専用線（CR-02）
    Siding,
    /// コンテナ駅・コンテナホーム（CR-02）
    ContainerTerminal,
}

impl StationKind {
    pub const ALL: [StationKind; 8] = [
        StationKind::Passenger,
        StationKind::Freight,
        StationKind::SignalBox,
        StationKind::Junction,
        StationKind::Depot,
        StationKind::Yard,
        StationKind::Siding,
        StationKind::ContainerTerminal,
    ];

    pub fn code(self) -> &'static str {
        match self {
            StationKind::Passenger => "passenger",
            StationKind::Freight => "freight",
            StationKind::SignalBox => "signalbox",
            StationKind::Junction => "junction",
            StationKind::Depot => "depot",
            StationKind::Yard => "yard",
            StationKind::Siding => "siding",
            StationKind::ContainerTerminal => "container_terminal",
        }
    }

    pub fn from_code(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.code() == s)
    }

    pub fn label_ja(self) -> &'static str {
        match self {
            StationKind::Passenger => "旅客駅",
            StationKind::Freight => "貨物駅",
            StationKind::SignalBox => "信号場",
            StationKind::Junction => "分岐点",
            StationKind::Depot => "車両基地",
            StationKind::Yard => "操車場",
            StationKind::Siding => "引き込み線",
            StationKind::ContainerTerminal => "コンテナ駅",
        }
    }
}

/// 線路の用途タグ（04章 §2.2 ＋ CR-02 の貨物の用途）。1本の線路に複数付けられる。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackUse {
    /// 通過線
    Through,
    /// 待避線
    Refuge,
    /// 折返し線
    Turnback,
    /// 入出庫線
    DepotAccess,
    /// 留置線
    Stabling,
    /// 着発線（CR-02）
    ArrivalDeparture,
    /// 仕訳線（CR-02）
    Classification,
    /// 出発線（CR-02）
    Departure,
    /// 引上線（CR-02）
    Headshunt,
    /// 荷役線（引き込み線の荷役区間、CR-02）
    Loading,
    /// コンテナホームの荷役線（CR-02）
    ContainerPlatform,
    /// 機回し線（CR-02）
    Runaround,
    /// ハンプ（CR-02）
    Hump,
}

impl TrackUse {
    pub const ALL: [TrackUse; 13] = [
        TrackUse::Through,
        TrackUse::Refuge,
        TrackUse::Turnback,
        TrackUse::DepotAccess,
        TrackUse::Stabling,
        TrackUse::ArrivalDeparture,
        TrackUse::Classification,
        TrackUse::Departure,
        TrackUse::Headshunt,
        TrackUse::Loading,
        TrackUse::ContainerPlatform,
        TrackUse::Runaround,
        TrackUse::Hump,
    ];

    pub fn code(self) -> &'static str {
        match self {
            TrackUse::Through => "through",
            TrackUse::Refuge => "refuge",
            TrackUse::Turnback => "turnback",
            TrackUse::DepotAccess => "depot_access",
            TrackUse::Stabling => "stabling",
            TrackUse::ArrivalDeparture => "arrival_departure",
            TrackUse::Classification => "classification",
            TrackUse::Departure => "departure",
            TrackUse::Headshunt => "headshunt",
            TrackUse::Loading => "loading",
            TrackUse::ContainerPlatform => "container_platform",
            TrackUse::Runaround => "runaround",
            TrackUse::Hump => "hump",
        }
    }

    pub fn from_code(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.code() == s)
    }

    pub fn label_ja(self) -> &'static str {
        match self {
            TrackUse::Through => "通過線",
            TrackUse::Refuge => "待避線",
            TrackUse::Turnback => "折返し線",
            TrackUse::DepotAccess => "入出庫線",
            TrackUse::Stabling => "留置線",
            TrackUse::ArrivalDeparture => "着発線",
            TrackUse::Classification => "仕訳線",
            TrackUse::Departure => "出発線",
            TrackUse::Headshunt => "引上線",
            TrackUse::Loading => "荷役線",
            TrackUse::ContainerPlatform => "コンテナホーム",
            TrackUse::Runaround => "機回し線",
            TrackUse::Hump => "ハンプ",
        }
    }

    /// 貨物の用途（CR-02 で追加したもの）
    pub fn is_freight(self) -> bool {
        matches!(
            self,
            TrackUse::ArrivalDeparture
                | TrackUse::Classification
                | TrackUse::Departure
                | TrackUse::Headshunt
                | TrackUse::Loading
                | TrackUse::ContainerPlatform
                | TrackUse::Runaround
                | TrackUse::Hump
        )
    }
}

/// 駅。線路は持たず、エリア（多角形）の内側の線路が駅の線路になる。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Station {
    pub name: String,
    pub kind: StationKind,
    /// エリアの頂点（経度・緯度、閉じない）
    pub area: Vec<(f64, f64)>,
}

impl Station {
    /// 入力の検証（名前・エリア）。誤りの文の一覧。
    pub fn validate(&self) -> Vec<String> {
        let mut out = Vec::new();
        let n = self.name.trim().chars().count();
        if n == 0 || n > 40 {
            out.push("駅名は 1〜40 文字にしてください".into());
        }
        if self.area.len() < 3 {
            out.push("駅エリアは3点以上の多角形にしてください".into());
        }
        if self
            .area
            .iter()
            .any(|p| !(p.0.is_finite() && p.1.is_finite() && p.0.abs() <= 180.0 && p.1.abs() <= 90.0))
        {
            out.push("駅エリアの座標が正しくありません".into());
        }
        out
    }
}

/// 線路の役割（番線名と用途）。線路の種別（本線・副本線・側線・車両基地）は線路網の属性にある。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TrackRole {
    /// 番線名（「1番線」「中線」など、空でもよい）
    pub number: String,
    pub uses: Vec<TrackUse>,
}

/// ホームの面がある側（線路の a→b に向かって）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Left,
    Right,
}

/// ホームの面（1つの線路に沿う。島式は同じ `group` の2面、04章 §2.3）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlatformFace {
    pub station: i64,
    pub segment: SegmentId,
    /// ホームの範囲（線路の a 端からの距離）
    pub from_m: f64,
    pub to_m: f64,
    pub side: Side,
    /// 島式ホームの組（同じ名前の面は1つのホーム）
    pub group: String,
    /// 有効長 [m]（停車できる編成長の上限＋余裕、STN-003）
    pub effective_len_m: f64,
}

impl PlatformFace {
    /// 検証：範囲が線路の中にあり、有効長が正で線路より長くない。
    pub fn validate(&self, seg_len_m: f64) -> Vec<String> {
        let mut out = Vec::new();
        if !(self.from_m.is_finite() && self.to_m.is_finite())
            || self.from_m < -1e-6
            || self.to_m > seg_len_m + 1e-6
            || self.to_m - self.from_m < 10.0
        {
            out.push(format!(
                "ホームの範囲は線路の中（0〜{seg_len_m:.0} m）で 10 m 以上にしてください"
            ));
        }
        if !self.effective_len_m.is_finite()
            || self.effective_len_m < 10.0
            || self.effective_len_m > seg_len_m + 1e-6
        {
            out.push(format!(
                "有効長は 10 m 以上、線路の長さ（{seg_len_m:.0} m）以下にしてください"
            ));
        }
        if self.group.chars().count() > 20 {
            out.push("ホームの組の名前は 20 文字までです".into());
        }
        out
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn codes_roundtrip_and_freight_kinds_exist() {
        for k in StationKind::ALL {
            assert_eq!(StationKind::from_code(k.code()), Some(k));
        }
        for u in TrackUse::ALL {
            assert_eq!(TrackUse::from_code(u.code()), Some(u));
        }
        // CR-02 の追加分
        assert_eq!(StationKind::from_code("yard"), Some(StationKind::Yard));
        assert_eq!(StationKind::ContainerTerminal.label_ja(), "コンテナ駅");
        let freight: Vec<_> = TrackUse::ALL.into_iter().filter(|u| u.is_freight()).collect();
        assert_eq!(freight.len(), 8);
        assert_eq!(TrackUse::from_code("nope"), None);
        // serde の表現は code と同じ
        assert_eq!(
            serde_json::to_string(&TrackUse::ContainerPlatform).unwrap(),
            "\"container_platform\""
        );
    }

    #[test]
    fn station_and_platform_validation() {
        let s = Station {
            name: "".into(),
            kind: StationKind::Freight,
            area: vec![(139.0, 35.0), (139.1, 35.0)],
        };
        assert_eq!(s.validate().len(), 2);
        let f = PlatformFace {
            station: 1,
            segment: SegmentId::new(1),
            from_m: 50.0,
            to_m: 250.0,
            side: Side::Left,
            group: "1".into(),
            effective_len_m: 260.0,
        };
        assert!(f.validate(300.0).is_empty());
        assert_eq!(f.validate(240.0).len(), 2);
    }
}
