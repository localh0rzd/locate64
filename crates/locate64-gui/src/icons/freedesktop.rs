//! The freedesktop icon backend: shared-mime-info maps an extension to a
//! MIME type, the icon theme specification maps the MIME type's icon name to
//! a PNG file. Directories and the theme name are injected through
//! [`FreedesktopIcons::new`], so tests never touch the process environment.
//!
//! Only PNG icons are used (no SVG rasteriser is linked into the GUI): a
//! theme that ships a type only as SVG gives no icon, and the bundled one is
//! shown. Blocking: every call reads files, call from a worker thread.

use super::{IconImage, TypeKey};
use crate::desktop_entry::Keyfile;
use crate::mime_db::MimeDb;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// A PNG bigger than this is not read.
const MAX_PNG_BYTES: u64 = 4 << 20;
/// An icon wider or taller than this is not decoded.
const MAX_SIDE: u32 = 1024;

pub struct FreedesktopIcons {
    /// `<dir>/icons` of each of these, most preferred first, plus `~/.icons`.
    icon_roots: Vec<PathBuf>,
    /// The configured icon theme, then (for the dark scheme) tried first
    /// `<theme>-dark`.
    theme: String,
    mime: MimeDb,
    /// MIME type to its generic icon name.
    generic: HashMap<String, String>,
    themes: Mutex<HashMap<String, Option<Theme>>>,
}

#[derive(Clone, Debug)]
struct Theme {
    /// `<root>/<name>` for every root that has the theme.
    bases: Vec<PathBuf>,
    inherits: Vec<String>,
    dirs: Vec<ThemeDir>,
}

#[derive(Clone, Debug)]
struct ThemeDir {
    path: String,
    size: u32,
    scale: u32,
    kind: DirKind,
    min: u32,
    max: u32,
    threshold: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DirKind {
    Fixed,
    Scalable,
    Threshold,
}

impl ThemeDir {
    /// How far this directory's icons are from `size` (icon theme spec).
    fn distance(&self, size: u32) -> u32 {
        let (dir, wanted) = (self.size * self.scale, size);
        match self.kind {
            DirKind::Fixed => dir.abs_diff(wanted),
            DirKind::Scalable => {
                let (min, max) = (self.min * self.scale, self.max * self.scale);
                if wanted < min {
                    min - wanted
                } else {
                    wanted.saturating_sub(max)
                }
            }
            DirKind::Threshold => {
                let (min, max) = (
                    (self.size - self.threshold) * self.scale,
                    (self.size + self.threshold) * self.scale,
                );
                if wanted < min {
                    min - wanted
                } else {
                    wanted.saturating_sub(max)
                }
            }
        }
    }
}

impl FreedesktopIcons {
    /// Reads the MIME database (`mime/globs2`, `mime/generic-icons`) under
    /// each of `data_dirs` (most preferred first). Icons are searched in
    /// `icon_roots`, for `theme` and what it inherits, then `hicolor`.
    pub fn new(data_dirs: &[PathBuf], icon_roots: Vec<PathBuf>, theme: &str) -> FreedesktopIcons {
        let mime_dirs: Vec<PathBuf> = data_dirs.iter().map(|d| d.join("mime")).collect();
        let mut generic = HashMap::new();
        // Least preferred first, so that a preferred file overwrites.
        for dir in mime_dirs.iter().rev() {
            read_pairs(&dir.join("generic-icons"), &mut generic);
        }
        FreedesktopIcons {
            icon_roots,
            theme: theme.to_string(),
            mime: MimeDb::load(&mime_dirs),
            generic,
            themes: Mutex::new(HashMap::new()),
        }
    }

    /// From the XDG variables and the user's configured icon theme (GTK
    /// settings, then GNOME's `gsettings`), with `Adwaita` as the last resort.
    pub fn from_env() -> FreedesktopIcons {
        let data_dirs = crate::xdg::data_dirs();
        let mut icon_roots: Vec<PathBuf> = crate::xdg::home()
            .iter()
            .map(|h| h.join(".icons"))
            .collect();
        icon_roots.extend(data_dirs.iter().map(|d| d.join("icons")));
        let theme = configured_theme(crate::xdg::config_home().as_deref())
            .unwrap_or_else(|| "Adwaita".into());
        FreedesktopIcons::new(&data_dirs, icon_roots, &theme)
    }

    /// The one instance of this process: the MIME database and the theme are
    /// read once, on first use, for every worker thread.
    pub fn shared() -> &'static FreedesktopIcons {
        static SHARED: std::sync::OnceLock<FreedesktopIcons> = std::sync::OnceLock::new();
        SHARED.get_or_init(FreedesktopIcons::from_env)
    }

