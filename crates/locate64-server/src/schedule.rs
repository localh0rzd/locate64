//! Update schedules: `every <n>m|h|d`, or a five-field cron expression
//! (`minute hour day-of-month month day-of-week`, evaluated in UTC).
use locate64_core::civil_from_unix;

const MAX_INTERVAL_SECONDS: u64 = 365 * 86_400;

/// How far ahead a cron expression is searched for its next time; one that
/// matches nothing in this span (`0 0 31 2 *`) is refused.
const CRON_HORIZON_DAYS: i64 = 366 * 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Schedule {
    /// Every this many seconds.
    Every(u64),
    Cron(Cron),
}

/// The values each cron field allows, as bit sets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cron {
    minutes: u64,
    hours: u64,
    days: u64,
    months: u64,
    weekdays: u64,
    /// A day matches when it fits the day-of-month or the day-of-week if
    /// both fields are restricted, else when it fits both (the classic cron
    /// rule).
    days_or_weekdays: bool,
}

const SYNTAX: &str = "expected `every <n>m`, `every <n>h` or `every <n>d` (at most 365 days), e.g. `every 6h`, or a cron expression of five fields in UTC, e.g. `30 3 * * *`";

impl Schedule {
    /// Parses a schedule; the error says what is expected.
    pub fn parse(text: &str) -> Result<Schedule, String> {
        let text = text.trim();
        if let Some(rest) = text.strip_prefix("every ") {
            return parse_interval(rest.trim());
        }
        let fields: Vec<&str> = text.split_whitespace().collect();
        if fields.len() != 5 {
            return Err(SYNTAX.into());
        }
        let cron = Cron::parse(&fields)?;
        let schedule = Schedule::Cron(cron);
        if schedule.next_after(0).is_none() {
            return Err("this cron expression never matches a date".into());
        }
        Ok(schedule)
    }

    /// The schedule written in its normal form: `every 6h`, or the cron
    /// fields separated by single spaces.
    pub fn normalised(text: &str) -> Result<String, String> {
        let schedule = Schedule::parse(text)?;
        Ok(match schedule {
            Schedule::Every(_) => {
                let rest = text.trim().strip_prefix("every ").unwrap_or("").trim();
                // `parse_interval` accepted it, so it is digits and a unit
                let unit = rest.chars().last().unwrap_or('m');
                let digits: u64 = rest[..rest.len() - 1].parse().unwrap_or(0);
                format!("every {digits}{unit}")
            }
            Schedule::Cron(_) => text.split_whitespace().collect::<Vec<_>>().join(" "),
        })
    }

    /// The first time strictly after `now` (Unix seconds) the schedule is
    /// due: `now` plus the interval, or the next matching minute.
    pub fn next_after(&self, now: u64) -> Option<u64> {
        match self {
            Schedule::Every(seconds) => now.checked_add(*seconds),
            Schedule::Cron(c) => c.next_after(now),
        }
    }
}

fn parse_interval(rest: &str) -> Result<Schedule, String> {
    for (unit, seconds) in [("m", 60u64), ("h", 3600), ("d", 86_400)] {
        if let Some(digits) = rest.strip_suffix(unit) {
            let n: u64 = digits.parse().map_err(|_| SYNTAX.to_string())?;
            // at most a year, so no later arithmetic on the interval overflows
            return match n.checked_mul(seconds) {
                Some(s) if n > 0 && s <= MAX_INTERVAL_SECONDS => Ok(Schedule::Every(s)),
                _ => Err(SYNTAX.to_string()),
            };
        }
    }
    Err(SYNTAX.to_string())
}

/// One field: a comma list of `*`, `n`, `a-b`, each optionally `/step`.
/// Returns the allowed values as a bit set.
fn parse_field(text: &str, min: u32, max: u32, name: &str) -> Result<u64, String> {
    let bad = |why: &str| format!("cron {name} field `{text}`: {why}");
    let number = |s: &str| -> Result<u32, String> {
        s.parse::<u32>()
            .map_err(|_| bad(&format!("`{s}` is not a number")))
    };
    let mut set = 0u64;
    for part in text.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => {
                let step = number(s)?;
                if step == 0 {
                    return Err(bad("the step must be at least 1"));
                }
                (r, step)
            }
            None => (part, 1),
        };
        let (lo, hi) = if range == "*" {
            (min, max)
        } else if let Some((a, b)) = range.split_once('-') {
            (number(a)?, number(b)?)
        } else {
            let n = number(range)?;
            // `5/10` runs from 5 to the end of the field
            (n, if part.contains('/') { max } else { n })
        };
        if lo < min || hi > max || lo > hi {
            return Err(bad(&format!("values must be within {min}-{max}")));
        }
        // `step_by` cannot overflow, whatever the step
        for v in (lo..=hi).step_by(usize::try_from(step).unwrap_or(usize::MAX)) {
            set |= 1 << v;
        }
    }
    Ok(set)
}

impl Cron {
    fn parse(fields: &[&str]) -> Result<Cron, String> {
        let mut weekdays = parse_field(fields[4], 0, 7, "day-of-week")?;
        // both 0 and 7 are Sunday
        if weekdays & (1 << 7) != 0 {
            weekdays = (weekdays & !(1 << 7)) | 1;
        }
        Ok(Cron {
            minutes: parse_field(fields[0], 0, 59, "minute")?,
            hours: parse_field(fields[1], 0, 23, "hour")?,
            days: parse_field(fields[2], 1, 31, "day-of-month")?,
            months: parse_field(fields[3], 1, 12, "month")?,
            weekdays,
            days_or_weekdays: !fields[2].starts_with('*') && !fields[4].starts_with('*'),
        })
    }

    fn day_matches(&self, day_number: i64) -> bool {
        let date = civil_from_unix(day_number * 86_400);
        if self.months & (1 << date.month) == 0 {
            return false;
        }
        let day = self.days & (1 << date.day) != 0;
        // 1970-01-01 was a Thursday; Sunday is 0
        let weekday = self.weekdays & (1 << (day_number + 4).rem_euclid(7)) != 0;
        if self.days_or_weekdays {
            day || weekday
        } else {
            day && weekday
        }
    }

    fn next_after(&self, now: u64) -> Option<u64> {
        let first_minute = now / 60 + 1;
        let first_day = (first_minute * 60 / 86_400) as i64;
        for day in first_day..first_day + CRON_HORIZON_DAYS {
            if !self.day_matches(day) {
                continue;
            }
            // on the first day, only minutes from `first_minute` on count
            let from = if day == first_day {
                (first_minute % 1440) as u32
            } else {
                0
            };
            for minute_of_day in from..1440 {
                let (hour, minute) = (minute_of_day / 60, minute_of_day % 60);
                if self.hours & (1 << hour) != 0 && self.minutes & (1 << minute) != 0 {
                    return Some(day as u64 * 86_400 + u64::from(minute_of_day) * 60);
                }
            }
        }
        None
    }
}
