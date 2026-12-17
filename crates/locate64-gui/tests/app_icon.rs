//! The app icon (native-ui-overhaul/15): every Slint window sets one, the
//! Linux app id is the `.desktop` file's, the generated files are all there,
//! and the Windows resource that embeds the `.ico` is well formed.

use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The `Window`s and `Dialog`s a `.slint` file declares, as `(name, body up to the next top-level item)`.
fn windows(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for chunk in text.split("\nexport component ").skip(1) {
        let head = chunk.split_once(" {").map_or("", |(h, _)| h);
        if let Some((name, _)) = head
            .split_once(" inherits Window")
            .or_else(|| head.split_once(" inherits Dialog"))
        {
            out.push((name.trim().to_string(), chunk.to_string()));
        }
    }
    out
}

#[test]
fn every_window_sets_the_app_icon() {
    let mut seen = 0;
    for file in ["main.slint", "settings.slint"] {
        let text =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("ui").join(file))
                .unwrap();
        for (name, body) in windows(&text) {
            seen += 1;
            assert!(
                body.contains("icon: @image-url(\"../../../packaging/linux/locate64.svg\");"),
                "{name} sets no icon"
            );
        }
    }
    assert!(seen >= 9, "found only {seen} windows");
}

#[test]
fn the_app_id_is_the_desktop_files_name_and_wm_class() {
    let desktop =
        std::fs::read_to_string(repo().join("packaging/linux/locate64-gui.desktop")).unwrap();
    let wm_class = desktop
        .lines()
        .find_map(|l| l.strip_prefix("StartupWMClass="))
        .unwrap();
    assert_eq!(locate64_gui::app_icon::APP_ID, wm_class);
    assert!(
        repo()
            .join(format!(
                "packaging/linux/{}.desktop",
                locate64_gui::app_icon::APP_ID
            ))
            .exists()
    );
}

#[test]
fn the_generated_icon_files_exist_in_every_size() {
    let dir = repo().join("packaging/icons");
    let ico = std::fs::read(dir.join("locate64.ico")).unwrap();
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let sizes: Vec<u32> = (0..count)
        .map(|i| ico[6 + 16 * i] as u32)
        .map(|w| if w == 0 { 256 } else { w })
        .collect();
    assert_eq!(sizes, [16, 32, 48, 64, 128, 256]);
    for size in sizes {
        let png = std::fs::read(dir.join(format!("locate64-{size}.png"))).unwrap();
        assert_eq!(&png[1..4], b"PNG");
        assert_eq!(png[25], 6, "{size}px is not RGBA");
    }
    assert!(repo().join("web/public/favicon.svg").exists());
}

#[test]
fn the_web_favicon_is_the_same_picture() {
    let svg = std::fs::read(repo().join("packaging/linux/locate64.svg")).unwrap();
    assert_eq!(
        std::fs::read(repo().join("web/public/favicon.svg")).unwrap(),
        svg
    );
}

#[test]
fn the_installer_uses_the_icon() {
    let nsi = std::fs::read_to_string(repo().join("packaging/windows/locate64.nsi")).unwrap();
    assert!(nsi.contains("!define MUI_ICON \"${__FILEDIR__}/../icons/locate64.ico\""));
}

#[path = "../build_res.rs"]
mod build_res;

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(b[at..at + 2].try_into().unwrap())
}
fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

/// The resources of a `.res` file as `(type, name, data)`, the empty first entry skipped.
fn resources(res: &[u8]) -> Vec<(u16, u16, Vec<u8>)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < res.len() {
        let (size, header) = (u32_at(res, at) as usize, u32_at(res, at + 4) as usize);
        assert_eq!(at % 4, 0);
        assert_eq!(
            (u16_at(res, at + 8), u16_at(res, at + 12)),
            (0xFFFF, 0xFFFF),
            "numeric type and name"
        );
        let (kind, name) = (u16_at(res, at + 10), u16_at(res, at + 14));
        if size > 0 {
            out.push((kind, name, res[at + header..at + header + size].to_vec()));
        } else {
            assert_eq!(
                (header, kind, name),
                (32, 0, 0),
                "the first entry is the empty one"
            );
        }
        at += (header + size).div_ceil(4) * 4;
    }
    out
}

#[test]
fn the_windows_resource_carries_the_icons_and_a_group_naming_them() {
    let ico = std::fs::read(repo().join("packaging/icons/locate64.ico")).unwrap();
    let res = build_res::icon_resource(&ico);
    let all = resources(&res);
    let icons: Vec<_> = all.iter().filter(|r| r.0 == 3).collect(); // RT_ICON
    let groups: Vec<_> = all.iter().filter(|r| r.0 == 14).collect(); // RT_GROUP_ICON
    assert_eq!(icons.len(), 6);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].1, 1, "the lowest group id is the .exe's icon");
    let group = &groups[0].2;
    assert_eq!(
        (u16_at(group, 0), u16_at(group, 2), u16_at(group, 4)),
        (0, 1, 6)
    );
    // each group entry (14 bytes) names an RT_ICON of exactly the stated size
    for i in 0..6 {
        let entry = &group[6 + 14 * i..6 + 14 * (i + 1)];
        let (bytes, id) = (u32_at(entry, 8) as usize, u16_at(entry, 12));
        let icon = icons.iter().find(|r| r.1 == id).expect("icon id");
        assert_eq!(icon.2.len(), bytes);
        assert_eq!(&icon.2[1..4], b"PNG");
    }
}

#[test]
fn the_flatpak_files_name_the_flatpak_id_and_handle_the_protocol() {
    const ID: &str = "io.github.localh0rzd.locate64";
    let dir = repo().join("packaging/linux/flatpak");
    let desktop = std::fs::read_to_string(dir.join(format!("{ID}.desktop"))).unwrap();
    for line in [
        "Exec=locate64-gui %u",
        &format!("Icon={ID}"),
        "MimeType=x-scheme-handler/locate64;",
        &format!("StartupWMClass={ID}"),
    ] {
        assert!(desktop.lines().any(|l| l == line), "missing {line}");
    }
    let metainfo = std::fs::read_to_string(dir.join(format!("{ID}.metainfo.xml"))).unwrap();
    assert!(metainfo.contains(&format!("<id>{ID}</id>")));
    assert!(metainfo.contains(&format!(
        "<launchable type=\"desktop-id\">{ID}.desktop</launchable>"
    )));
}

#[test]
fn the_app_id_is_the_flatpak_id_under_flatpak_and_the_desktop_files_otherwise() {
    use locate64_gui::app_icon::{APP_ID, app_id_for};
    assert_eq!(app_id_for(None), APP_ID);
    assert_eq!(
        app_id_for(Some("io.github.localh0rzd.locate64".into())),
        "io.github.localh0rzd.locate64"
    );
}
