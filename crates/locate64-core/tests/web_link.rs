use locate64_core::{WebLinkError, WebLinkRule, WireHit, web_link};

fn admin(prefix: &str, url: &str) -> WebLinkRule {
    WebLinkRule::new(prefix, url, false).unwrap()
}

fn own(prefix: &str, url: &str) -> WebLinkRule {
    WebLinkRule::new(prefix, url, true).unwrap()
}

#[test]
fn the_rest_of_the_path_is_appended_to_the_url() {
    let rules = [admin("/media", "https://files.example.net/media")];
    assert_eq!(
        web_link("/media/a/b.txt", &rules).as_deref(),
        Some("https://files.example.net/media/a/b.txt")
    );
    assert_eq!(
        web_link("/media", &rules).as_deref(),
        Some("https://files.example.net/media")
    );
}

#[test]
fn a_path_no_prefix_covers_has_no_link() {
    let rules = [admin("/media", "https://f.example/m")];
    assert_eq!(web_link("/other/x", &rules), None);
    assert_eq!(web_link("/x", &[]), None);
}

#[test]
fn a_prefix_matches_only_on_a_segment_boundary() {
    let rules = [admin("/media", "https://f.example/m")];
    assert_eq!(web_link("/mediathek/x", &rules), None);
    assert_eq!(web_link("/media2", &rules), None);
}

#[test]
fn the_longest_matching_prefix_wins() {
    let rules = [
        admin("/media", "https://a.example"),
        admin("/media/films", "https://b.example/f"),
        admin("/", "https://root.example"),
    ];
    assert_eq!(
        web_link("/media/films/x.mkv", &rules).as_deref(),
        Some("https://b.example/f/x.mkv")
    );
    assert_eq!(
        web_link("/media/music/x.mp3", &rules).as_deref(),
        Some("https://a.example/music/x.mp3")
    );
    assert_eq!(
        web_link("/etc/x", &rules).as_deref(),
        Some("https://root.example/etc/x")
    );
}

#[test]
fn root_as_a_prefix_covers_everything() {
    let rules = [admin("/", "https://root.example/files")];
    assert_eq!(
        web_link("/a/b", &rules).as_deref(),
        Some("https://root.example/files/a/b")
    );
    assert_eq!(
        web_link("/", &rules).as_deref(),
        Some("https://root.example/files")
    );
}

#[test]
fn an_own_rule_wins_over_the_admins_on_equal_prefixes_in_either_order() {
    let a = admin("/media", "https://admin.example");
    let o = own("/media", "https://mine.example");
    for rules in [[a.clone(), o.clone()], [o.clone(), a.clone()]] {
        assert_eq!(
            web_link("/media/x", &rules).as_deref(),
            Some("https://mine.example/x")
        );
    }
}

#[test]
fn a_longer_admin_prefix_still_beats_a_shorter_own_one() {
    let rules = [
        own("/media", "https://mine.example"),
        admin("/media/films", "https://admin.example"),
    ];
    assert_eq!(
        web_link("/media/films/x", &rules).as_deref(),
        Some("https://admin.example/x")
    );
}

#[test]
fn segments_are_percent_encoded_like_encode_uri_component() {
    let rules = [admin("/m", "https://f.example")];
    let cases = [
        ("/m/a b", "https://f.example/a%20b"),
        ("/m/a#b", "https://f.example/a%23b"),
        ("/m/a?b", "https://f.example/a%3Fb"),
        ("/m/100%", "https://f.example/100%25"),
        ("/m/é/ü.txt", "https://f.example/%C3%A9/%C3%BC.txt"),
        ("/m/日本", "https://f.example/%E6%97%A5%E6%9C%AC"),
        ("/m/a+b&c=d", "https://f.example/a%2Bb%26c%3Dd"),
        // encodeURIComponent leaves these alone
        ("/m/it's (1)!*~-_.", "https://f.example/it's%20(1)!*~-_."),
    ];
    for (path, want) in cases {
        assert_eq!(web_link(path, &rules).as_deref(), Some(want), "{path}");
    }
}

#[test]
fn one_slash_joins_whatever_the_url_ends_with() {
    for url in [
        "https://f.example/m",
        "https://f.example/m/",
        "https://f.example/m//",
    ] {
        let rules = [admin("/m", url)];
        assert_eq!(
            web_link("/m/a/b", &rules).as_deref(),
            Some("https://f.example/m/a/b"),
            "{url}"
        );
    }
}

#[test]
fn a_bare_host_url_works_with_and_without_a_slash() {
    for url in ["https://f.example", "https://f.example/"] {
        let rules = [admin("/m", url)];
        assert_eq!(
            web_link("/m/a", &rules).as_deref(),
            Some("https://f.example/a")
        );
    }
}

