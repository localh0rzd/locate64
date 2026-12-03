//! The icon cache and lookup policy, driven through a fake platform backend,
//! and a smoke test of the real freedesktop backend.

use locate64_gui::desktop::{DesktopPlatform, PlatformError};
use locate64_gui::icons::{IconImage, IconRequest, IconService, IconTarget, TypeKey};
#[cfg(target_os = "linux")]
use std::path::Path;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn image(tag: u8) -> IconImage {
    IconImage {
        width: 1,
        height: 1,
        rgba: vec![tag, 0, 0, 255],
    }
}

/// Records every call; `fail` makes every lookup find nothing.
#[derive(Default)]
struct Fake {
    calls: Mutex<Vec<String>>,
    fail: bool,
    per_file: bool,
}

impl Fake {
    /// The calls the tests made; the sentinels of [`flush`] are left out.
    fn calls(&self) -> Vec<String> {
        let calls = self.calls.lock().unwrap();
        calls.iter().filter(|c| !is_sentinel(c)).cloned().collect()
    }
}

/// The lookups [`flush`] makes: a type `sentinelN` and a file `sentinelN.l64sentinel`
/// (a per-file extension no other test uses).
fn is_sentinel(call: &str) -> bool {
    call.contains("sentinel")
}

struct Shared(Arc<Fake>);

impl DesktopPlatform for Shared {
    fn per_file_icon_extensions() -> &'static [&'static str] {
        &["exe", "ico", "lnk", "desktop", "app", "l64sentinel"]
    }
    fn open(&self, _: &[PathBuf]) -> Result<(), PlatformError> {
        Ok(())
    }
    fn reveal(&self, _: &[PathBuf]) -> Result<(), PlatformError> {
        Ok(())
    }
    fn copy_paths(&self, _: &str) -> Result<(), PlatformError> {
        Ok(())
    }
    fn icon_for(&self, target: IconTarget<'_>, size: u32, dark: bool) -> Option<IconImage> {
        let mut calls = self.0.calls.lock().unwrap();
        match target {
            IconTarget::Type(key) => {
                let call = format!("type {key:?} {size} dark={dark}");
                let sentinel = is_sentinel(&call);
                calls.push(call);
                (sentinel || !self.0.fail).then(|| image(if sentinel { 9 } else { 1 }))
            }
            IconTarget::File(path) => {
                let call = format!("file {} {size}", path.display());
                let sentinel = is_sentinel(&call);
                calls.push(call);
                (sentinel || (!self.0.fail && self.0.per_file))
                    .then(|| image(if sentinel { 8 } else { 2 }))
            }
        }
    }
}

fn service(fake: &Arc<Fake>) -> (IconService, Receiver<()>) {
    let (tx, rx) = channel();
    let tx = Mutex::new(tx);
    let service = IconService::new(
        {
            let fake = fake.clone();
            move || Shared(fake.clone())
        },
        move || {
            let _ = tx.lock().unwrap().send(());
        },
    );
    (service, rx)
}

/// Returns once every lookup queued before it has finished, on both worker
/// threads: it queues a lookup of each kind that always succeeds and waits for
/// the `ready` wake-ups until both have. Jobs of a worker run in order.
fn flush(service: &IconService, ready: &Receiver<()>) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    // Removed when this returns, or unwinds.
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(format!("sentinel{n}.l64sentinel"));
    std::fs::write(&file, b"x").unwrap();
    let by_type = IconRequest::server(&format!("s.sentinel{n}"), false);
    let by_file = IconRequest::local(&format!("sentinel{n}.l64sentinel"), false, file, 1);
    // (The file's own icon is 8; its type's, shown meanwhile, is 9.)
    let done = |request: &IconRequest, tag: u8| {
        service
            .lookup(request, 16)
            .is_some_and(|icon| icon.rgba[0] == tag)
    };
    while !(done(&by_type, 9) & done(&by_file, 8)) {
        ready
            .recv_timeout(Duration::from_secs(10))
            .expect("the icon workers finished nothing");
    }
}

/// Looks up and waits until the lookup has settled: the icon, or `None` when
/// it failed.
fn wait_for(
    service: &IconService,
    ready: &Receiver<()>,
    request: &IconRequest,
    size: u32,
) -> Option<Arc<IconImage>> {
    if let Some(icon) = service.lookup(request, size) {
        return Some(icon);
    }
    flush(service, ready);
    service.lookup(request, size)
}

