//! Minimal RFC 3339 / calendar helpers (UTC only), so the app needs no date-time dependency.
//!
//! AT Protocol timestamps are RFC 3339 (`2026-12-01T12:00:00.000Z`); the app only needs to parse
//! them, print a short relative age, and stamp new records with "now".

use std::time::{SystemTime, UNIX_EPOCH};

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Inverse of [`days_from_civil`]: `(year, month 1-12, day 1-31)`.
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn num(s: &str) -> Option<i64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// Parses `YYYY-MM-DDTHH:MM:SS[.fff](Z|+HH:MM|-HH:MM)` into Unix seconds.
pub fn parse_rfc3339(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.len() < 19 || !s.is_char_boundary(19) {
        return None;
    }
    let (date_time, rest) = s.split_at(19);
    let b = date_time.as_bytes();
    if b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') || b[13] != b':' {
        return None;
    }
    if b[16] != b':' {
        return None;
    }
    let (y, mo, d) = (
        num(&date_time[0..4])?,
        num(&date_time[5..7])?,
        num(&date_time[8..10])?,
    );
    let (h, mi, se) = (
        num(&date_time[11..13])?,
        num(&date_time[14..16])?,
        num(&date_time[17..19])?,
    );
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    // Skip fractional seconds.
    let mut rest = rest;
    if let Some(frac) = rest.strip_prefix('.') {
        let digits = frac.bytes().take_while(u8::is_ascii_digit).count();
        rest = &frac[digits..];
    }
    let offset = match rest {
        "" | "Z" | "z" => 0,
        r if r.len() == 6 && (r.starts_with('+') || r.starts_with('-')) => {
            let sign = if r.starts_with('-') { -1 } else { 1 };
            let oh = num(&r[1..3])?;
            let om = num(&r[4..6])?;
            sign * (oh * 3600 + om * 60)
        }
        _ => return None,
    };
    Some(days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + se - offset)
}

/// `2026-12-01T12:00:00.000Z` for the given Unix time.
pub fn format_rfc3339(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.000Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Short age for timelines: `now`, `5m`, `3h`, `2d`, then `Nov 12`, then `Nov 12, 2024`.
pub fn relative(created: i64, now: i64) -> String {
    if created <= 0 {
        return String::new();
    }
    let diff = now - created;
    if diff < 60 {
        return "now".into();
    }
    if diff < 3600 {
        return format!("{}m", diff / 60);
    }
    if diff < 86_400 {
        return format!("{}h", diff / 3600);
    }
    if diff < 7 * 86_400 {
        return format!("{}d", diff / 86_400);
    }
    let (y, m, d) = civil_from_days(created.div_euclid(86_400));
    let (ny, _, _) = civil_from_days(now.div_euclid(86_400));
    let month = MONTHS[(m - 1) as usize];
    if y == ny {
        format!("{month} {d}")
    } else {
        format!("{month} {d}, {y}")
    }
}

/// Full timestamp for tooltips: `Dec 1, 2026, 14:03 UTC`.
pub fn full(created: i64) -> String {
    if created <= 0 {
        return String::new();
    }
    let days = created.div_euclid(86_400);
    let rem = created.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{} {d}, {y}, {:02}:{:02} UTC",
        MONTHS[(m - 1) as usize],
        rem / 3600,
        (rem % 3600) / 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_zulu_with_and_without_fraction() {
        assert_eq!(parse_rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_rfc3339("1970-01-01T00:00:01.123Z"), Some(1));
        assert_eq!(
            parse_rfc3339("2026-12-01T12:00:00.000Z"),
            Some(1_796_126_400)
        );
    }

    #[test]
    fn parses_offsets() {
        let z = parse_rfc3339("2026-12-01T12:00:00Z").unwrap();
        assert_eq!(parse_rfc3339("2026-12-01T14:00:00+02:00"), Some(z));
        assert_eq!(parse_rfc3339("2026-12-01T10:30:00-01:30"), Some(z));
    }

    #[test]
    fn rejects_garbage() {
        for bad in [
            "",
            "yesterday",
            "2026-13-01T00:00:00Z",
            "2026-12-01",
            "2026-12-01T25:00:00Z",
            "2026-12-01T00:00:00+9",
        ] {
            assert_eq!(parse_rfc3339(bad), None, "{bad}");
        }
    }

    #[test]
    fn format_roundtrip_and_leap_days() {
        for t in [0, 951_782_400, 1_709_164_800, 1_796_126_400, 4_102_444_800] {
            assert_eq!(parse_rfc3339(&format_rfc3339(t)), Some(t));
        }
        assert_eq!(format_rfc3339(951_782_400), "2000-02-29T00:00:00.000Z");
        assert_eq!(format_rfc3339(1_709_164_800), "2024-02-29T00:00:00.000Z");
    }

    #[test]
    fn relative_ages() {
        let now = parse_rfc3339("2026-12-01T12:00:00Z").unwrap();
        assert_eq!(relative(now - 5, now), "now");
        assert_eq!(relative(now - 5 * 60, now), "5m");
        assert_eq!(relative(now - 3 * 3600, now), "3h");
        assert_eq!(relative(now - 2 * 86_400, now), "2d");
        assert_eq!(
            relative(parse_rfc3339("2026-11-12T00:00:00Z").unwrap(), now),
            "Nov 12"
        );
        assert_eq!(
            relative(parse_rfc3339("2025-03-04T00:00:00Z").unwrap(), now),
            "Mar 4, 2025"
        );
        assert_eq!(relative(0, now), "");
    }

    #[test]
    fn full_timestamp() {
        assert_eq!(full(1_796_126_400), "Dec 1, 2026, 12:00 UTC");
    }
}