#[test]
fn drive_and_unc_prefixes_validate_and_match() {
    let rules = [
        admin("/C:/Media", "https://d.example/c"),
        admin("//nas/share", "https://d.example/nas"),
    ];
    assert_eq!(
        web_link("/C:/Media/a b.txt", &rules).as_deref(),
        Some("https://d.example/c/a%20b.txt")
    );
    assert_eq!(
        web_link("//nas/share/x/y", &rules).as_deref(),
        Some("https://d.example/nas/x/y")
    );
    assert_eq!(web_link("//nas/shared/x", &rules), None);
    assert!(WebLinkRule::new("/C:", "https://d.example", false).is_ok());
}

#[cfg(windows)]
#[test]
fn prefixes_ignore_ascii_case_on_windows() {
    let rules = [admin("/C:/Media", "https://d.example/c")];
    assert_eq!(
        web_link("/c:/media/X", &rules).as_deref(),
        Some("https://d.example/c/X")
    );
    let rules = [
        admin("/C:/Media", "https://a.example"),
        own("/C:/media", "https://b.example"),
    ];
    assert_eq!(
        web_link("/C:/MEDIA/x", &rules).as_deref(),
        Some("https://b.example/x")
    );
}

#[cfg(not(windows))]
#[test]
fn prefixes_are_case_sensitive_elsewhere() {
    let rules = [admin("/Media", "https://d.example")];
    assert_eq!(web_link("/media/x", &rules), None);
}

#[test]
fn a_prefix_must_be_absolute_and_normalised() {
    for bad in ["", "media", "./media", "/a//b", "/a/./b", "/a/../b", "///x"] {
        assert_eq!(
            WebLinkRule::new(bad, "https://f.example", false).unwrap_err(),
            WebLinkError::InvalidPrefix,
            "{bad:?}"
        );
    }
    assert!(WebLinkRule::new("/", "https://f.example", false).is_ok());
}

#[test]
fn a_url_must_be_absolute_http_or_https_without_query_or_fragment() {
    for bad in [
        "",
        "files.example.net",
        "/media",
        "ftp://f.example",
        "file:///x",
        "https://",
        "https:///x",
        "https://f.example/m?x=1",
        "https://f.example/m#top",
        "https://f.example?",
        "https://f.exa mple/m",
        "javascript:alert(1)",
        "https:f.example",
        "https://user:pw@f.example/m",
        "https://user@f.example",
    ] {
        assert_eq!(
            WebLinkRule::new("/m", bad, false).unwrap_err(),
            WebLinkError::InvalidUrl,
            "{bad:?}"
        );
    }
    for good in [
        "http://f.example",
        "HTTPS://f.example/m",
        "https://f.example:8080/m/",
    ] {
        assert!(WebLinkRule::new("/m", good, false).is_ok(), "{good}");
    }
}

fn wire(extra: &str) -> String {
    format!(
        r#"{{"database":null,"path":"/a","type":"file","size":1,"folder_size":null,"entry_count":null,
        "mtime":0,"btime":null,"rank_class":"exact"{extra}}}"#
    )
}

#[test]
fn a_wire_hit_without_web_link_still_deserializes_and_has_none() {
    let hit: locate64_core::Hit = serde_json::from_str::<WireHit>(&wire("")).unwrap().into();
    assert_eq!(hit.web_link(), None);
}

#[test]
fn a_wire_hit_carries_its_web_link_to_the_hit() {
    let extra = r#","web_link":"https://f.example/a""#;
    let hit: locate64_core::Hit = serde_json::from_str::<WireHit>(&wire(extra))
        .unwrap()
        .into();
    assert_eq!(hit.web_link(), Some("https://f.example/a"));
}

#[test]
fn hit_json_omits_web_link_when_none_and_includes_it_when_set() {
    let hit: locate64_core::Hit = serde_json::from_str::<WireHit>(&wire("")).unwrap().into();
    let v = serde_json::to_value(hit.json_view()).unwrap();
    assert!(v.get("web_link").is_none());
    let linked = hit.with_web_link(Some("https://f.example/a".to_string()));
    let v = serde_json::to_value(linked.json_view()).unwrap();
    assert_eq!(v["web_link"], "https://f.example/a");
    let back: locate64_core::Hit = serde_json::from_value::<WireHit>(v).unwrap().into();
    assert_eq!(back, linked);
}

#[test]
fn a_prefix_is_normalised_like_an_access_rule_path() {
    let r = WebLinkRule::new("/media/", "https://f.example", false).unwrap();
    assert_eq!(r.prefix(), "/media");
    // NFD input is stored as NFC and matches an NFC Index path
    let r = WebLinkRule::new("/me\u{301}dia", "https://f.example", false).unwrap();
    assert_eq!(r.prefix(), "/m\u{e9}dia");
    assert_eq!(
        web_link("/m\u{e9}dia/x", &[r]).as_deref(),
        Some("https://f.example/x")
    );
}

