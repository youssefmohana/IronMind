//! Dates.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Date {
    pub year: u64,
    pub month: u64,
    pub day: u64,
    /// 0 is Sunday.
    pub weekday: usize,
    pub hour: u64,
    pub minute: u64,
    pub second: u64,
}

const DAY: u64 = 86400;

/// Seconds from the start of 1970 to a moment.
pub fn seconds(year: u64, month: u64, day: u64, of_day: u64) -> u64 {
    // Years start in March here, so that the odd day comes last.
    let (y, m) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + day - 1;
    (days - 719_468) * DAY + of_day
}

pub fn date(seconds: u64) -> Date {
    let (days, rest) = (seconds / DAY, seconds % DAY);
    let z = days + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let m = (5 * doy + 2) / 153;
    let month = if m < 10 { m + 3 } else { m - 9 };
    Date {
        year: yoe + era * 400 + (month <= 2) as u64,
        month,
        day: doy - (153 * m + 2) / 5 + 1,
        weekday: ((days + 4) % 7) as usize,
        hour: rest / 3600,
        minute: rest / 60 % 60,
        second: rest % 60,
    }
}

/// A moment as "2026-12-16 20:05:09".
pub fn stamp(seconds: u64) -> alloc::string::String {
    let t = date(seconds);
    alloc::format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute, t.second)
}

pub const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
pub const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November",
    "December",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_match_the_calendar() {
        for (y, m, d, weekday, days) in [
            (1970, 1, 1, 4, 0),
            (2000, 2, 29, 2, 11016),
            (2000, 3, 1, 3, 11017),
            (2024, 12, 31, 2, 20088),
            (2026, 12, 16, 3, 20803),
            (2100, 3, 1, 1, 47541),
        ] {
            let s = seconds(y, m, d, 3723);
            assert_eq!(s, days * DAY + 3723, "{y}-{m}-{d}");
            let want = Date { year: y, month: m, day: d, weekday, hour: 1, minute: 2, second: 3 };
            assert_eq!(date(s), want);
        }
        for day in 0..60000 {
            let d = date(day * DAY);
            assert_eq!(seconds(d.year, d.month, d.day, 0), day * DAY);
        }
    }
}
