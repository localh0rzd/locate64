use locate64_gui::fsio::file_name_for;

#[test]
fn names_that_differ_only_in_case_stay_distinct_on_a_case_insensitive_disk() {
    let a = file_name_for("Media");
    let b = file_name_for("media");
    assert_ne!(a.to_lowercase(), b.to_lowercase());
}

#[test]
fn separators_and_leading_dots_are_escaped() {
    assert_eq!(file_name_for("../x"), "%2E.%2Fx");
    assert_eq!(file_name_for("a@b:c"), "a%40b%3Ac");
    assert_eq!(file_name_for("a.b-c"), "a.b-c");
}

#[test]
fn windows_reserved_names_are_not_used_as_they_are() {
    for name in [
        "con", "nul", "aux", "prn", "com1", "com9", "lpt1", "lpt9", "CON", "Com1",
    ] {
        let got = file_name_for(name);
        let base = got.split('.').next().unwrap().to_lowercase();
        assert!(
            !["con", "nul", "aux", "prn"].contains(&base.as_str())
                && !(base.len() == 4
                    && (base.starts_with("com") || base.starts_with("lpt"))
                    && base.ends_with(|c: char| c.is_ascii_digit())),
            "{name} -> {got}"
        );
    }
    // Names that merely contain one are untouched.
    assert_eq!(file_name_for("console"), "console");
    // The result is still one-to-one with the input.
    assert_ne!(file_name_for("con"), file_name_for("%63on"));
}