fn tmp_file(dir: &tempfile::TempDir, name: &str) -> PathBuf {
    let p = dir.path().join(name);
    std::fs::write(&p, b"x").unwrap();
    p
}

#[test]
fn many_rows_of_one_type_make_one_lookup() {
    let fake = Arc::new(Fake::default());
    let (service, ready) = service(&fake);
    // The first call shows the bundled icon: the lookup runs off this thread.
    assert!(
        service
            .lookup(&IconRequest::server("a0.txt", false), 16)
            .is_none()
    );
    let first = wait_for(&service, &ready, &IconRequest::server("a0.txt", false), 16);
    assert!(first.is_some());
    for i in 0..1000 {
        let name = format!("file{i}.TXT");
        assert!(
            service
                .lookup(&IconRequest::server(&name, false), 16)
                .is_some()
        );
    }
    assert_eq!(fake.calls(), vec!["type Extension(\"txt\") 16 dark=false"]);
}

#[test]
fn type_and_size_are_separate_keys() {
    let fake = Arc::new(Fake::default());
    let (service, ready) = service(&fake);
    wait_for(&service, &ready, &IconRequest::server("a.txt", false), 16);
    wait_for(&service, &ready, &IconRequest::server("a.txt", false), 48);
    wait_for(&service, &ready, &IconRequest::server("a.png", false), 16);
    wait_for(&service, &ready, &IconRequest::server("dir", true), 16);
    wait_for(&service, &ready, &IconRequest::server("README", false), 16);
    assert_eq!(fake.calls().len(), 5);
}

#[test]
fn server_hits_never_look_up_per_file_icons() {
    let fake = Arc::new(Fake {
        per_file: true,
        ..Fake::default()
    });
    let (service, ready) = service(&fake);
    for name in ["setup.exe", "icon.ico", "a.lnk", "app.desktop", "Foo.app"] {
        wait_for(&service, &ready, &IconRequest::server(name, false), 16);
    }
    assert!(fake.calls().iter().all(|c| c.starts_with("type ")));
}

#[test]
fn local_existing_executable_gets_its_own_icon_keyed_by_path_and_mtime() {
    let dir = tempfile::tempdir().unwrap();
    let path = tmp_file(&dir, "setup.exe");
    let fake = Arc::new(Fake {
        per_file: true,
        ..Fake::default()
    });
    let (service, ready) = service(&fake);
    let request = IconRequest::local("setup.exe", false, path.clone(), 100);
    let icon = loop_until_file_icon(&service, &ready, &request);
    assert_eq!(icon.rgba[0], 2);
    // Same (path, mtime): no second lookup.
    for _ in 0..10 {
        service.lookup(&request, 16);
    }
    let file_calls = |f: &Fake| f.calls().iter().filter(|c| c.starts_with("file")).count();
    assert_eq!(file_calls(&fake), 1);
    // A changed mtime is a new key.
    let newer = IconRequest::local("setup.exe", false, path, 200);
    loop_until_file_icon(&service, &ready, &newer);
    assert_eq!(file_calls(&fake), 2);
}

fn loop_until_file_icon(
    service: &IconService,
    ready: &Receiver<()>,
    request: &IconRequest,
) -> Arc<IconImage> {
    for _ in 0..50 {
        if let Some(icon) = service.lookup(request, 16).filter(|i| i.rgba[0] == 2) {
            return icon;
        }
        let _ = ready.recv_timeout(Duration::from_millis(200));
    }
    panic!("no per-file icon arrived");
}

#[test]
fn a_missing_local_file_gets_the_type_icon_without_a_per_file_lookup() {
    let fake = Arc::new(Fake {
        per_file: true,
        ..Fake::default()
    });
    let (service, ready) = service(&fake);
    let request = IconRequest::local("gone.exe", false, PathBuf::from("/no/such/gone.exe"), 1);
    let icon = wait_for(&service, &ready, &request, 16).unwrap();
    assert_eq!(icon.rgba[0], 1);
    // Let a possible per-file job finish before looking at the calls.
    flush(&service, &ready);
    assert!(fake.calls().iter().all(|c| c.starts_with("type ")));
}

#[test]
fn a_failed_lookup_shows_the_bundled_icon_and_is_not_retried() {
    let fake = Arc::new(Fake {
        fail: true,
        ..Fake::default()
    });
    let (service, ready) = service(&fake);
    let request = IconRequest::server("a.txt", false);
    assert!(wait_for(&service, &ready, &request, 16).is_none());
    for _ in 0..20 {
        assert!(service.lookup(&request, 16).is_none());
    }
    flush(&service, &ready);
    assert_eq!(fake.calls().len(), 1);
}

