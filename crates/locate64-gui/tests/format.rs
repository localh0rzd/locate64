use locate64_gui::format::{modified_text, size_text};

#[test]
fn sizes_are_human_readable() {
    assert_eq!(size_text(None), "");
    assert_eq!(size_text(Some(512)), "512 B");
    assert_eq!(size_text(Some(1536)), "1.5 KiB");
    assert_eq!(size_text(Some(3 * 1024 * 1024)), "3.0 MiB");
}

#[test]
fn modified_time_is_shown_in_utc() {
    assert_eq!(modified_text(0), "1970-01-01 00:00");
    assert_eq!(modified_text(1_700_000_000), "2023-11-14 22:13");
}
