//! シミュレーション時刻（T-005、02章 §5.2）。
//!
//! 時刻は **i64 ミリ秒**。0 は運用日の 0:00:00。日をまたぐ列車のため 24:00 以降（例 25:30）も表せる。
//! 負の値は前日を表す。

use serde::{Deserialize, Serialize};
use std::fmt;
use std::ops::{Add, AddAssign, Neg, Sub, SubAssign};

pub const MS_PER_SEC: i64 = 1_000;
pub const MS_PER_MIN: i64 = 60 * MS_PER_SEC;
pub const MS_PER_HOUR: i64 = 60 * MS_PER_MIN;
pub const MS_PER_DAY: i64 = 24 * MS_PER_HOUR;

/// 時刻（運用日 0:00 からのミリ秒）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SimTime(i64);

/// 時間の長さ（ミリ秒、負もあり）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SimDuration(i64);

/// 時刻文字列の解析エラー。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("時刻の形式が正しくありません：「{0}」（例：9:05、09:05:30、25:10）")]
pub struct TimeParseError(pub String);

impl SimTime {
    pub const ZERO: SimTime = SimTime(0);
    pub const fn from_ms(ms: i64) -> Self {
        Self(ms)
    }
    pub const fn ms(self) -> i64 {
        self.0
    }
    pub const fn hms(h: i64, m: i64, s: i64) -> Self {
        Self(h * MS_PER_HOUR + m * MS_PER_MIN + s * MS_PER_SEC)
    }
    /// 運用日の番号（0 = 当日、1 = 翌日、-1 = 前日）。
    pub const fn day_index(self) -> i64 {
        self.0.div_euclid(MS_PER_DAY)
    }
    /// 日の中の時刻（0 以上 24h 未満）。
    pub const fn time_of_day(self) -> SimTime {
        SimTime(self.0.rem_euclid(MS_PER_DAY))
    }
    /// `HH:MM`、`HH:MM:SS`、`HH:MM:SS.mmm` を解析する。時は 0〜47 を許す（翌日の深夜帯）。
    pub fn parse(s: &str) -> Result<Self, TimeParseError> {
        let err = || TimeParseError(s.to_string());
        let t = s.trim();
        let (main, frac) = match t.split_once('.') {
            Some((a, b)) => (a, Some(b)),
            None => (t, None),
        };
        let parts: Vec<&str> = main.split(':').collect();
        if !(2..=3).contains(&parts.len()) {
            return Err(err());
        }
        let num = |p: &str, max: i64| -> Result<i64, TimeParseError> {
            if p.is_empty() || p.len() > 2 || !p.bytes().all(|b| b.is_ascii_digit()) {
                return Err(err());
            }
            let v: i64 = p.parse().map_err(|_| err())?;
            if v > max {
                return Err(err());
            }
            Ok(v)
        };
        let h = num(parts[0], 47)?;
        let m = num(parts[1], 59)?;
        let sec = if parts.len() == 3 { num(parts[2], 59)? } else { 0 };
        let ms = match frac {
            None => 0,
            Some(f)
                if parts.len() == 3
                    && (1..=3).contains(&f.len())
                    && f.bytes().all(|b| b.is_ascii_digit()) =>
            {
                let v: i64 = f.parse().map_err(|_| err())?;
                v * 10_i64.pow(3 - f.len() as u32)
            }
            Some(_) => return Err(err()),
        };
        Ok(SimTime(h * MS_PER_HOUR + m * MS_PER_MIN + sec * MS_PER_SEC + ms))
    }
    /// 秒単位で四捨五入した `H:MM:SS`（ダイヤ表示用）。秒が 0 なら `H:MM`。
    pub fn to_hm_s(self) -> String {
        let neg = self.0 < 0;
        let total_s = (self.0.abs() + MS_PER_SEC / 2) / MS_PER_SEC;
        let (h, m, s) = (total_s / 3600, (total_s / 60) % 60, total_s % 60);
        let sign = if neg { "-" } else { "" };
        if s == 0 {
            format!("{sign}{h}:{m:02}")
        } else {
            format!("{sign}{h}:{m:02}:{s:02}")
        }
    }
    /// 秒・分単位への丸め（ダイヤの時刻刻み。単位は正であること）。
    pub fn round_to(self, unit: SimDuration) -> SimTime {
        let u = unit.0.max(1);
        let q = (self.0 + u / 2).div_euclid(u);
        SimTime(q * u)
    }
    pub fn ceil_to(self, unit: SimDuration) -> SimTime {
        let u = unit.0.max(1);
        SimTime(-((-self.0).div_euclid(u)) * u)
    }
}

impl fmt::Display for SimTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let neg = self.0 < 0;
        let a = self.0.abs();
        let (h, m, s, ms) = (
            a / MS_PER_HOUR,
            (a / MS_PER_MIN) % 60,
            (a / MS_PER_SEC) % 60,
            a % MS_PER_SEC,
        );
        if neg {
            write!(f, "-")?;
        }
        if ms == 0 {
            write!(f, "{h:02}:{m:02}:{s:02}")
        } else {
            write!(f, "{h:02}:{m:02}:{s:02}.{ms:03}")
        }
    }
}

impl SimDuration {
    pub const ZERO: SimDuration = SimDuration(0);
    pub const fn from_ms(ms: i64) -> Self {
        Self(ms)
    }
    pub const fn from_secs(s: i64) -> Self {
        Self(s * MS_PER_SEC)
    }
    pub const fn from_mins(m: i64) -> Self {
        Self(m * MS_PER_MIN)
    }
    pub const fn ms(self) -> i64 {
        self.0
    }
    pub fn as_secs_f64(self) -> f64 {
        self.0 as f64 / MS_PER_SEC as f64
    }
    /// 秒（f64）から。ミリ秒に四捨五入する（積分結果を時刻へ戻すとき）。
    pub fn from_secs_f64(s: f64) -> Self {
        Self((s * MS_PER_SEC as f64).round() as i64)
    }
    pub fn abs(self) -> Self {
        Self(self.0.abs())
    }
}

