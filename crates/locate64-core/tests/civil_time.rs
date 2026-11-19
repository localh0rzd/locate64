use locate64_core::{CivilTime, civil_from_unix};

fn t(year: i64, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> CivilTime {
    CivilTime {
        year,
        month,
        day,
        hour,
        minute,
        second,
    }
}

#[test]
fn epoch_and_a_known_timestamp() {
    assert_eq!(civil_from_unix(0), t(1970, 1, 1, 0, 0, 0));
    assert_eq!(civil_from_unix(1_700_000_000), t(2023, 11, 14, 22, 13, 20));
}

#[test]
fn leap_day_and_before_the_epoch() {
    assert_eq!(civil_from_unix(951_782_400), t(2000, 2, 29, 0, 0, 0));
    assert_eq!(civil_from_unix(-1), t(1969, 12, 31, 23, 59, 59));
}
