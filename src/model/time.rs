//! The clock. A moment is counted the way Windows counts it, in tenths of a
//! microsecond since the year 1601; a civil time is what a calendar and a
//! wall clock show. Stamps are written as 1.1.0 wrote them: RFC 3339 with
//! the local offset.

#[cfg(windows)]
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
#[cfg(windows)]
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
#[cfg(windows)]
use windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
#[cfg(windows)]
use windows::Win32::System::Time::{
    SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime, TzSpecificLocalTimeToSystemTime,
};

/// Tenths of a microsecond between the year 1601 and 1970.
const UNIX_EPOCH: u64 = 116_444_736_000_000_000;
const UNITS_PER_SECOND: u64 = 10_000_000;
const UNITS_PER_MINUTE: u64 = 60 * UNITS_PER_SECOND;
const UNITS_PER_DAY: u64 = 86_400 * UNITS_PER_SECOND;

/// A moment, exact to a tenth of a microsecond. Ordered, so the newest is
/// the largest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Moment(pub u64);

/// A date and a time of day as people read them, with the offset from UTC
/// they are shown in (minutes, east positive).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Civil {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    /// The part of the second past `second`, in tenths of a microsecond.
    pub tick: u32,
    pub offset: i32,
}

impl Moment {
    /// Now.
    pub fn now() -> Moment {
        #[cfg(windows)]
        {
            let time = unsafe { GetSystemTimePreciseAsFileTime() };
            Moment(u64::from(time.dwLowDateTime) | u64::from(time.dwHighDateTime) << 32)
        }
        #[cfg(not(windows))]
        {
            let since = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            Moment::from_unix(since.as_secs() as i64, since.subsec_nanos() / 100)
        }
    }

    #[cfg(windows)]
    pub fn from_file_time(time: FILETIME) -> Moment {
        Moment(u64::from(time.dwLowDateTime) | u64::from(time.dwHighDateTime) << 32)
    }

    #[cfg(windows)]
    pub fn to_file_time(self) -> FILETIME {
        FILETIME {
            dwLowDateTime: self.0 as u32,
            dwHighDateTime: (self.0 >> 32) as u32,
        }
    }

    /// From seconds and tenths of a microsecond since 1970.
    pub fn from_unix(seconds: i64, units: u32) -> Moment {
        let units =
            seconds as i128 * UNITS_PER_SECOND as i128 + i128::from(units) + UNIX_EPOCH as i128;
        Moment(units.max(0) as u64)
    }

    /// Seconds and tenths of a microsecond since 1970.
    pub fn to_unix(self) -> (i64, u32) {
        let units = self.0 as i128 - UNIX_EPOCH as i128;
        (
            units.div_euclid(UNITS_PER_SECOND as i128) as i64,
            units.rem_euclid(UNITS_PER_SECOND as i128) as u32,
        )
    }

    /// The moment read with a given offset from UTC.
    pub fn at_offset(self, offset: i32) -> Civil {
        let shifted =
            (self.0 as i128 + i128::from(offset) * UNITS_PER_MINUTE as i128).max(0) as u64;
        // The epoch is a whole number of days after the year 1601.
        let days = (shifted / UNITS_PER_DAY) as i64 - (UNIX_EPOCH / UNITS_PER_DAY) as i64;
        let (year, month, day) = civil_from_days(days);
        let rest = shifted % UNITS_PER_DAY;
        Civil {
            year,
            month,
            day,
            hour: (rest / (60 * UNITS_PER_MINUTE)) as u8,
            minute: (rest / UNITS_PER_MINUTE % 60) as u8,
            second: (rest / UNITS_PER_SECOND % 60) as u8,
            tick: (rest % UNITS_PER_SECOND) as u32,
            offset,
        }
    }

    /// The moment in UTC.
    pub fn utc(self) -> Civil {
        self.at_offset(0)
    }

    /// The moment as the wall clock on this computer shows it, with that
    /// clock's offset from UTC at that moment.
    pub fn local(self) -> Civil {
        self.at_offset(self.local_offset())
    }