#[cfg(windows)]
#[test]
fn a_windows_native_prefix_becomes_the_published_form() {
    let r = WebLinkRule::new(r"\\nas\share\dir", "https://f.example", false).unwrap();
    assert_eq!(r.prefix(), "//nas/share/dir");
    let r = WebLinkRule::new("/c:/Media", "https://f.example", false).unwrap();
    assert_eq!(r.prefix(), "/C:/Media");
}

#[test]
fn the_matching_rule_is_the_one_web_link_uses() {
    use locate64_core::matching_web_link_rule;
    let rules = [
        admin("/media", "https://a.example"),
        admin("/media/tv", "https://b.example"),
        own("/media/tv", "https://c.example"),
        admin("/other", "https://d.example"),
    ];
    let (i, _) = matching_web_link_rule("/media/tv/x", &rules).unwrap();
    assert_eq!(i, 2);
    let (i, _) = matching_web_link_rule("/media/film", &rules).unwrap();
    assert_eq!(i, 0);
    assert!(matching_web_link_rule("/nowhere", &rules).is_none());
}

mod folder {
    use super::{admin, own, wire};
    use locate64_core::{EntryKind, WireHit, web_folder_link};

    #[test]
    fn a_file_gives_its_parent_a_folder_itself_a_symlink_its_parent() {
        let rules = [admin("/media", "https://f.example/m")];
        let want = |s: &str| Some(s.to_string());
        assert_eq!(
            web_folder_link("/media/a/b.txt", EntryKind::File, &rules),
            want("https://f.example/m/a/")
        );
        assert_eq!(
            web_folder_link("/media/a", EntryKind::Dir, &rules),
            want("https://f.example/m/a/")
        );
        assert_eq!(
            web_folder_link("/media/a", EntryKind::Link, &rules),
            want("https://f.example/m/")
        );
    }

    #[test]
    fn one_trailing_slash_never_doubled() {
        let rules = [admin("/media", "https://f.example/m/")];
        assert_eq!(
            web_folder_link("/media/x", EntryKind::File, &rules).as_deref(),
            Some("https://f.example/m/")
        );
        assert_eq!(
            web_folder_link("/media", EntryKind::Dir, &rules).as_deref(),
            Some("https://f.example/m/")
        );
    }

    #[test]
    fn a_hit_at_the_prefix_needs_a_rule_covering_its_folder() {
        let only = [admin("/media", "https://f.example/m")];
        assert_eq!(web_folder_link("/media", EntryKind::File, &only), None);
        let both = [
            admin("/", "https://root.example"),
            admin("/media", "https://f.example/m"),
        ];
        assert_eq!(
            web_folder_link("/media", EntryKind::File, &both).as_deref(),
            Some("https://root.example/")
        );
    }

    #[test]
    fn the_folder_of_the_root_is_the_root() {
        let rules = [admin("/", "https://root.example")];
        assert_eq!(
            web_folder_link("/", EntryKind::Dir, &rules).as_deref(),
            Some("https://root.example/")
        );
    }

    #[test]
    fn encoding_and_own_rules_follow_web_link() {
        let rules = [
            admin("/m", "https://a.example"),
            own("/m", "https://b.example"),
        ];
        assert_eq!(
            web_folder_link("/m/a b/c#.txt", EntryKind::File, &rules).as_deref(),
            Some("https://b.example/a%20b/")
        );
    }

    #[test]
    fn windows_forms() {
        let rules = [
            admin("/C:", "https://c.example"),
            admin("//host/share", "https://s.example"),
        ];
        assert_eq!(
            web_folder_link("/C:/x", EntryKind::File, &rules).as_deref(),
            Some("https://c.example/")
        );
        assert_eq!(
            web_folder_link("/C:/x/y", EntryKind::File, &rules).as_deref(),
            Some("https://c.example/x/")
        );
        assert_eq!(
            web_folder_link("//host/share/x", EntryKind::File, &rules).as_deref(),
            Some("https://s.example/")
        );
        assert_eq!(
            web_folder_link("//host/share/x/y", EntryKind::Dir, &rules).as_deref(),
            Some("https://s.example/x/y/")
        );
    }

    #[test]
    fn wire_hit_field() {
        let h: locate64_core::Hit = serde_json::from_str::<WireHit>(&wire("")).unwrap().into();
        assert_eq!(h.web_folder_link(), None);
        let v = serde_json::to_value(h.json_view()).unwrap();
        assert!(v.get("web_folder_link").is_none());
        let h = h.with_web_folder_link(Some("https://f.example/".to_string()));
        let v = serde_json::to_value(h.json_view()).unwrap();
        assert_eq!(v["web_folder_link"], "https://f.example/");
        let back: locate64_core::Hit = serde_json::from_value::<WireHit>(v).unwrap().into();
        assert_eq!(back, h);
    }
}
