//! 時刻の表現（DES-06 §1.2、TT-028）。運行日 0 時からのミリ秒。24 時以降は 86,400,000 以上。

/// 運行日 0 時からのミリ秒
pub type TimeMs = i64;

pub const SECOND: TimeMs = 1000;
pub const MINUTE: TimeMs = 60 * SECOND;
pub const HOUR: TimeMs = 60 * MINUTE;

/// `HH:MM:SS`（24 時以降は 25:30:00 のように。負は前日として -00:05:00）。
pub fn format_hms(t: TimeMs) -> String {
    let neg = t < 0;
    let s = t.abs() / SECOND;
    format!(
        "{}{:02}:{:02}:{:02}",
        if neg { "-" } else { "" },
        s / 3600,
        (s / 60) % 60,
        s % 60
    )
}

/// `H:MM`・`HH:MM`・`HH:MM:SS` を読む（24 時以降も可）。
pub fn parse_hms(s: &str) -> Option<TimeMs> {
    let parts: Vec<&str> = s.trim().split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    let n: Vec<i64> = parts
        .iter()
        .map(|p| {
            (!p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
                .then(|| p.parse::<i64>().ok())
                .flatten()
        })
        .collect::<Option<_>>()?;
    let (h, m, sec) = (n[0], n[1], n.get(2).copied().unwrap_or(0));
    if !(0..=47).contains(&h) || !(0..60).contains(&m) || !(0..60).contains(&sec) {
        return None;
    }
    Some(h * HOUR + m * MINUTE + sec * SECOND)
}

/// `unit` の倍数に切り上げる（運転時分の丸め、DES-06 §2.1）。
pub fn round_up(t: TimeMs, unit: TimeMs) -> TimeMs {
    if unit <= 0 {
        return t;
    }
    t.div_euclid(unit) * unit + if t.rem_euclid(unit) > 0 { unit } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_and_parse() {
        assert_eq!(format_hms(10 * HOUR + 4 * MINUTE + 30 * SECOND), "10:04:30");
        assert_eq!(format_hms(25 * HOUR + 30 * MINUTE), "25:30:00");
        assert_eq!(format_hms(-5 * MINUTE), "-00:05:00");
        assert_eq!(parse_hms("10:04:30"), Some(10 * HOUR + 4 * MINUTE + 30 * SECOND));
        assert_eq!(parse_hms("25:30"), Some(25 * HOUR + 30 * MINUTE));
        assert_eq!(parse_hms("9:60"), None);
        assert_eq!(parse_hms("+10:05"), None);
        assert_eq!(parse_hms("10:+5"), None);
        assert_eq!(parse_hms("abc"), None);
        assert_eq!(round_up(61_001, 15_000), 75_000);
        assert_eq!(round_up(60_000, 15_000), 60_000);
    }
}