#[test]
fn a_failed_per_file_lookup_falls_back_to_the_type_icon() {
    let dir = tempfile::tempdir().unwrap();
    let path = tmp_file(&dir, "a.desktop");
    let fake = Arc::new(Fake::default()); // file_icon finds nothing
    let (service, ready) = service(&fake);
    let request = IconRequest::local("a.desktop", false, path, 5);
    let icon = wait_for(&service, &ready, &request, 16).unwrap();
    assert_eq!(icon.rgba[0], 1);
}

#[test]
fn a_theme_change_looks_icons_up_again_for_the_new_scheme() {
    let fake = Arc::new(Fake::default());
    let (service, ready) = service(&fake);
    let request = IconRequest::server("a.txt", false);
    wait_for(&service, &ready, &request, 16);
    service.set_dark(true);
    assert!(service.lookup(&request, 16).is_none());
    wait_for(&service, &ready, &request, 16);
    let calls = fake.calls();
    assert_eq!(calls.len(), 2);
    assert!(calls[1].ends_with("dark=true"));
}

#[cfg(target_os = "linux")]
#[test]
fn freedesktop_returns_icons_for_txt_png_and_a_folder() {
    use locate64_gui::icons::freedesktop::FreedesktopIcons;
    let fd = FreedesktopIcons::from_env();
    let has_mime = Path::new("/usr/share/mime/globs2").exists();
    // Only a machine whose configured theme really ships PNG type icons must work.
    let has_png_theme = ["/usr/share/icons", "/usr/local/share/icons"]
        .iter()
        .any(|root| has_type_png(&Path::new(root).join(fd.theme_name()), 4));
    if !fd.is_available() {
        // A machine that has both must work: only a bare one may skip.
        assert!(
            !(has_mime && has_png_theme),
            "the MIME database and a PNG icon theme exist but the backend finds no icons"
        );
        eprintln!("SKIPPED: no shared-mime-info database or icon theme on this machine");
        return;
    }
    for key in [
        TypeKey::Extension("txt".into()),
        TypeKey::Extension("png".into()),
        TypeKey::Folder,
    ] {
        let icon = fd
            .type_icon(&key, 16, false)
            .unwrap_or_else(|| panic!("no icon for {key:?}"));
        assert!(icon.width > 0 && icon.height > 0);
        assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize);
    }
}

/// Nothing on disk is touched: type icons come from the registry's file
/// associations, not from a file.
#[cfg(windows)]
#[test]
fn windows_shell_returns_icons_for_txt_png_and_a_folder() {
    use locate64_gui::desktop::WindowsPlatform;
    let platform = WindowsPlatform;
    for key in [
        TypeKey::Extension("txt".into()),
        TypeKey::Extension("png".into()),
        TypeKey::Folder,
        TypeKey::Plain,
    ] {
        for size in [16, 32, 48, 256] {
            let icon = platform
                .icon_for(IconTarget::Type(&key), size, false)
                .unwrap_or_else(|| panic!("no icon for {key:?} at {size}"));
            assert!(icon.width > 0 && icon.height > 0);
            assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize);
            assert!(icon.rgba.chunks(4).any(|p| p[3] > 0), "{key:?} is blank");
            // The nearest shell size; a type without a 256 px image gives its
            // 48 px one, not a small icon in the corner of a big canvas.
            let expected = if size == 256 {
                48..=256
            } else {
                size / 2..=size * 2
            };
            assert!(expected.contains(&icon.width), "{key:?} {size}");
        }
    }
}

#[cfg(windows)]
#[test]
fn windows_folder_and_plain_file_icons_differ() {
    use locate64_gui::desktop::WindowsPlatform;
    let get = |key: &TypeKey| {
        WindowsPlatform
            .icon_for(IconTarget::Type(key), 32, false)
            .unwrap()
    };
    assert_ne!(get(&TypeKey::Folder).rgba, get(&TypeKey::Plain).rgba);
    let long = TypeKey::Extension("a".repeat(201));
    assert!(
        WindowsPlatform
            .icon_for(IconTarget::Type(&long), 32, false)
            .is_none()
    );
}

