//! ゲーム内の暦と季節・曜日の変動（F04 §8、FT-205）。
//!
//! ゲームの日は整数（0 が開始日）。開始日（グレゴリオ暦の年月日）から日付・曜日を求める。
//! 変動係数 ＝ 品目の月の係数 × 曜日の係数（連休の日は連休の係数）。
//!
//! trace: FT-205

use crate::catalog::Seasons;

/// ゲームの日（0 が開始日）。
pub type Day = i64;

/// 年月日。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct Date {
    pub y: i32,
    pub m: u32,
    pub d: u32,
}

pub fn is_leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

pub fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(y) => 29,
        2 => 28,
        _ => 0,
    }
}

/// 1970-01-01 からの日数（Howard Hinnant の days_from_civil）。
pub fn days_from_civil(dt: Date) -> i64 {
    let y = i64::from(dt.y) - i64::from(dt.m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(dt.m);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(dt.d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// [`days_from_civil`] の逆。
pub fn civil_from_days(z: i64) -> Date {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    Date {
        y: (y + i64::from(m <= 2)) as i32,
        m,
        d,
    }
}

/// ゲームの暦（開始日）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Calendar {
    pub start: Date,
}

impl Default for Calendar {
    /// 既定の開始日：2027-04-01（木）
    fn default() -> Self {
        Self {
            start: Date { y: 2027, m: 4, d: 1 },
        }
    }
}

impl Calendar {
    pub fn date(&self, day: Day) -> Date {
        civil_from_days(days_from_civil(self.start) + day)
    }

    /// 曜日（0 ＝ 月曜 … 6 ＝ 日曜）。
    pub fn weekday(&self, day: Day) -> usize {
        // 1970-01-01 は木曜（3）
        (days_from_civil(self.start) + day + 3).rem_euclid(7) as usize
    }
}

/// 連休の名前（連休でなければ None）。
pub fn holiday_of(s: &Seasons, dt: Date) -> Option<&str> {
    let md = (dt.m, dt.d);
    s.holiday.iter().find_map(|h| {
        let from = (h.from[0], h.from[1]);
        let to = (h.to[0], h.to[1]);
        let inside = if from <= to {
            from <= md && md <= to
        } else {
            md >= from || md <= to
        };
        inside.then_some(h.name.as_str())
    })
}

/// 変動係数の内訳。
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct Factor {
    pub month: f64,
    /// 曜日か連休の係数
    pub weekday: f64,
    pub total: f64,
}

/// 品目 `product`（なければ月の係数 1.0）、曜日の型 `profile` の、日 `day` の変動係数（FIND-008）。
pub fn season_factor(s: &Seasons, cal: &Calendar, product: Option<&str>, profile: &str, day: Day) -> Factor {
    let dt = cal.date(day);
    let month = product
        .and_then(|p| s.month.get(p))
        .and_then(|m| m.get(dt.m as usize - 1))
        .copied()
        .unwrap_or(1.0);
    let weekday = match s.weekday.get(profile) {
        None => 1.0,
        Some(w) => {
            if holiday_of(s, dt).is_some() {
                w.holidays
            } else {
                w.days.get(cal.weekday(day)).copied().unwrap_or(1.0)
            }
        }
    };
    Factor {
        month,
        weekday,
        total: month * weekday,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::catalog::Catalog;

    #[test]
    fn calendar_roundtrip_and_weekdays() {
        for z in [-800_000_i64, -1, 0, 59, 60, 10_957, 20_819, 1_000_000] {
            assert_eq!(days_from_civil(civil_from_days(z)), z);
        }
        assert_eq!(days_from_civil(Date { y: 2000, m: 3, d: 1 }), 11_017);
        let cal = Calendar::default();
        assert_eq!(cal.date(0), Date { y: 2027, m: 4, d: 1 });
        assert_eq!(cal.weekday(0), 3, "2027-04-01 は木曜");
        assert_eq!(cal.date(30), Date { y: 2027, m: 5, d: 1 });
        assert_eq!(cal.weekday(3), 6, "4月4日は日曜");
        // 2028 は閏年
        let leap = Calendar {
            start: Date { y: 2028, m: 2, d: 28 },
        };
        assert_eq!(leap.date(1), Date { y: 2028, m: 2, d: 29 });
        assert_eq!(leap.date(2), Date { y: 2028, m: 3, d: 1 });
    }

    #[test]
    fn season_factors_follow_the_table() {
        let c = Catalog::builtin().unwrap();
        let s = &c.seasons;
        let cal = Calendar::default();
        // 2027-04-01（木）、飲料・工場の型：4月 1.0 × 平日 1.0
        assert_eq!(season_factor(s, &cal, Some("beverage"), "factory", 0).total, 1.0);
        // 4月4日（日）：工場は 0.3、連続操業は 1.0
        assert_eq!(season_factor(s, &cal, Some("cement"), "factory", 3).weekday, 0.3);
        assert_eq!(season_factor(s, &cal, Some("cement"), "continuous", 3).total, 1.0);
        // 7月（91日目＝7月1日、木）：飲料 1.4
        assert_eq!(cal.date(91), Date { y: 2027, m: 7, d: 1 });
        let f = season_factor(s, &cal, Some("beverage"), "factory", 91);
        assert!((f.total - 1.4).abs() < 1e-12);
        // 大型連休（5月3日〜5日）は曜日によらず連休の係数
        let d = days_from_civil(Date { y: 2027, m: 5, d: 4 }) - days_from_civil(cal.start);
        assert_eq!(holiday_of(s, cal.date(d)), Some("大型連休"));
        assert_eq!(season_factor(s, &cal, None, "factory", d).weekday, 0.3);
        assert_eq!(season_factor(s, &cal, None, "city", d).weekday, 1.2);
        // 年末年始は年をまたぐ
        let nye = days_from_civil(Date { y: 2028, m: 1, d: 2 }) - days_from_civil(cal.start);
        assert_eq!(holiday_of(s, cal.date(nye)), Some("年末年始"));
        assert_eq!(holiday_of(s, Date { y: 2028, m: 1, d: 4 }), None);
        // 農産物は 10月 1.8
        let oct = days_from_civil(Date { y: 2027, m: 10, d: 6 }) - days_from_civil(cal.start);
        assert_eq!(season_factor(s, &cal, Some("agri"), "continuous", oct).total, 1.8);
        // 型がなければ 1.0
        assert_eq!(season_factor(s, &cal, None, "none", 3).total, 1.0);
    }
}