    /// How far this computer's clock is ahead of UTC at this moment, in
    /// minutes (behind: negative). Windows knows the zone's rules, summer
    /// time included.
    fn local_offset(self) -> i32 {
        #[cfg(not(windows))]
        {
            let _ = self;
            0
        }
        #[cfg(windows)]
        {
            let utc = self.utc();
            let mut local = SYSTEMTIME::default();
            if unsafe { SystemTimeToTzSpecificLocalTime(None, &system_time(utc), &mut local) }
                .is_err()
            {
                return 0;
            }
            // The local reading as if it were UTC, minus the true UTC, is the offset.
            let (mut as_if_utc, mut true_utc) = (FILETIME::default(), FILETIME::default());
            for (civil, file) in [(local, &mut as_if_utc), (system_time(utc), &mut true_utc)] {
                if unsafe { SystemTimeToFileTime(&civil, file) }.is_err() {
                    return 0;
                }
            }
            let difference = Moment::from_file_time(as_if_utc).0 as i128
                - Moment::from_file_time(true_utc).0 as i128;
            (difference / UNITS_PER_MINUTE as i128) as i32
        }
    }

    /// The stamp 1.1.0 writes: local time with its offset.
    pub fn rfc3339(self) -> String {
        self.local().rfc3339()
    }

    /// Read such a stamp, written in any offset. `None` when it is not one.
    pub fn parse_rfc3339(text: &str) -> Option<Moment> {
        Some(Civil::parse_rfc3339(text)?.as_utc())
    }

    /// The moment a wall-clock time on this computer names.
    pub fn from_local(civil: Civil) -> Option<Moment> {
        if !civil.is_valid() {
            return None;
        }
        #[cfg(not(windows))]
        {
            Some(civil.as_utc())
        }
        #[cfg(windows)]
        {
            let mut utc = SYSTEMTIME::default();
            unsafe { TzSpecificLocalTimeToSystemTime(None, &system_time(civil), &mut utc) }.ok()?;
            let mut file = FILETIME::default();
            unsafe { SystemTimeToFileTime(&utc, &mut file) }.ok()?;
            // The system's struct holds only thousandths; the rest is kept here.
            Some(Moment::from_file_time(file).plus_units(civil.tick % 10_000))
        }
    }

    #[cfg(windows)]
    fn plus_units(self, units: u32) -> Moment {
        Moment(self.0.saturating_add(u64::from(units)))
    }
}

/// A civil time as the system's own struct, which stops at thousandths.
#[cfg(windows)]
fn system_time(civil: Civil) -> SYSTEMTIME {
    SYSTEMTIME {
        wYear: civil.year.clamp(1601, 9999) as u16,
        wMonth: civil.month.max(1) as u16,
        wDay: civil.day.max(1) as u16,
        wHour: civil.hour as u16,
        wMinute: civil.minute as u16,
        wSecond: civil.second as u16,
        wMilliseconds: (civil.tick / 10_000) as u16,
        ..Default::default()
    }
}

impl Civil {
    /// Is this a date and a time that exist?
    pub fn is_valid(self) -> bool {
        (1601..=9999).contains(&self.year)
            && (1..=12).contains(&self.month)
            && (1..=days_in_month(self.year, self.month)).contains(&self.day)
            && self.hour < 24
            && self.minute < 60
            && self.second < 60
            && u64::from(self.tick) < UNITS_PER_SECOND
    }

    /// The moment this is, read as if its offset were the one it says.
    pub fn as_utc(self) -> Moment {
        if !self.is_valid() {
            return Moment(0);
        }
        let seconds = days_from_civil(self.year, self.month, self.day) * 86_400
            + i64::from(self.hour) * 3_600
            + i64::from(self.minute) * 60
            + i64::from(self.second)
            - i64::from(self.offset) * 60;
        Moment::from_unix(seconds, self.tick)
    }