    /// The icon theme in use (before inheritance).
    pub fn theme_name(&self) -> &str {
        &self.theme
    }

    /// Whether this machine has a MIME database and an icon theme with PNG
    /// icons to look in.
    pub fn is_available(&self) -> bool {
        !self.mime.is_empty()
            && self
                .lookup_icon(&["text-x-generic", "folder", "inode-directory"], 16, false)
                .is_some()
    }

    /// The MIME type of `key`.
    fn mime_of(&self, key: &TypeKey) -> Option<String> {
        match key {
            TypeKey::Folder => Some("inode/directory".into()),
            TypeKey::Extension(ext) => self.mime.mime_of_name(&format!("file.{ext}")),
            TypeKey::Plain => Some("application/octet-stream".into()),
        }
    }

    /// Icon names to try for `key`, best first: for the type, then its
    /// aliases' canonical name and parents, the generic icon and the
    /// `<media>-x-generic` one of each.
    fn names_for(&self, key: &TypeKey) -> Vec<String> {
        let mut names = Vec::new();
        if let Some(mime) = self.mime_of(key) {
            for mime in self.mime.chain(&mime) {
                names.push(mime.replace('/', "-"));
                if let Some(generic) = self.generic.get(&mime) {
                    names.push(generic.clone());
                }
                if let Some((media, _)) = mime.split_once('/') {
                    names.push(format!("{media}-x-generic"));
                }
            }
        }
        match key {
            TypeKey::Folder => names.push("folder".into()),
            _ => names.push("text-x-generic".into()),
        }
        names
    }

    /// The theme names to search: with the dark scheme, a `<theme>-dark`
    /// sibling first when installed.
    fn theme_chain(&self, dark: bool) -> Vec<String> {
        let mut chain = Vec::new();
        if dark && !self.theme.ends_with("-dark") {
            let dark_name = format!("{}-dark", self.theme);
            if self.load_theme(&dark_name).is_some() {
                chain.push(dark_name);
            }
        }
        chain.push(self.theme.clone());
        // Inherited themes, then hicolor.
        let mut i = 0;
        let mut seen: HashSet<String> = chain.iter().cloned().collect();
        while i < chain.len() {
            if let Some(theme) = self.load_theme(&chain[i]) {
                for parent in theme.inherits {
                    if seen.insert(parent.clone()) {
                        chain.push(parent);
                    }
                }
            }
            i += 1;
        }
        if seen.insert("hicolor".into()) {
            chain.push("hicolor".into());
        }
        chain
    }

    fn load_theme(&self, name: &str) -> Option<Theme> {
        let mut themes = self.themes.lock().unwrap_or_else(|e| e.into_inner());
        themes
            .entry(name.to_string())
            .or_insert_with(|| read_theme(&self.icon_roots, name))
            .clone()
    }

    /// The best PNG for `names` (best name first), the way GTK looks: each
    /// theme of the chain is searched for every name before the next theme,
    /// so that `hicolor`'s specific name does not beat the theme's own generic one.
    fn lookup_icon(&self, names: &[impl AsRef<str>], size: u32, dark: bool) -> Option<PathBuf> {
        let chain = self.theme_chain(dark);
        for theme_name in &chain {
            let Some(theme) = self.load_theme(theme_name) else {
                continue;
            };
            for name in names {
                if let Some(path) = best_in_theme(&theme, name.as_ref(), size) {
                    return Some(path);
                }
            }
        }
        None
    }

    fn decode_named(&self, names: &[impl AsRef<str>], size: u32, dark: bool) -> Option<IconImage> {
        decode_png(&self.lookup_icon(names, size, dark)?)
    }
}

impl FreedesktopIcons {
    pub fn type_icon(&self, key: &TypeKey, size: u32, dark: bool) -> Option<IconImage> {
        self.decode_named(&self.names_for(key), size, dark)
    }

    /// `.desktop` files show the icon they name; other files have none.
    pub fn file_icon(&self, path: &Path, size: u32, dark: bool) -> Option<IconImage> {
        let ext = path.extension()?.to_str()?;
        if !ext.eq_ignore_ascii_case("desktop") {
            return None;
        }
        let meta = std::fs::metadata(path).ok()?;
        if meta.len() > 1 << 20 {
            return None;
        }
        let entry = Keyfile::parse(&std::fs::read_to_string(path).ok()?);
        let icon = entry.get("Desktop Entry", "Icon")?;
        if icon.starts_with('/') {
            return decode_png(Path::new(icon));
        }
        // `Icon=foo.png` is allowed by old files: the theme lookup wants `foo`.
        let name = [".png", ".svg", ".xpm"]
            .iter()
            .find_map(|e| icon.strip_suffix(e))
            .unwrap_or(icon);
        self.decode_named(&[name], size, dark)
    }
}