#[cfg(windows)]
#[test]
fn windows_per_file_icons_are_for_exe_ico_and_lnk_only() {
    use locate64_gui::desktop::WindowsPlatform;
    assert_eq!(
        WindowsPlatform::per_file_icon_extensions(),
        &["exe", "ico", "lnk"]
    );
}

#[cfg(windows)]
#[test]
fn windows_shell_returns_the_icon_of_an_existing_file() {
    use locate64_gui::desktop::WindowsPlatform;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    std::fs::write(&file, "x").unwrap();
    let icon = WindowsPlatform
        .icon_for(IconTarget::File(&file), 16, false)
        .expect("icon of a file");
    assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize);
    assert!(
        WindowsPlatform
            .icon_for(IconTarget::File(&dir.path().join("nope.exe")), 16, false)
            .is_none()
    );
}

#[cfg(target_os = "linux")]
fn icons_parent(data: &Path) -> PathBuf {
    data.join("icons/Parent")
}

#[cfg(target_os = "linux")]
fn write_png(path: &Path, rgba: [u8; 4]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let file = std::fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(file, 1, 1);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&rgba)
        .unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn freedesktop_maps_extension_to_mime_to_theme_icon_and_prefers_dark_theme() {
    use locate64_gui::icons::freedesktop::FreedesktopIcons;
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("share");
    std::fs::create_dir_all(data.join("mime")).unwrap();
    std::fs::write(data.join("mime/globs2"), "# x\n50:text/plain:*.txt\n").unwrap();
    std::fs::write(
        data.join("mime/generic-icons"),
        "text/plain:text-x-generic\n",
    )
    .unwrap();
    // index.theme lists are comma-separated; the second directory is unused
    // by the icons below but must not hide the first.
    let index = "[Icon Theme]\nDirectories=16x16/apps,16x16/mimetypes\nInherits=Parent,hicolor\n\n[16x16/apps]\nSize=16\nType=Fixed\n\n[16x16/mimetypes]\nSize=16\nType=Fixed\n";
    std::fs::create_dir_all(icons_parent(&data)).unwrap();
    std::fs::write(
        icons_parent(&data).join("index.theme"),
        "[Icon Theme]\nDirectories=16x16/places\n\n[16x16/places]\nSize=16\nType=Fixed\n",
    )
    .unwrap();
    write_png(
        &icons_parent(&data).join("16x16/places/folder.png"),
        [40, 0, 0, 255],
    );
    let icons = data.join("icons");
    for theme in ["T", "T-dark"] {
        std::fs::create_dir_all(icons.join(theme)).unwrap();
        std::fs::write(icons.join(theme).join("index.theme"), index).unwrap();
    }
    write_png(
        &icons.join("T/16x16/mimetypes/text-plain.png"),
        [10, 0, 0, 255],
    );
    write_png(
        &icons.join("T-dark/16x16/mimetypes/text-plain.png"),
        [20, 0, 0, 255],
    );
    write_png(
        &icons.join("T/16x16/mimetypes/text-x-generic.png"),
        [30, 0, 0, 255],
    );

    let fd = FreedesktopIcons::new(&[data], vec![icons], "T");
    assert!(fd.is_available());
    let txt = TypeKey::Extension("txt".into());
    assert_eq!(fd.type_icon(&txt, 16, false).unwrap().rgba, [10, 0, 0, 255]);
    assert_eq!(fd.type_icon(&txt, 16, true).unwrap().rgba, [20, 0, 0, 255]);
    // An unknown extension falls back to the generic file icon.
    let unknown = TypeKey::Extension("zzz".into());
    assert_eq!(
        fd.type_icon(&unknown, 16, false).unwrap().rgba,
        [30, 0, 0, 255]
    );
    // The folder icon comes from the inherited theme.
    assert_eq!(
        fd.type_icon(&TypeKey::Folder, 16, false).unwrap().rgba,
        [40, 0, 0, 255]
    );
}

#[test]
fn a_folder_named_like_an_executable_is_a_folder() {
    for name in ["Foo.app", "x.desktop", "y.exe", "z.lnk"] {
        let dir = IconRequest::local(name, true, PathBuf::from("/x").join(name), 1);
        let want = if cfg!(target_os = "macos") && name.ends_with(".app") {
            TypeKey::Extension("app".into())
        } else {
            TypeKey::Folder
        };
        assert_eq!(dir.type_key(), want, "{name}");
    }
}