    /// The stamp 1.1.0 writes. The fraction of a second is left out when it
    /// is zero, and otherwise shown in as few of three, six or nine digits
    /// as hold it exactly.
    pub fn rfc3339(self) -> String {
        let mut out = format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        );
        let nanos = u64::from(self.tick) * 100;
        if nanos != 0 {
            let digits = if nanos % 1_000_000 == 0 {
                3
            } else if nanos % 1_000 == 0 {
                6
            } else {
                9
            };
            out.push('.');
            out.push_str(&format!("{nanos:09}")[..digits]);
        }
        let offset = self.offset.unsigned_abs();
        out.push_str(&if self.offset == 0 {
            String::from("Z")
        } else {
            format!(
                "{}{:02}:{:02}",
                if self.offset < 0 { '-' } else { '+' },
                offset / 60,
                offset % 60
            )
        });
        out
    }

    /// Read a stamp. `T` may be lower case or a space, and so may `Z`.
    pub fn parse_rfc3339(text: &str) -> Option<Civil> {
        let bytes = text.as_bytes();
        // A run of digits at a fixed place, read as a number.
        let digits = |at: usize, count: usize| -> Option<u32> {
            let part = text.get(at..at + count)?;
            part.bytes()
                .all(|byte| byte.is_ascii_digit())
                .then(|| part.parse().ok())
                .flatten()
        };
        if bytes.len() < 20
            || bytes[4] != b'-'
            || bytes[7] != b'-'
            || !matches!(bytes[10], b'T' | b't' | b' ')
            || bytes[13] != b':'
            || bytes[16] != b':'
        {
            return None;
        }
        let mut civil = Civil {
            year: digits(0, 4)? as i32,
            month: digits(5, 2)? as u8,
            day: digits(8, 2)? as u8,
            hour: digits(11, 2)? as u8,
            minute: digits(14, 2)? as u8,
            second: digits(17, 2)? as u8,
            tick: 0,
            offset: 0,
        };
        // The fraction: each digit is worth a tenth of the one before it,
        // down to a tenth of a microsecond; later digits are dropped.
        let mut at = 19;
        if bytes.get(at) == Some(&b'.') {
            at += 1;
            let start = at;
            let mut weight = UNITS_PER_SECOND;
            while let Some(digit) = bytes.get(at).filter(|byte| byte.is_ascii_digit()) {
                weight /= 10;
                civil.tick += (u64::from(*digit - b'0') * weight) as u32;
                at += 1;
            }
            if at == start {
                return None;
            }
        }
        civil.offset = match text.get(at..) {
            Some("Z" | "z") => 0,
            Some(rest)
                if rest.len() == 6
                    && matches!(rest.as_bytes()[0], b'+' | b'-')
                    && rest.as_bytes()[3] == b':' =>
            {
                let (hours, minutes) = (digits(at + 1, 2)?, digits(at + 4, 2)?);
                if hours > 23 || minutes > 59 {
                    return None;
                }
                let offset = (hours * 60 + minutes) as i32;
                if rest.as_bytes()[0] == b'-' {
                    -offset
                } else {
                    offset
                }
            }
            _ => return None,
        };
        // The leap second 23:59:60 is the first second of the next minute.
        let leap = civil.second == 60;
        if leap {
            civil.second = 59;
        }
        if !civil.is_valid() {
            return None;
        }
        Some(if leap {
            Moment(civil.as_utc().0 + UNITS_PER_SECOND).at_offset(civil.offset)
        } else {
            civil
        })
    }

    /// The name 1.1.0 gives a saved version: `20260131-235959`.
    pub fn history_name(self) -> String {
        format!(
            "{:04}{:02}{:02}-{:02}{:02}{:02}",
            self.year.max(0),
            self.month,
            self.day,
            self.hour,
            self.minute,
            self.second
        )
    }

    /// Read such a name. Only its shape is checked here; whether the date
    /// exists is for the caller to judge, as it is in 1.1.0.
    pub fn from_history_name(text: &str) -> Option<Civil> {
        let bytes = text.as_bytes();
        let digits = |at: usize, count: usize| -> Option<u32> {
            let part = text.get(at..at + count)?;
            part.bytes()
                .all(|byte| byte.is_ascii_digit())
                .then(|| part.parse().ok())
                .flatten()
        };
        if bytes.len() != 15 || bytes[8] != b'-' {
            return None;
        }
        Some(Civil {
            year: digits(0, 4)? as i32,
            month: digits(4, 2)? as u8,
            day: digits(6, 2)? as u8,
            hour: digits(9, 2)? as u8,
            minute: digits(11, 2)? as u8,
            second: digits(13, 2)? as u8,
            tick: 0,
            offset: 0,
        })
    }
}