impl fmt::Display for SimDuration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        let a = self.0.abs();
        let (m, s, ms) = (a / MS_PER_MIN, (a / MS_PER_SEC) % 60, a % MS_PER_SEC);
        if ms == 0 {
            write!(f, "{sign}{m}分{s:02}秒")
        } else {
            write!(f, "{sign}{m}分{s:02}.{ms:03}秒")
        }
    }
}

impl Add<SimDuration> for SimTime {
    type Output = SimTime;
    fn add(self, d: SimDuration) -> SimTime {
        SimTime(self.0 + d.0)
    }
}
impl AddAssign<SimDuration> for SimTime {
    fn add_assign(&mut self, d: SimDuration) {
        self.0 += d.0;
    }
}
impl Sub<SimDuration> for SimTime {
    type Output = SimTime;
    fn sub(self, d: SimDuration) -> SimTime {
        SimTime(self.0 - d.0)
    }
}
impl SubAssign<SimDuration> for SimTime {
    fn sub_assign(&mut self, d: SimDuration) {
        self.0 -= d.0;
    }
}
impl Sub<SimTime> for SimTime {
    type Output = SimDuration;
    fn sub(self, o: SimTime) -> SimDuration {
        SimDuration(self.0 - o.0)
    }
}
impl Add for SimDuration {
    type Output = SimDuration;
    fn add(self, o: SimDuration) -> SimDuration {
        SimDuration(self.0 + o.0)
    }
}
impl Sub for SimDuration {
    type Output = SimDuration;
    fn sub(self, o: SimDuration) -> SimDuration {
        SimDuration(self.0 - o.0)
    }
}
impl Neg for SimDuration {
    type Output = SimDuration;
    fn neg(self) -> SimDuration {
        SimDuration(-self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn parse_formats() {
        assert_eq!(SimTime::parse("9:05"), Ok(SimTime::hms(9, 5, 0)));
        assert_eq!(SimTime::parse("09:05:30"), Ok(SimTime::hms(9, 5, 30)));
        assert_eq!(SimTime::parse("25:10"), Ok(SimTime::hms(25, 10, 0)));
        assert_eq!(SimTime::parse("0:00:00.5").map(|t| t.ms()), Ok(500));
        for bad in [
            "",
            "9",
            "9:5:",
            "24:60",
            "48:00",
            "9:05:61",
            "a:00",
            "9:05.5",
            "-1:00",
            "9:05:00.1234",
        ] {
            assert!(SimTime::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn display_and_day() {
        let t = SimTime::hms(25, 3, 7);
        assert_eq!(t.to_string(), "25:03:07");
        assert_eq!(t.day_index(), 1);
        assert_eq!(t.time_of_day(), SimTime::hms(1, 3, 7));
        let n = SimTime::from_ms(-MS_PER_MIN);
        assert_eq!(n.day_index(), -1);
        assert_eq!(n.time_of_day(), SimTime::hms(23, 59, 0));
        assert_eq!(n.to_string(), "-00:01:00");
        assert_eq!(SimTime::hms(7, 0, 0).to_hm_s(), "7:00");
        assert_eq!(
            SimTime::from_ms(SimTime::hms(7, 0, 29).ms() + 600).to_hm_s(),
            "7:00:30"
        );
        assert_eq!(SimDuration::from_secs(95).to_string(), "1分35秒");
    }

    #[test]
    fn arithmetic_and_rounding() {
        let t = SimTime::hms(8, 0, 0) + SimDuration::from_mins(90);
        assert_eq!(t, SimTime::hms(9, 30, 0));
        assert_eq!(t - SimTime::hms(9, 0, 0), SimDuration::from_mins(30));
        let r = SimTime::from_ms(SimTime::hms(9, 0, 14).ms() + 400);
        assert_eq!(r.round_to(SimDuration::from_secs(15)), SimTime::hms(9, 0, 15));
        assert_eq!(
            SimTime::hms(9, 0, 1).ceil_to(SimDuration::from_mins(1)),
            SimTime::hms(9, 1, 0)
        );
        assert_eq!(
            SimTime::hms(9, 1, 0).ceil_to(SimDuration::from_mins(1)),
            SimTime::hms(9, 1, 0)
        );
        assert_eq!(SimDuration::from_secs_f64(1.2345).ms(), 1235);
    }

    proptest! {
        #[test]
        fn parse_display_roundtrip(ms in 0i64..(48 * MS_PER_HOUR)) {
            let t = SimTime::from_ms(ms);
            prop_assert_eq!(SimTime::parse(&t.to_string()), Ok(t));
        }

        #[test]
        fn add_sub_inverse(a in -10_000_000_000i64..10_000_000_000, d in -1_000_000_000i64..1_000_000_000) {
            let t = SimTime::from_ms(a);
            let dd = SimDuration::from_ms(d);
            prop_assert_eq!((t + dd) - dd, t);
            prop_assert_eq!((t + dd) - t, dd);
        }

        #[test]
        fn day_split_recombines(a in -10_000_000_000i64..10_000_000_000) {
            let t = SimTime::from_ms(a);
            prop_assert_eq!(t.day_index() * MS_PER_DAY + t.time_of_day().ms(), a);
            prop_assert!((0..MS_PER_DAY).contains(&t.time_of_day().ms()));
        }
    }
}