#[test]
fn a_folder_named_like_an_executable_gets_no_per_file_lookup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("y.exe");
    std::fs::create_dir(&path).unwrap();
    let fake = Arc::new(Fake {
        per_file: true,
        ..Fake::default()
    });
    let (service, ready) = service(&fake);
    wait_for(
        &service,
        &ready,
        &IconRequest::local("y.exe", true, path, 1),
        16,
    );
    flush(&service, &ready);
    assert!(fake.calls().iter().all(|c| c.starts_with("type Folder")));
}

#[cfg(target_os = "linux")]
fn has_type_png(dir: &Path, depth: u32) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|e| {
        let p = e.path();
        if p.is_dir() {
            depth > 0 && has_type_png(&p, depth - 1)
        } else {
            matches!(
                p.file_name().and_then(|n| n.to_str()),
                Some("text-x-generic.png" | "text-plain.png" | "folder.png")
            )
        }
    })
}

#[test]
fn the_cache_stays_bounded_with_many_failing_per_file_keys() {
    let fake = Arc::new(Fake::default());
    let (service, _ready) = service(&fake);
    for i in 0..10_000 {
        let name = format!("f{i}.exe");
        let request = IconRequest::local(&name, false, PathBuf::from("/no/such").join(&name), i);
        service.lookup(&request, 16);
        assert!(service.cached_entries() <= 4096, "grew at {i}");
    }
    assert!(service.cached_entries() > 0);
}

#[test]
fn only_the_platforms_per_file_extensions_queue_a_per_file_lookup() {
    struct Only;
    impl DesktopPlatform for Only {
        fn per_file_icon_extensions() -> &'static [&'static str] {
            &["desktop"]
        }
        fn open(&self, _: &[PathBuf]) -> Result<(), PlatformError> {
            Ok(())
        }
        fn reveal(&self, _: &[PathBuf]) -> Result<(), PlatformError> {
            Ok(())
        }
        fn copy_paths(&self, _: &str) -> Result<(), PlatformError> {
            Ok(())
        }
    }
    let service = IconService::new(|| Only, || {});
    let exe = IconRequest::local("a.exe", false, PathBuf::from("/x/a.exe"), 1);
    let desktop = IconRequest::local("a.desktop", false, PathBuf::from("/x/a.desktop"), 1);
    service.lookup(&exe, 16);
    service.lookup(&desktop, 16);
    // a.exe: its type slot only; a.desktop: type slot and file slot.
    assert_eq!(service.cached_entries(), 3);
}

#[cfg(target_os = "linux")]
#[test]
fn a_themes_own_generic_icon_beats_a_hicolor_specific_one_and_desktop_icon_with_extension_resolves()
{
    use locate64_gui::icons::freedesktop::FreedesktopIcons;
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("share");
    std::fs::create_dir_all(data.join("mime")).unwrap();
    std::fs::write(data.join("mime/globs2"), "50:text/plain:*.txt\n").unwrap();
    std::fs::write(
        data.join("mime/generic-icons"),
        "text/plain:text-x-generic\n",
    )
    .unwrap();
    let icons = data.join("icons");
    let index =
        "[Icon Theme]\nDirectories=16x16/mimetypes\n\n[16x16/mimetypes]\nSize=16\nType=Fixed\n";
    for theme in ["T", "hicolor"] {
        std::fs::create_dir_all(icons.join(theme)).unwrap();
        std::fs::write(icons.join(theme).join("index.theme"), index).unwrap();
    }
    // T has only the generic icon; hicolor has the specific name.
    write_png(
        &icons.join("T/16x16/mimetypes/text-x-generic.png"),
        [1, 0, 0, 255],
    );
    write_png(
        &icons.join("hicolor/16x16/mimetypes/text-plain.png"),
        [2, 0, 0, 255],
    );
    write_png(&icons.join("T/16x16/mimetypes/myapp.png"), [3, 0, 0, 255]);
    let fd = FreedesktopIcons::new(std::slice::from_ref(&data), vec![icons], "T");
    let txt = TypeKey::Extension("txt".into());
    assert_eq!(fd.type_icon(&txt, 16, false).unwrap().rgba, [1, 0, 0, 255]);

    // `Icon=myapp.png` names the theme icon `myapp`.
    let entry = data.join("a.desktop");
    std::fs::write(&entry, "[Desktop Entry]\nIcon=myapp.png\n").unwrap();
    assert_eq!(
        fd.file_icon(&entry, 16, false).unwrap().rgba,
        [3, 0, 0, 255]
    );
}