/// Days in a month; zero for a month that does not exist.
pub fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Has this year a 29th of February?
pub fn is_leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Days from 1970-01-01 to a date: negative before it. The year is shifted
/// to start in March, so a leap day is simply the last day of the year.
fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let year = i64::from(year) - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let day_of_year =
        (153 * (i64::from(month) + if month > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let day_of_era = of_era * 365 + of_era / 4 - of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The date that many days after 1970-01-01.
fn civil_from_days(days: i64) -> (i32, u8, u8) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_pointer = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_pointer + 2) / 5 + 1;
    let month = if month_pointer < 10 {
        month_pointer + 3
    } else {
        month_pointer - 9
    };
    (
        (year_of_era + era * 400 + i64::from(month <= 2)) as i32,
        month as u8,
        day as u8,
    )
}

/// Seconds that pass while the program runs, from an arbitrary start: for
/// timers and animations, never for stamps.
pub fn monotonic() -> f64 {
    #[cfg(not(windows))]
    {
        use std::sync::OnceLock;
        static START: OnceLock<std::time::Instant> = OnceLock::new();
        START
            .get_or_init(std::time::Instant::now)
            .elapsed()
            .as_secs_f64()
    }
    #[cfg(windows)]
    {
        let (mut counter, mut frequency) = (0, 0);
        unsafe {
            let _ = QueryPerformanceCounter(&mut counter);
            let _ = QueryPerformanceFrequency(&mut frequency);
        }
        if frequency <= 0 {
            0.0
        } else {
            counter as f64 / frequency as f64
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_epoch_is_where_files_count_from() {
        let epoch = Moment::from_unix(0, 0);
        assert_eq!(epoch.0, UNIX_EPOCH);
        assert_eq!(epoch.to_unix(), (0, 0));
        assert_eq!(
            (epoch.utc().year, epoch.utc().month, epoch.utc().day),
            (1970, 1, 1)
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_file_time_round_trips() {
        let file = FILETIME {
            dwLowDateTime: 0x1234_5678,
            dwHighDateTime: 0x01DC_0000,
        };
        assert_eq!(Moment::from_file_time(file).to_file_time(), file);
    }

    #[test]
    fn unix_time_round_trips_including_before_1970() {
        for seconds in [
            0i64,
            1,
            999_999_999,
            1_700_000_000,
            -1,
            -86_400,
            -2_208_988_800,
        ] {
            for units in [0u32, 1, 123_456, 9_999_999] {
                assert_eq!(
                    Moment::from_unix(seconds, units).to_unix(),
                    (seconds, units),
                    "{seconds} + {units}"
                );
            }
        }
    }

    #[test]
    fn utc_reads_the_calendar() {
        let moment = Moment::from_unix(20_799 * 86_400 + 3 * 3_600 + 4 * 60 + 5, 6_780_000);
        let utc = moment.utc();
        assert_eq!((utc.year, utc.month, utc.day), (2026, 12, 12));
        assert_eq!((utc.hour, utc.minute, utc.second), (3, 4, 5));
        assert_eq!(
            utc.rfc3339(),
            "2026-12-12T03:04:05.678Z",
            "three digits hold it exactly"
        );
    }

    #[test]
    fn an_offset_moves_the_reading_not_the_moment() {
        let moment = Moment::from_unix(0, 0);
        let east = moment.at_offset(210);
        assert_eq!((east.hour, east.minute, east.offset), (3, 30, 210));
        assert_eq!(east.rfc3339(), "1970-01-01T03:30:00+03:30");
        assert_eq!(east.as_utc(), moment);
        let west = moment.at_offset(-300);
        assert_eq!(
            west.rfc3339(),
            "1969-12-31T19:00:00-05:00",
            "the day before, west of Greenwich"
        );
        assert_eq!(west.as_utc(), moment);
    }

    #[test]
    fn the_fraction_shows_as_many_digits_as_it_needs() {
        let base = Civil {
            year: 2026,
            month: 1,
            day: 2,
            hour: 3,
            minute: 4,
            second: 5,
            tick: 0,
            offset: 0,
        };
        assert_eq!(base.rfc3339(), "2026-01-02T03:04:05Z");
        assert_eq!(
            Civil {
                tick: 120_000,
                ..base
            }
            .rfc3339(),
            "2026-01-02T03:04:05.012Z",
            "twelve thousandths: three digits"
        );
        assert_eq!(
            Civil {
                tick: 123_456,
                ..base
            }
            .rfc3339(),
            "2026-01-02T03:04:05.012345600Z",
            "three digits do not hold it: nine"
        );
        assert_eq!(
            Civil {
                tick: 1_230_000,
                ..base
            }
            .rfc3339(),
            "2026-01-02T03:04:05.123Z"
        );
        assert_eq!(
            Civil {
                tick: 1_234_560,
                ..base
            }
            .rfc3339(),
            "2026-01-02T03:04:05.123456Z",
            "whole microseconds: six"
        );
        assert_eq!(
            Civil {
                tick: 1_234_569,
                ..base
            }
            .rfc3339(),
            "2026-01-02T03:04:05.123456900Z",
            "nine for the rest"
        );
        assert_eq!(
            Civil {
                tick: 9_999_999,
                ..base
            }
            .rfc3339(),
            "2026-01-02T03:04:05.999999900Z"
        );
        assert_eq!(
            Civil {
                offset: 210,
                ..base
            }
            .rfc3339(),
            "2026-01-02T03:04:05+03:30"
        );
        assert_eq!(
            Civil {
                offset: -300,
                ..base
            }
            .rfc3339(),
            "2026-01-02T03:04:05-05:00"
        );
    }

    #[test]
    fn stamps_round_trip_through_text() {
        for text in [
            "2026-12-12T03:04:05Z",
            "2026-12-12T03:04:05.123Z",
            "2026-12-12T03:04:05.123456+03:30",
            "2026-12-12T03:04:05-08:00",
            "2026-01-01T00:00:00.500Z",
            "1999-12-31T23:59:59.999999-00:30",
            "1970-01-01T00:00:00+00:00",
        ] {
            let civil = Civil::parse_rfc3339(text).unwrap_or_else(|| panic!("{text} is a stamp"));
            let again = civil.as_utc().at_offset(civil.offset).rfc3339();
            assert_eq!(again, text.replace("+00:00", "Z"), "{text}");
        }
    }

    #[test]
    fn a_fraction_keeps_only_what_a_tenth_of_a_microsecond_holds() {
        assert_eq!(
            Civil::parse_rfc3339("2026-01-02T03:04:05.5Z").unwrap().tick,
            5_000_000
        );
        assert_eq!(
            Civil::parse_rfc3339("2026-01-02T03:04:05.6789Z")
                .unwrap()
                .tick,
            6_789_000
        );
        assert_eq!(
            Civil::parse_rfc3339("2026-01-02T03:04:05.1234567891Z")
                .unwrap()
                .tick,
            1_234_567
        );
    }

    #[test]
    fn what_is_not_a_stamp_is_refused() {
        for text in [
            "",
            "2026-12-12",
            "2026-12-12 03:04:05",
            "2026-13-12T03:04:05Z",
            "2026-02-30T03:04:05Z",
            "2026-12-12T24:04:05Z",
            "2026-12-12T03:60:05Z",
            "2026-12-12T03:04:61Z",
            "2026-12-12T03:04:05",
            "2026-12-12T03:04:05.",
            "2026-12-12T03:04:05+3:30",
            "2026-12-12T03:04:05+0330",
            "2026-12-12T03:04:05+24:00",
            "2026-12-12T03:04:05Z ",
            "x026-12-12T03:04:05Z",
            "2026-12-12X03:04:05Z",
            "2026-12-12T03:04:05Zjunk",
        ] {
            assert!(
                Moment::parse_rfc3339(text).is_none(),
                "{text:?} was taken for a stamp"
            );
        }
        assert!(
            Moment::parse_rfc3339("2026-12-12t03:04:05z").is_some(),
            "lower case is allowed"
        );
        assert!(
            Moment::parse_rfc3339("2026-12-12 03:04:05+01:00").is_some(),
            "a space stands for T"
        );
    }

    #[test]
    fn a_leap_second_is_the_next_minute() {
        let moment = Moment::parse_rfc3339("2016-12-31T23:59:60Z").unwrap();
        assert_eq!(
            moment,
            Moment::parse_rfc3339("2017-01-01T00:00:00Z").unwrap()
        );
        assert_eq!(
            Civil::parse_rfc3339("2016-12-31T23:59:60+02:00")
                .unwrap()
                .rfc3339(),
            "2017-01-01T00:00:00+02:00"
        );
    }

    #[test]
    fn versions_are_named_by_their_local_time() {
        let civil = Civil {
            year: 2026,
            month: 1,
            day: 31,
            hour: 23,
            minute: 59,
            second: 59,
            tick: 500_000,
            offset: 0,
        };
        assert_eq!(civil.history_name(), "20260131-235959");
        let read = Civil::from_history_name("20260131-235959").unwrap();
        assert_eq!(
            (
                read.year,
                read.month,
                read.day,
                read.hour,
                read.minute,
                read.second
            ),
            (2026, 1, 31, 23, 59, 59)
        );
        for bad in [
            "20260131-23595",
            "20260131_235959",
            "2026-0131-235959",
            "2026ab31-235959",
            "",
        ] {
            assert!(Civil::from_history_name(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn the_calendar_knows_its_months_and_days() {
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(1900, 2), 28);
        assert_eq!(days_in_month(2000, 2), 29);
        assert_eq!(days_in_month(2026, 12), 31);
        assert_eq!(days_in_month(2026, 0), 0);
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(1969, 12, 31), -1);
        assert_eq!(
            days_from_civil(2026, 12, 12),
            20_799,
            "56 years with 14 leap days, then 345 days"
        );
        assert_eq!(
            days_from_civil(2024, 3, 1) - days_from_civil(2024, 2, 28),
            2,
            "over a leap day"
        );
        assert_eq!(
            days_from_civil(2023, 3, 1) - days_from_civil(2023, 2, 28),
            1
        );
        for days in [
            -800_000i64,
            -719_468 + 1,
            -1,
            0,
            1,
            19_000,
            20_799,
            2_932_896,
        ] {
            let (year, month, day) = civil_from_days(days);
            assert_eq!(
                days_from_civil(year, month, day),
                days,
                "{days} days after the epoch"
            );
        }
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_799), (2026, 12, 12));
    }

    #[test]
    fn now_is_after_the_epoch_and_reads_as_a_stamp() {
        let now = Moment::now();
        assert!(now.0 > UNIX_EPOCH);
        let here = now.local();
        assert!(
            here.offset.abs() <= 14 * 60,
            "an offset the world has: {}",
            here.offset
        );
        assert_eq!(here.as_utc(), now, "the local reading is the same moment");
        let text = now.rfc3339();
        assert_eq!(
            Moment::parse_rfc3339(&text),
            Some(now),
            "the stamp comes back as the same moment: {text}"
        );
        assert_eq!(
            Moment::from_local(here),
            Some(now),
            "a local wall-clock time finds its moment again"
        );
    }

    #[test]
    fn a_civil_time_is_valid_or_not() {
        let good = Civil {
            year: 2026,
            month: 11,
            day: 14,
            hour: 9,
            minute: 30,
            second: 0,
            tick: 0,
            offset: 0,
        };
        assert!(good.is_valid());
        for bad in [
            Civil { day: 31, ..good },
            Civil { hour: 24, ..good },
            Civil {
                tick: 10_000_000,
                ..good
            },
            Civil { year: 1600, ..good },
            Civil { month: 13, ..good },
            Civil { month: 0, ..good },
        ] {
            assert!(!bad.is_valid(), "{bad:?}");
            assert_eq!(Moment::from_local(bad), None);
        }
    }

    #[test]
    fn the_clock_runs_forward() {
        let first = monotonic();
        std::thread::sleep(std::time::Duration::from_millis(2));
        assert!(monotonic() > first);
    }
}