fn configured_theme(config_home: Option<&Path>) -> Option<String> {
    for dir in ["gtk-3.0", "gtk-4.0"] {
        let text = config_home
            .and_then(|c| std::fs::read_to_string(c.join(dir).join("settings.ini")).ok());
        if let Some(text) = text {
            let file = Keyfile::parse(&text);
            if let Some(name) = file
                .get("Settings", "gtk-icon-theme-name")
                .filter(|n| !n.is_empty())
            {
                return Some(name.to_string());
            }
        }
    }
    gsettings_icon_theme()
}

/// GNOME's `icon-theme` setting; gives up after a couple of seconds (a
/// missing session bus can make `gsettings` hang).
fn gsettings_icon_theme() -> Option<String> {
    let mut child = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "icon-theme"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        match child.try_wait().ok()? {
            Some(_) => break,
            None if std::time::Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            None => std::thread::sleep(std::time::Duration::from_millis(20)),
        }
    }
    let out = child.wait_with_output().ok()?;
    let name = String::from_utf8(out.stdout).ok()?;
    let name = name.trim().trim_matches('\'');
    (out.status.success() && !name.is_empty()).then(|| name.to_string())
}

fn read_pairs(file: &Path, into: &mut HashMap<String, String>) {
    let Ok(text) = std::fs::read_to_string(file) else {
        return;
    };
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        if let Some((mime, icon)) = line.split_once(':') {
            into.insert(mime.to_string(), icon.to_string());
        }
    }
}

fn read_theme(roots: &[PathBuf], name: &str) -> Option<Theme> {
    if name.contains('/') || name.is_empty() {
        return None;
    }
    let bases: Vec<PathBuf> = roots
        .iter()
        .map(|r| r.join(name))
        .filter(|b| b.is_dir())
        .collect();
    let index = bases
        .iter()
        .find_map(|b| std::fs::read_to_string(b.join("index.theme")).ok());
    let file = index.as_deref().map(Keyfile::parse).unwrap_or_default();
    // index.theme lists are comma-separated (unlike desktop files').
    let list = |group: &str, key: &str| -> Vec<String> {
        file.get(group, key)
            .map(|v| {
                v.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    let number = |dir: &str, key: &str| file.get(dir, key).and_then(|v| v.parse::<u32>().ok());
    let dirs: Vec<ThemeDir> = list("Icon Theme", "Directories")
        .into_iter()
        .chain(list("Icon Theme", "ScaledDirectories"))
        .filter_map(|dir| {
            let dir = dir.as_str();
            let size = number(dir, "Size")?;
            let kind = match file.get(dir, "Type") {
                Some("Fixed") => DirKind::Fixed,
                Some("Scalable") => DirKind::Scalable,
                _ => DirKind::Threshold,
            };
            Some(ThemeDir {
                path: dir.to_string(),
                size,
                scale: number(dir, "Scale").unwrap_or(1).max(1),
                kind,
                min: number(dir, "MinSize").unwrap_or(size),
                max: number(dir, "MaxSize").unwrap_or(size),
                threshold: number(dir, "Threshold").unwrap_or(2).min(size),
            })
        })
        .collect();
    if bases.is_empty() {
        return None;
    }
    Some(Theme {
        inherits: list("Icon Theme", "Inherits"),
        bases,
        dirs,
    })
}

fn best_in_theme(theme: &Theme, name: &str, size: u32) -> Option<PathBuf> {
    let mut best: Option<(u32, PathBuf)> = None;
    for dir in &theme.dirs {
        let distance = dir.distance(size);
        if best.as_ref().is_some_and(|(d, _)| *d <= distance) {
            continue;
        }
        for base in &theme.bases {
            let file = base.join(&dir.path).join(format!("{name}.png"));
            if file.is_file() {
                best = Some((distance, file));
                break;
            }
        }
    }
    best.map(|(_, p)| p)
}

fn decode_png(path: &Path) -> Option<IconImage> {
    if std::fs::metadata(path).ok()?.len() > MAX_PNG_BYTES {
        return None;
    }
    let mut decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).ok()?));
    decoder.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    if info.width > MAX_SIDE || info.height > MAX_SIDE {
        return None;
    }
    let mut buf = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut buf).ok()?;
    buf.truncate(frame.buffer_size());
    let rgba = match frame.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buf
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|g| [*g, *g, *g, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    Some(IconImage {
        width: frame.width,
        height: frame.height,
        rgba,
    })
}
