//! 信号設備の要素：線路上の位置、軌道回路の継目、信号機（04章 §4.1・4.2）。
//!
//! 位置は「線路 ID と a 端からの距離」で表す。線路網を編集すると、呼び出し側が位置を付け替える。
//!
//! trace: T-207, T-208

use crate::aspect::AspectSystem;
use rail_track::{Dir, SegmentId};
use serde::{Deserialize, Serialize};

/// 線路上の位置。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Loc {
    pub seg: SegmentId,
    /// 線路の a 端からの距離 [m]
    pub at_m: f64,
}

/// 要素の出どころ（04章 §5.3）。手動で触れた要素は再生成で動かさない。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// 自動で置いた（再生成で置き直す）
    Auto,
    /// 手動で置いた・動かした（再生成で動かさない）
    Pinned,
    /// 自動で置いたものを手動で消した印（再生成で同じ所に置かない）
    Removed,
}

impl Origin {
    pub fn code(self) -> &'static str {
        match self {
            Origin::Auto => "auto",
            Origin::Pinned => "pinned",
            Origin::Removed => "removed",
        }
    }
    pub fn from_code(s: &str) -> Option<Self> {
        Some(match s {
            "auto" => Origin::Auto,
            "pinned" => Origin::Pinned,
            "removed" => Origin::Removed,
            _ => return None,
        })
    }
    /// 線路上に実際にある（消した印ではない）
    pub fn is_live(self) -> bool {
        self != Origin::Removed
    }
}

/// 軌道回路の継目（絶縁継目）。継目で線路を区切ったものが軌道回路になる。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Joint {
    pub loc: Loc,
    pub origin: Origin,
}

/// 信号機の種別（04章 §4.2）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalKind {
    /// 場内：駅への進入
    Home,
    /// 出発：駅からの出発
    Starting,
    /// 閉塞：駅間の閉塞の境界
    Block,
    /// 遠方：場内の手前で現示を予告する（見通しの補助）
    Distant,
    /// 中継：見通しの悪い信号の現示を繰り返す
    Repeater,
    /// 入換：基地・構内の入換（低速）
    Shunt,
}

impl SignalKind {
    pub const ALL: [SignalKind; 6] = [
        SignalKind::Home,
        SignalKind::Starting,
        SignalKind::Block,
        SignalKind::Distant,
        SignalKind::Repeater,
        SignalKind::Shunt,
    ];
    pub fn code(self) -> &'static str {
        match self {
            SignalKind::Home => "home",
            SignalKind::Starting => "starting",
            SignalKind::Block => "block",
            SignalKind::Distant => "distant",
            SignalKind::Repeater => "repeater",
            SignalKind::Shunt => "shunt",
        }
    }
    pub fn from_code(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.code() == s)
    }
    pub fn label_ja(self) -> &'static str {
        match self {
            SignalKind::Home => "場内",
            SignalKind::Starting => "出発",
            SignalKind::Block => "閉塞",
            SignalKind::Distant => "遠方",
            SignalKind::Repeater => "中継",
            SignalKind::Shunt => "入換",
        }
    }
    /// 列車の停止位置を決める主信号（場内・出発・閉塞）。閉塞の区切り・信号間隔の検査はこれだけを見る
    pub fn is_main(self) -> bool {
        matches!(self, SignalKind::Home | SignalKind::Starting | SignalKind::Block)
    }
    /// 停止の現示を持つ（遠方・中継は予告だけで、列車を止めない）
    pub fn is_stop(self) -> bool {
        !matches!(self, SignalKind::Distant | SignalKind::Repeater)
    }
}

/// 信号機。`dir` の向きに進む列車に対して、その先を守る。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Signal {
    pub name: String,
    pub loc: Loc,
    pub dir: Dir,
    pub kind: SignalKind,
    pub aspects: AspectSystem,
    /// 見通し距離 [m]（None なら既定：速度×3 秒）
    pub sight_m: Option<f64>,
    pub origin: Origin,
}
