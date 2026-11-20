use locate64_core::Fingerprint;

const HEX: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

#[test]
fn any_spelling_parses_to_one_value_and_displays_with_colons() {
    let colons = HEX
        .as_bytes()
        .chunks(2)
        .map(|c| std::str::from_utf8(c).unwrap().to_uppercase())
        .collect::<Vec<_>>()
        .join(":");
    let a = Fingerprint::parse(HEX).unwrap();
    assert_eq!(a, Fingerprint::parse(&colons).unwrap());
    assert_eq!(a, Fingerprint::parse(&format!(" {colons}\n")).unwrap());
    assert_eq!(a.to_string(), colons);
}

#[test]
fn garbage_is_rejected() {
    for bad in [
        "",
        "00:11:22",
        "zz",
        &HEX.replace('0', "g"),
        &format!("{HEX}00"),
    ] {
        assert!(Fingerprint::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn the_fingerprint_of_a_certificate_is_its_sha256() {
    // SHA-256 of the empty input
    assert_eq!(
        Fingerprint::of_der(b"").to_string(),
        "E3:B0:C4:42:98:FC:1C:14:9A:FB:F4:C8:99:6F:B9:24:27:AE:41:E4:64:9B:93:4C:A4:95:99:1B:78:52:B8:55"
    );
}
