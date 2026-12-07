//! 型付きID（T-005）。
//!
//! 内部IDは SQLite の rowid に対応する `i64`。種類の取り違えを型で防ぐため、
//! エンティティごとに [`define_id!`] で別の型を作る。外部に出す安定IDは UUIDv7（10章 §3）。

use serde::{Deserialize, Serialize};
use std::fmt;

/// 型付きIDを定義する。
///
/// ```
/// rail_core::define_id!(StationId, "STN");
/// let id = StationId::new(3);
/// assert_eq!(id.to_string(), "STN#3");
/// ```
#[macro_export]
macro_rules! define_id {
    ($name:ident, $prefix:literal) => {
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(i64);

        impl $name {
            pub const PREFIX: &'static str = $prefix;
            pub const fn new(raw: i64) -> Self {
                Self(raw)
            }
            pub const fn raw(self) -> i64 {
                self.0
            }
        }

        impl ::std::fmt::Display for $name {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                write!(f, "{}#{}", $prefix, self.0)
            }
        }

        impl From<$name> for i64 {
            fn from(v: $name) -> i64 {
                v.0
            }
        }
    };
}

/// 単調増加のID採番器。決定論のため、採番順は呼び出し順だけで決まる。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IdGen {
    next: i64,
}

impl Default for IdGen {
    fn default() -> Self {
        Self { next: 1 }
    }
}

impl IdGen {
    /// 次に払い出す値を指定して作る（DB読込後は `max(id)+1` を渡す）。
    pub fn starting_at(next: i64) -> Self {
        Self { next: next.max(1) }
    }
    pub fn next_raw(&mut self) -> i64 {
        let v = self.next;
        self.next += 1;
        v
    }
    pub fn peek(&self) -> i64 {
        self.next
    }
}

/// 外部に出す安定ID（UUIDv7）。
///
/// 時刻と乱数を引数で受け取るので、同じ入力からは同じUUIDになる（決定論）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct StableId(uuid::Uuid);

impl StableId {
    /// `unix_ms`：作成時刻（ミリ秒）、`random`：乱数10バイト。
    pub fn v7(unix_ms: u64, random: [u8; 10]) -> Self {
        Self(uuid::Builder::from_unix_timestamp_millis(unix_ms, &random).into_uuid())
    }
    /// 決定論的乱数から生成する。
    pub fn v7_from_rng(unix_ms: u64, rng: &mut impl rand_core::RngCore) -> Self {
        let mut r = [0u8; 10];
        rng.fill_bytes(&mut r);
        Self::v7(unix_ms, r)
    }
    pub fn parse(s: &str) -> Option<Self> {
        uuid::Uuid::parse_str(s).ok().map(Self)
    }
    pub fn as_uuid(&self) -> uuid::Uuid {
        self.0
    }
}

impl fmt::Display for StableId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.hyphenated().fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::SeedTree;

    define_id!(TestId, "TST");
    define_id!(OtherId, "OTH");

    #[test]
    fn typed_id_display_and_order() {
        let a = TestId::new(2);
        let b = TestId::new(10);
        assert!(a < b);
        assert_eq!(a.to_string(), "TST#2");
        assert_eq!(OtherId::new(2).to_string(), "OTH#2");
        assert_eq!(serde_json::to_string(&a).ok().as_deref(), Some("2"));
    }

    #[test]
    fn idgen_is_monotonic_and_restartable() {
        let mut g = IdGen::default();
        assert_eq!((g.next_raw(), g.next_raw(), g.next_raw()), (1, 2, 3));
        let g2 = IdGen::starting_at(42);
        assert_eq!(g2.peek(), 42);
        assert_eq!(IdGen::starting_at(-5).peek(), 1);
    }

    #[test]
    fn stable_id_is_v7_and_deterministic() {
        let mut r1 = SeedTree::new(7).derive("uuid");
        let mut r2 = SeedTree::new(7).derive("uuid");
        let a = StableId::v7_from_rng(1_800_000_000_000, &mut r1);
        let b = StableId::v7_from_rng(1_800_000_000_000, &mut r2);
        assert_eq!(a, b);
        assert_eq!(a.as_uuid().get_version_num(), 7);
        assert_eq!(StableId::parse(&a.to_string()), Some(a));
        // 時刻順に並ぶ
        let c = StableId::v7(1_800_000_000_001, [0; 10]);
        assert!(a < c);
    }
}
