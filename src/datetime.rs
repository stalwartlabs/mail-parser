/*
 * SPDX-FileCopyrightText: 2020 Stalwart Labs <hello@stalw.art>
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

use crate::fields::{date, first_field};
use std::{
    cmp::Ordering,
    fmt,
    hash::{Hash, Hasher},
};

/// Three-letter day names, Sunday first, indexed by
/// [`DateTime::day_of_week`].
pub static DOW: &[&str] = &["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
/// Three-letter month names, January first.
pub static MONTH: &[&str] = &[
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

const RFC822_LEN: usize = "Thu, 24 Dec 2026 10:20:30 +0100".len();
const RFC3339_LEN: usize = "2026-12-24T10:20:30+01:00".len();

/// An RFC 5322 date and time with its zone offset.
///
/// Equality, ordering and hashing use the instant, as
/// [`DateTime::to_timestamp`] returns it: `10:00Z` and `11:00+01:00` on the
/// same day are equal. Compare the fields to tell zone offsets apart.
#[derive(Clone, Copy, Debug, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DateTime {
    /// Year, four digits.
    pub year: u16,
    /// Month, 1 to 12.
    pub month: u8,
    /// Day of the month, 1 to 31.
    pub day: u8,
    /// Hour, 0 to 23.
    pub hour: u8,
    /// Minute, 0 to 59.
    pub minute: u8,
    /// Second, 0 to 59.
    pub second: u8,
    /// Whether the zone offset is negative (west of UTC).
    pub tz_before_gmt: bool,
    /// Hours of the zone offset.
    pub tz_hour: u8,
    /// Minutes of the zone offset.
    pub tz_minute: u8,
}

impl DateTime {
    /// Parses an RFC 5322 date with the header date parser.
    pub fn parse_rfc822(value: &str) -> Option<Self> {
        let bytes = value.as_bytes();
        date::parse_bytes(bytes.get(first_field(bytes, 0..bytes.len()))?)
    }

    /// Parses an RFC 3339 date. A missing time offset, as in a JSCalendar
    /// `LocalDateTime`, reads as a zero offset.
    pub fn parse_rfc3339(value: &str) -> Option<Self> {
        let (date_time, mut zone) = value.as_bytes().split_first_chunk::<19>()?;
        let &[
            y0,
            y1,
            y2,
            y3,
            b'-',
            m0,
            m1,
            b'-',
            d0,
            d1,
            b'T' | b't',
            h0,
            h1,
            b':',
            i0,
            i1,
            b':',
            s0,
            s1,
        ] = date_time
        else {
            return None;
        };

        if let [b'.', b'0'..=b'9', rest @ ..] = zone {
            zone = rest;
            while let [b'0'..=b'9', rest @ ..] = zone {
                zone = rest;
            }
        }
        let (tz_before_gmt, tz_hour, tz_minute) = match *zone {
            [] | [b'Z' | b'z'] => (false, 0, 0),
            [sign @ (b'+' | b'-'), h0, h1, b':', m0, m1] => {
                (sign == b'-', two_digits(h0, h1)?, two_digits(m0, m1)?)
            }
            _ => return None,
        };

        let date = DateTime {
            year: u16::from(two_digits(y0, y1)?) * 100 + u16::from(two_digits(y2, y3)?),
            month: two_digits(m0, m1)?,
            day: two_digits(d0, d1)?,
            hour: two_digits(h0, h1)?,
            minute: two_digits(i0, i1)?,
            second: two_digits(s0, s1)?,
            tz_before_gmt,
            tz_hour,
            tz_minute,
        };
        let days_in_month = match date.month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if date.year.is_multiple_of(4)
                && (!date.year.is_multiple_of(100) || date.year.is_multiple_of(400)) =>
            {
                29
            }
            2 => 28,
            _ => return None,
        };
        ((1..=days_in_month).contains(&date.day)
            && date.hour <= 23
            && date.minute <= 59
            && date.second <= 60
            && date.tz_hour <= 23
            && date.tz_minute <= 59)
            .then_some(date)
    }

    fn zone_sign(&self) -> &'static str {
        if self.tz_before_gmt && (self.tz_hour > 0 || self.tz_minute > 0) {
            "-"
        } else {
            "+"
        }
    }

    /// Formats the date as RFC 5322.
    pub fn to_rfc822(&self) -> String {
        let mut out = String::with_capacity(RFC822_LEN);
        out.push_str(
            DOW.get(self.day_of_week() as usize)
                .copied()
                .unwrap_or_default(),
        );
        out.push_str(", ");
        if self.day < 10 {
            out.push(digit(self.day));
        } else {
            push_two_digits(&mut out, self.day);
        }
        out.push(' ');
        out.push_str(
            MONTH
                .get(self.month.saturating_sub(1) as usize)
                .copied()
                .unwrap_or_default(),
        );
        out.push(' ');
        push_year(&mut out, self.year);
        out.push(' ');
        self.push_time(&mut out);
        out.push(' ');
        out.push_str(self.zone_sign());
        push_two_digits(&mut out, self.tz_hour);
        push_two_digits(&mut out, self.tz_minute);
        out
    }

    /// Formats the date as RFC 3339.
    pub fn to_rfc3339(&self) -> String {
        let mut out = String::with_capacity(RFC3339_LEN);
        push_year(&mut out, self.year);
        out.push('-');
        push_two_digits(&mut out, self.month);
        out.push('-');
        push_two_digits(&mut out, self.day);
        out.push('T');
        self.push_time(&mut out);
        if self.tz_hour != 0 || self.tz_minute != 0 {
            out.push_str(self.zone_sign());
            push_two_digits(&mut out, self.tz_hour);
            out.push(':');
            push_two_digits(&mut out, self.tz_minute);
        } else {
            out.push('Z');
        }
        out
    }

    fn push_time(&self, out: &mut String) {
        push_two_digits(out, self.hour);
        out.push(':');
        push_two_digits(out, self.minute);
        out.push(':');
        push_two_digits(out, self.second);
    }

    /// Whether every field is in range (years 1900 to 3000).
    pub fn is_valid(&self) -> bool {
        (0..=23).contains(&self.tz_hour)
            && (1900..=3000).contains(&self.year)
            && (0..=59).contains(&self.tz_minute)
            && (1..=12).contains(&self.month)
            && (1..=31).contains(&self.day)
            && (0..=23).contains(&self.hour)
            && (0..=59).contains(&self.minute)
            && (0..=59).contains(&self.second)
    }

    /// Seconds since the Unix epoch, applying the zone offset.
    #[inline]
    pub fn to_timestamp(&self) -> i64 {
        self.to_timestamp_local()
            + ((self.tz_hour as i64 * 3600 + self.tz_minute as i64 * 60)
                * if self.tz_before_gmt { 1 } else { -1 })
    }

    /// Seconds since the Unix epoch, ignoring the zone offset.
    pub fn to_timestamp_local(&self) -> i64 {
        let month = self.month as u32;
        let year_base = 4800;
        let m_adj = month.wrapping_sub(3);
        let carry = i64::from(m_adj > month);
        let adjust = if carry > 0 { 12 } else { 0 };
        let y_adj = self.year as i64 + year_base - carry;
        let month_days = ((m_adj.wrapping_add(adjust)) * 62719 + 769) / 2048;
        let leap_days = y_adj / 4 - y_adj / 100 + y_adj / 400;
        (y_adj * 365 + leap_days + month_days as i64 + (self.day as i64 - 1) - 2472632) * 86400
            + self.hour as i64 * 3600
            + self.minute as i64 * 60
            + self.second as i64
    }

    /// Creates a UTC date from seconds since the Unix epoch.
    pub fn from_timestamp(timestamp: i64) -> Self {
        let (z, seconds) = (
            (timestamp.div_euclid(86400)) + 719468,
            timestamp.rem_euclid(86400),
        );
        let era: i64 = (if z >= 0 { z } else { z - 146096 }) / 146097;
        let doe: u64 = (z - era * 146097) as u64;
        let yoe: u64 = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let y: i64 = (yoe as i64) + era * 400;
        let doy: u64 = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d: u64 = doy - (153 * mp + 2) / 5 + 1;
        let m: u64 = if mp < 10 { mp + 3 } else { mp - 9 };
        let (h, mn, s) = (seconds / 3600, (seconds / 60) % 60, seconds % 60);

        DateTime {
            year: (y + i64::from(m <= 2)) as u16,
            month: m as u8,
            day: d as u8,
            hour: h as u8,
            minute: mn as u8,
            second: s as u8,
            tz_before_gmt: false,
            tz_hour: 0,
            tz_minute: 0,
        }
    }

    /// Day of the week, 0 (Sunday) to 6 (Saturday).
    pub fn day_of_week(&self) -> u8 {
        (self.to_timestamp_local().div_euclid(86400) + 4).rem_euclid(7) as u8
    }

    /// Julian day number.
    pub fn julian_day(&self) -> i64 {
        let day = self.day as i64;
        let (month, year) = if self.month > 2 {
            ((self.month - 3) as i64, self.year as i64)
        } else {
            ((self.month + 9) as i64, (self.year as i64 - 1))
        };

        let c = year / 100;
        c * 146097 / 4 + (year - c * 100) * 1461 / 4 + (month * 153 + 2) / 5 + day + 1721119
    }

    /// The same instant in a zone `tz` seconds away from UTC. Offsets too
    /// large for the fields saturate instead of overflowing.
    pub fn to_timezone(&self, tz: i64) -> DateTime {
        let mut dt = DateTime::from_timestamp(self.to_timestamp().saturating_add(tz));
        dt.tz_before_gmt = tz < 0;
        let offset = tz.unsigned_abs();
        dt.tz_hour = u8::try_from(offset / 3600).unwrap_or(u8::MAX);
        dt.tz_minute = ((offset % 3600) / 60) as u8;
        dt
    }
}

fn digit(value: u8) -> char {
    char::from(b'0' + value % 10)
}

fn push_two_digits(out: &mut String, value: u8) {
    if value >= 100 {
        out.push(digit(value / 100));
    }
    out.push(digit(value / 10));
    out.push(digit(value));
}

fn push_year(out: &mut String, year: u16) {
    if year >= 10000 {
        out.push(digit((year / 10000) as u8));
    }
    push_two_digits(out, (year / 100 % 100) as u8);
    push_two_digits(out, (year % 100) as u8);
}

fn two_digits(high: u8, low: u8) -> Option<u8> {
    (high.is_ascii_digit() && low.is_ascii_digit()).then(|| (high - b'0') * 10 + (low - b'0'))
}

impl PartialEq for DateTime {
    fn eq(&self, other: &Self) -> bool {
        self.to_timestamp() == other.to_timestamp()
    }
}

impl Eq for DateTime {}

impl Hash for DateTime {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.to_timestamp().hash(state);
    }
}

impl PartialOrd for DateTime {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for DateTime {
    fn cmp(&self, other: &Self) -> Ordering {
        self.to_timestamp().cmp(&other.to_timestamp())
    }
}

impl fmt::Display for DateTime {
    fn fmt(&self, fmt: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt.write_str(&self.to_rfc3339())
    }
}

impl From<DateTime> for i64 {
    fn from(value: DateTime) -> Self {
        value.to_timestamp()
    }
}

#[cfg(test)]
mod tests {
    use super::DateTime;
    use std::{
        cmp::Ordering,
        collections::{BTreeSet, HashSet},
    };

    fn formatted(date: &DateTime) -> (String, String) {
        let sign = if date.tz_before_gmt && (date.tz_hour > 0 || date.tz_minute > 0) {
            "-"
        } else {
            "+"
        };
        let day = (date.to_timestamp_local() as f64 / 86400.0).floor() as i64 + 4;
        let rfc822 = format!(
            "{}, {} {} {:04} {:02}:{:02}:{:02} {}{:02}{:02}",
            super::DOW[day.rem_euclid(7) as usize],
            date.day,
            super::MONTH
                .get(date.month.saturating_sub(1) as usize)
                .copied()
                .unwrap_or_default(),
            date.year,
            date.hour,
            date.minute,
            date.second,
            sign,
            date.tz_hour,
            date.tz_minute
        );
        let mut rfc3339 = format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            date.year, date.month, date.day, date.hour, date.minute, date.second
        );
        if date.tz_hour != 0 || date.tz_minute != 0 {
            rfc3339 += &format!("{sign}{:02}:{:02}", date.tz_hour, date.tz_minute);
        } else {
            rfc3339.push('Z');
        }
        (rfc822, rfc3339)
    }

    // Every value of every field prints like the `format!` patterns, also out of range.
    #[test]
    fn formats_match_the_format_patterns() {
        let check = |date: DateTime| {
            let (rfc822, rfc3339) = formatted(&date);
            assert_eq!(date.to_rfc822(), rfc822, "{date:?}");
            assert_eq!(date.to_rfc3339(), rfc3339, "{date:?}");
        };
        for tz_before_gmt in [false, true] {
            let date = DateTime {
                year: 2026,
                month: 12,
                day: 24,
                hour: 10,
                minute: 20,
                second: 30,
                tz_before_gmt,
                tz_hour: 0,
                tz_minute: 0,
            };
            for year in 0..=u16::MAX {
                check(DateTime { year, ..date });
            }
            for value in 0..=u8::MAX {
                check(DateTime {
                    month: value,
                    ..date
                });
                check(DateTime { day: value, ..date });
                check(DateTime {
                    hour: value,
                    ..date
                });
                check(DateTime {
                    minute: value,
                    ..date
                });
                check(DateTime {
                    second: value,
                    ..date
                });
                check(DateTime {
                    tz_hour: value,
                    ..date
                });
                check(DateTime {
                    tz_minute: value,
                    ..date
                });
            }
        }
    }

    #[test]
    fn rfc3339_round_trip() {
        for input in [
            "2021-11-20T14:22:01-08:00",
            "1969-02-13T23:32:00-03:30",
            "2004-06-28T23:43:45Z",
        ] {
            let date = DateTime::parse_rfc3339(input).expect("valid");
            assert_eq!(date.to_rfc3339(), input);
        }
        assert_eq!(
            DateTime::parse_rfc3339("2004-06-28T23:43:45.000Z").map(|d| d.to_rfc3339()),
            Some("2004-06-28T23:43:45Z".to_string())
        );
        assert!(DateTime::parse_rfc3339("2004-06-28+23:43:45").is_none());
    }

    #[test]
    fn rfc3339_lower_case_t_and_z() {
        // Lower-case "t" and "z" parse like the upper-case forms (RFC 3339 section 5.6).
        for input in [
            "2021-11-20t14:22:01Z",
            "2021-11-20T14:22:01z",
            "2021-11-20t14:22:01z",
        ] {
            assert_eq!(
                DateTime::parse_rfc3339(input)
                    .map(|d| d.to_rfc3339())
                    .as_deref(),
                Some("2021-11-20T14:22:01Z"),
                "{input}"
            );
        }
        // Lower-case "t" with an explicit offset.
        assert_eq!(
            DateTime::parse_rfc3339("2021-11-20t14:22:01-08:00").map(|d| d.to_rfc3339()),
            Some("2021-11-20T14:22:01-08:00".to_string())
        );
        // A misplaced "t" is rejected like a misplaced "T".
        assert!(DateTime::parse_rfc3339("2021t11-20T14:22:01Z").is_none());
        assert!(DateTime::parse_rfc3339("2021-11-20T14:22:01t").is_none());
    }

    #[test]
    fn rfc3339_rejects_truncated_or_out_of_range_fields() {
        for input in [
            // Fields with too few digits.
            "202-11-20T14:22:01Z",
            "2021-1-20T14:22:01Z",
            "2021-11-2T14:22:01Z",
            "2021-11-20T4:22:01Z",
            "2021-11-20T14:2:01Z",
            "2021-11-20T14:22:1Z",
            "2021-11-20T14:22:01+8:00",
            "2021-11-20T14:22:01+08:0",
            "2021-11-20T14:22:01+08",
            // Fields padded with something other than a digit.
            " 202-11-20T14:22:01Z",
            "2021- 1-20T14:22:01Z",
            "2021-11-20T14:22:01+ 8:00",
            // Text after the date or an empty fraction.
            "2021-11-20T14:22:01Zjunk",
            "2021-11-20T14:22:01-08:00Z",
            "2021-11-20T14:22:01.Z",
            "2021-11-20T14:22:01.",
            // Fields out of range.
            "2021-00-20T14:22:01Z",
            "2021-13-20T14:22:01Z",
            "2021-11-00T14:22:01Z",
            "2021-11-31T14:22:01Z",
            "2021-02-29T14:22:01Z",
            "1900-02-29T14:22:01Z",
            "2021-11-20T24:22:01Z",
            "2021-11-20T14:60:01Z",
            "2021-11-20T14:22:61Z",
            "2021-11-20T14:22:01+24:00",
            "2021-11-20T14:22:01+08:60",
        ] {
            assert!(DateTime::parse_rfc3339(input).is_none(), "{input}");
        }
        // Leap days and leap seconds are valid.
        for input in [
            "2020-02-29T14:22:01Z",
            "2000-02-29T14:22:01Z",
            "1990-12-31T23:59:60Z",
        ] {
            assert_eq!(
                DateTime::parse_rfc3339(input).map(|d| d.to_rfc3339()),
                Some(input.to_string())
            );
        }
    }

    #[test]
    fn rfc3339_without_offset() {
        // A JSCalendar LocalDateTime has no offset.
        for input in ["2021-11-20T14:22:01", "2021-11-20T14:22:01.25"] {
            assert_eq!(
                DateTime::parse_rfc3339(input)
                    .map(|d| d.to_rfc3339())
                    .as_deref(),
                Some("2021-11-20T14:22:01Z"),
                "{input}"
            );
        }
    }

    #[test]
    fn timestamps() {
        let date = DateTime::parse_rfc3339("2021-11-20T14:22:01-08:00").expect("valid");
        assert_eq!(date.to_timestamp(), 1637446921);
        assert_eq!(
            DateTime::from_timestamp(1637446921).to_rfc3339(),
            "2021-11-20T22:22:01Z"
        );
        assert_eq!(date.to_rfc822(), "Sat, 20 Nov 2021 14:22:01 -0800");
        assert_eq!(date.day_of_week(), 6);
        assert!(date.is_valid());
        assert_eq!(i64::from(date), 1637446921);
        assert_eq!(
            date.to_timezone(3600).to_rfc3339(),
            "2021-11-20T23:22:01+01:00"
        );
        assert_eq!(date.julian_day(), 2459539);
    }

    #[test]
    fn equality_ordering_and_hash_agree() {
        // One instant written with different offsets is one value.
        let [utc, cet, west, negative_zero, later] = [
            "2024-01-01T10:00:00Z",
            "2024-01-01T11:00:00+01:00",
            "2024-01-01T09:00:00-01:00",
            "2024-01-01T10:00:00-00:00",
            "2024-01-01T10:00:01Z",
        ]
        .map(|input| DateTime::parse_rfc3339(input).expect("valid"));
        for same in [cet, west, negative_zero] {
            assert_eq!(same, utc);
            assert_eq!(same.cmp(&utc), Ordering::Equal);
            assert!(same < later && same != later);
        }
        let dates = [utc, cet, west, negative_zero, later];
        assert_eq!(BTreeSet::from(dates).len(), 2);
        assert_eq!(HashSet::from(dates).len(), 2);
    }

    #[test]
    fn extreme_timezones_saturate() {
        let date = DateTime::parse_rfc3339("2021-11-20T14:22:01-08:00").expect("valid");
        for tz in [i64::MIN, i64::MIN + 1, i64::MAX] {
            let moved = date.to_timezone(tz);
            assert_eq!(moved.tz_before_gmt, tz < 0);
            assert_eq!(moved.tz_hour, u8::MAX);
            assert!(moved.tz_minute < 60);
        }
        let moved = date.to_timezone(-(5 * 3600 + 30 * 60));
        assert_eq!(moved.to_rfc3339(), "2021-11-20T16:52:01-05:30");
    }
}
