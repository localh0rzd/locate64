//! The Query time zone: the zone in which a Query's calendar dates count
//! days (ADR 0013).

use jiff::Timestamp;
use jiff::tz::TimeZone;

/// A time zone as a full set of IANA rules (for example `Asia/Tokyo`), not a
/// fixed offset, so a range across a daylight-saving change still starts and
/// ends at local midnight. Works natively, on Windows and on wasm32: the zone
/// database is bundled where the OS has none.
#[derive(Clone, Debug)]
pub struct QueryZone {
    tz: TimeZone,
}

impl QueryZone {
    /// UTC, which a search request that names no zone is evaluated in.
    pub const UTC: QueryZone = QueryZone { tz: TimeZone::UTC };

    /// The zone with this IANA name (`Europe/Berlin`), or `None` when there
    /// is no such zone.
    pub fn from_name(name: &str) -> Option<QueryZone> {
        Some(QueryZone {
            tz: TimeZone::get(name).ok()?,
        })
    }

    /// The system's zone; UTC when it cannot be found. Not available without
    /// `native`: wasm32 has no system zone (the host names its own).
    #[cfg(feature = "native")]
    pub fn system() -> QueryZone {
        QueryZone {
            tz: TimeZone::system(),
        }
    }

    /// The IANA name, when the zone has one.
    pub fn name(&self) -> Option<&str> {
        self.tz.iana_name()
    }

    /// The first instant (Unix seconds) of the calendar day `days` days after
    /// 1970-01-01 in this zone; when local midnight does not exist that day,
    /// the first instant that does. `None` outside the supported years.
    pub(crate) fn start_of_day(&self, days: i64) -> Option<i64> {
        let at = Timestamp::from_second(days.checked_mul(86_400)?).ok()?;
        let date = TimeZone::UTC.to_datetime(at).date();
        let zoned = date
            .to_zoned_datetime(self.tz.clone())
            .ok()?
            .start_of_day()
            .ok()?;
        Some(zoned.timestamp().as_second())
    }
}

impl PartialEq for QueryZone {
    fn eq(&self, other: &Self) -> bool {
        self.tz == other.tz
    }
}

impl Eq for QueryZone {}
