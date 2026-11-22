//! Linux Open with: the applications `mimeapps.list`, `mimeinfo.cache` and the
//! `.desktop` files register for a MIME type (the freedesktop MIME
//! applications and desktop entry specs), the shared-mime-info database that
//! names the type and its parents, and launching an application with files.

use super::linux::{file_uri, io_error};
use super::{Handler, PlatformError};
use crate::desktop_entry::{Keyfile, Piece, resolve_program, try_exec_ok};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;

/// Where the registrations live, in priority order.
#[derive(Clone, Debug, Default)]
pub struct Dirs {
    /// `mimeapps.list` files (and the legacy `defaults.list`), highest
    /// priority first.
    pub mimeapps: Vec<PathBuf>,
    /// `applications` directories, highest priority first.
    pub applications: Vec<PathBuf>,
    /// shared-mime-info `mime` directories (`globs2`, `subclasses`, `aliases`).
    pub mime: Vec<PathBuf>,
    /// Where a `TryExec` or `Exec` program without a slash is searched.
    pub path_dirs: Vec<PathBuf>,
}

impl Dirs {
    /// The XDG locations of the running session.
    pub fn from_env() -> Dirs {
        let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
        let desktops: Vec<String> = var("XDG_CURRENT_DESKTOP")
            .map(|v| {
                v.to_string_lossy()
                    .split(':')
                    .filter(|d| !d.is_empty())
                    .map(str::to_lowercase)
                    .collect()
            })
            .unwrap_or_default();
        let home = var("HOME").map(PathBuf::from);
        let list = |name: &str, default: &str| -> Vec<PathBuf> {
            std::env::split_paths(&var(name).unwrap_or_else(|| default.into())).collect()
        };
        let config: Vec<PathBuf> = var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|h| h.join(".config")))
            .into_iter()
            .chain(list("XDG_CONFIG_DIRS", "/etc/xdg"))
            .collect();
        let data: Vec<PathBuf> = var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|h| h.join(".local/share")))
            .into_iter()
            .chain(list("XDG_DATA_DIRS", "/usr/local/share:/usr/share"))
            .collect();
        let mut dirs = Dirs {
            path_dirs: list("PATH", "/usr/local/bin:/usr/bin:/bin"),
            ..Dirs::default()
        };
        let apps: Vec<PathBuf> = data.iter().map(|d| d.join("applications")).collect();
        // Per directory, the desktop-specific lists come before the generic one.
        for d in config.iter().chain(&apps) {
            for desktop in &desktops {
                dirs.mimeapps
                    .push(d.join(format!("{desktop}-mimeapps.list")));
            }
            dirs.mimeapps.push(d.join("mimeapps.list"));
        }
        for d in &apps {
            dirs.mimeapps.push(d.join("defaults.list"));
        }
        dirs.mime = data.iter().map(|d| d.join("mime")).collect();
        dirs.applications = apps;
        dirs
    }

    /// The `.desktop` file of a desktop file id; `kde4-foo.desktop` may live
    /// at `kde4/foo.desktop`.
    fn desktop_file(&self, id: &str) -> Option<PathBuf> {
        fn find(dir: &Path, id: &str) -> Option<PathBuf> {
            let direct = dir.join(id);
            if direct.is_file() {
                return Some(direct);
            }
            id.match_indices('-').find_map(|(i, _)| {
                let sub = dir.join(&id[..i]);
                if sub.is_dir() {
                    find(&sub, &id[i + 1..])
                } else {
                    None
                }
            })
        }
        self.applications.iter().find_map(|d| find(d, id))
    }
}

/// What a `.desktop` file says about an application that can open files.
struct Entry {
    name: String,
    icon: Option<String>,
    /// `Exec`, as arguments of pieces. The first is plain text; no file code
    /// shares an argument with anything else; some file code is present.
    argv: Vec<Vec<Piece>>,
    path: PathBuf,
}

const FILE_CODES: &str = "fFuU";
const DEPRECATED_CODES: &str = "dDnNvm";

/// The entry at `path`, if it is a visible, installed application that opens
/// files and can be launched without a shell or a terminal.
fn read_entry(dirs: &Dirs, path: &Path) -> Option<Entry> {
    let keys = Keyfile::parse(&std::fs::read_to_string(path).ok()?);
    let get = |k: &str| keys.get("Desktop Entry", k);
    if get("Type") != Some("Application") || get("Hidden") == Some("true") {
        return None;
    }
    // A terminal application cannot be launched without a terminal emulator.
    if get("Terminal") == Some("true") || !try_exec_ok(get("TryExec"), &dirs.path_dirs) {
        return None;
    }
    let argv = crate::desktop_entry::tokenize_exec(get("Exec")?)?;
    let mut has_file_code = false;
    for word in &argv {
        for piece in word {
            let Piece::Code(c) = piece else { continue };
            if FILE_CODES.contains(*c) {
                // Only as a whole argument: embedded in a larger one, a shell
                // (`sh -c "viewer %f"`) would run the file name.
                if word.len() != 1 {
                    return None;
                }
                has_file_code = true;
            } else if !"icnk".contains(*c) && !DEPRECATED_CODES.contains(*c) {
                return None;
            }
        }
    }
    let [Piece::Text(program), ..] = &argv[0][..] else {
        return None;
    };
    resolve_program(program, &dirs.path_dirs)?;
    let name = get("Name")?.to_string();
    has_file_code.then(|| Entry {
        name,
        icon: get("Icon").map(str::to_string),
        argv,
        path: path.to_path_buf(),
    })
}

/// A `*suffix` glob of `globs2`.
struct Suffix {
    /// Lower-cased unless the glob is case-sensitive.
    suffix: String,
    case_sensitive: bool,
    weight: i32,
    mime: String,
}

/// The registrations and MIME database, read once for any number of lookups.
pub struct Registry<'a> {
    dirs: &'a Dirs,
    mimeapps: Vec<Keyfile>,
    /// `mimeinfo.cache` (or scanned `MimeType=`) associations, by MIME type.
    assoc: HashMap<String, Vec<String>>,
    subclasses: HashMap<String, Vec<String>>,
    aliases: HashMap<String, String>,
    /// Exact file names, and `*suffix` globs as (lower-case suffix, weight, type).
    literals: HashMap<String, String>,
    suffixes: Vec<Suffix>,
    entries: HashMap<String, Option<Rc<Entry>>>,
}

impl<'a> Registry<'a> {
    /// Reads every file `dirs` names.
    pub fn load(dirs: &'a Dirs) -> Registry<'a> {
        let read = |p: &Path| std::fs::read_to_string(p).ok();
        let mut reg = Registry {
            dirs,
            mimeapps: dirs
                .mimeapps
                .iter()
                .filter_map(|p| read(p))
                .map(|t| Keyfile::parse(&t))
                .collect(),
            assoc: HashMap::new(),
            subclasses: HashMap::new(),
            aliases: HashMap::new(),
            literals: HashMap::new(),
            suffixes: Vec::new(),
            entries: HashMap::new(),
        };
        for dir in &dirs.applications {
            match read(&dir.join("mimeinfo.cache")) {
                Some(text) => {
                    let cache = Keyfile::parse(&text);
                    for (mime, ids) in cache.pairs("MIME Cache") {
                        let list = reg.assoc.entry(mime.to_string()).or_default();
                        list.extend(ids.split(';').filter(|s| !s.is_empty()).map(str::to_string));
                    }
                }
                None => reg.scan_desktop_files(dir, ""),
            }
        }
        // The first directory to give a pattern wins.
        let mut seen: HashSet<String> = HashSet::new();
        for dir in &dirs.mime {
            for line in read(&dir.join("globs2")).unwrap_or_default().lines() {
                let mut f = line.splitn(4, ':');
                let (Some(w), Some(mime), Some(glob)) = (f.next(), f.next(), f.next()) else {
                    continue;
                };
                let case_sensitive = f
                    .next()
                    .is_some_and(|flags| flags.split(',').any(|x| x == "cs"));
                if line.starts_with('#') || !seen.insert(glob.to_string()) {
                    continue;
                }
                let weight = w.parse().unwrap_or(50);
                if let Some(suffix) = glob
                    .strip_prefix('*')
                    .filter(|s| !s.contains(['*', '?', '[']))
                {
                    reg.suffixes.push(Suffix {
                        suffix: if case_sensitive {
                            suffix.to_string()
                        } else {
                            suffix.to_lowercase()
                        },
                        case_sensitive,
                        weight,
                        mime: mime.to_string(),
                    });
                } else if !glob.contains(['*', '?', '[']) {
                    reg.literals
                        .entry(glob.to_string())
                        .or_insert_with(|| mime.to_string());
                }
            }
            for line in read(&dir.join("subclasses")).unwrap_or_default().lines() {
                if let Some((child, parent)) = line.split_once(' ') {
                    reg.subclasses
                        .entry(child.trim().to_string())
                        .or_default()
                        .push(parent.trim().to_string());
                }
            }
            for line in read(&dir.join("aliases")).unwrap_or_default().lines() {
                if let Some((alias, canonical)) = line.split_once(' ') {
                    reg.aliases
                        .entry(alias.trim().to_string())
                        .or_insert_with(|| canonical.trim().to_string());
                }
            }
        }
        reg
    }

    /// Adds the `MimeType=` of every desktop file under `dir` (a directory
    /// without a `mimeinfo.cache`); `prefix` turns subdirectories into ids.
    fn scan_desktop_files(&mut self, dir: &Path, prefix: &str) {
        let Ok(read_dir) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> = read_dir.filter_map(|e| Some(e.ok()?.path())).collect();
        paths.sort();
        for path in paths {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            if path.is_dir() {
                self.scan_desktop_files(&path, &format!("{prefix}{name}-"));
            } else if name.ends_with(".desktop")
                && let Ok(text) = std::fs::read_to_string(&path)
            {
                let keys = Keyfile::parse(&text);
                for mime in keys.list("Desktop Entry", "MimeType") {
                    self.assoc
                        .entry(mime.to_string())
                        .or_default()
                        .push(format!("{prefix}{name}"));
                }
            }
        }
    }

    fn entry(&mut self, id: &str) -> Option<Rc<Entry>> {
        if !self.entries.contains_key(id) {
            let entry = self
                .dirs
                .desktop_file(id)
                .and_then(|p| read_entry(self.dirs, &p))
                .map(Rc::new);
            self.entries.insert(id.to_string(), entry);
        }
        self.entries[id].clone()
    }

    /// The MIME type the database gives a file name, if any.
    fn mime_of_name(&self, name: &str) -> Option<String> {
        if let Some(m) = self.literals.get(name) {
            return Some(m.clone());
        }
        let lower = name.to_lowercase();
        // Heaviest, then longest; the earliest of equals.
        let mut best: Option<&Suffix> = None;
        for s in &self.suffixes {
            let hit = if s.case_sensitive {
                name.ends_with(&s.suffix)
            } else {
                lower.ends_with(&s.suffix)
            };
            if hit && best.is_none_or(|b| (s.weight, s.suffix.len()) > (b.weight, b.suffix.len())) {
                best = Some(s);
            }
        }
        best.map(|s| s.mime.clone())
    }

    /// `mime` resolved through aliases, then its parents (`subclasses`), then
    /// `text/plain` for any `text/*`.
    fn chain(&self, mime: &str) -> Vec<String> {
        let canon = |m: &str| {
            self.aliases
                .get(m)
                .cloned()
                .unwrap_or_else(|| m.to_string())
        };
        let mut out = vec![canon(mime)];
        let mut i = 0;
        while i < out.len() {
            for parent in self.subclasses.get(&out[i]).into_iter().flatten() {
                let parent = canon(parent);
                if !out.contains(&parent) {
                    out.push(parent);
                }
            }
            i += 1;
        }
        if out[0].starts_with("text/") && !out.iter().any(|m| m == "text/plain") {
            out.push("text/plain".into());
        }
        out
    }

    /// The applications registered for `mime` then its parents, the default
    /// first and marked. Applications whose `.desktop` file is missing or
    /// unlaunchable are left out; with no valid default none is marked.
    pub fn handlers_for_mime(&mut self, mime: &str) -> Vec<Handler> {
        let types = self.chain(mime);
        let mut default: Option<String> = None;
        let mut ordered: Vec<String> = Vec::new();
        for t in &types {
            let mut removed: HashSet<String> = HashSet::new();
            let mut defaults: Vec<String> = Vec::new();
            let mut added: Vec<String> = Vec::new();
            for file in &self.mimeapps {
                let of = |group: &str| -> Vec<String> {
                    file.all(group, t)
                        .flat_map(|v| v.split(';'))
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect()
                };
                defaults.extend(
                    of("Default Applications")
                        .into_iter()
                        .filter(|i| !removed.contains(i)),
                );
                added.extend(
                    of("Added Associations")
                        .into_iter()
                        .filter(|i| !removed.contains(i)),
                );
                removed.extend(of("Removed Associations"));
            }
            if default.is_none() {
                default = defaults.into_iter().find(|id| self.entry(id).is_some());
            }
            let cached = self.assoc.get(t).cloned().unwrap_or_default();
            for id in added
                .into_iter()
                .chain(cached.into_iter().filter(|i| !removed.contains(i)))
            {
                if !ordered.contains(&id) {
                    ordered.push(id);
                }
            }
        }
        if let Some(d) = &default {
            ordered.retain(|id| id != d);
            ordered.insert(0, d.clone());
        }
        ordered
            .into_iter()
            .filter_map(|id| {
                let entry = self.entry(&id)?;
                Some(Handler {
                    is_default: default.as_deref() == Some(id.as_str()),
                    name: entry.name.clone(),
                    icon: entry.icon.clone(),
                    id,
                })
            })
            .collect()
    }

    /// The handlers of each distinct MIME type among `paths`, in order of
    /// first appearance: the lists to intersect. A missing path is an error.
    pub fn handlers_by_type(
        &mut self,
        paths: &[PathBuf],
    ) -> Result<Vec<Vec<Handler>>, PlatformError> {
        let mut types: Vec<String> = Vec::new();
        let mut sniffed = 0;
        for path in paths {
            let meta = std::fs::metadata(path).map_err(|e| io_error(&e))?;
            let mime = if meta.is_dir() {
                "inode/directory".to_string()
            } else {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                match self.mime_of_name(&name) {
                    Some(m) => m,
                    // The tool reads the file; only a few of them per call.
                    None if sniffed < MAX_SNIFFED => {
                        sniffed += 1;
                        sniff_mime(path)
                    }
                    None => "application/octet-stream".into(),
                }
            };
            if !types.contains(&mime) {
                types.push(mime);
            }
        }
        Ok(types.iter().map(|m| self.handlers_for_mime(m)).collect())
    }
}

/// How many files without a known name pattern one lookup hands to `xdg-mime`.
const MAX_SNIFFED: usize = 16;

fn sniff_mime(path: &Path) -> String {
    use std::io::Read;
    let octet = || "application/octet-stream".to_string();
    let Ok(mut child) = Command::new("xdg-mime")
        .args(["query", "filetype"])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return octet();
    };
    let mut stdout = child.stdout.take();
    // Read on a thread so the wait below can give up on a hung share.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(out) = stdout.as_mut() {
            let _ = out.take(4096).read_to_string(&mut text);
        }
        let _ = tx.send(text);
    });
    let deadline = std::time::Instant::now() + SNIFF_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            _ => break None,
        }
    };
    let Some(status) = status else {
        let _ = child.kill();
        let _ = child.wait();
        return octet();
    };
    let text = rx
        .recv_timeout(std::time::Duration::from_secs(1))
        .unwrap_or_default();
    match text.trim() {
        t if status.success() && !t.is_empty() => t.to_string(),
        _ => octet(),
    }
}

/// How long `xdg-mime` gets to look at one file.
const SNIFF_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(1);

/// The command lines (program first) that launch `entry` on `files`: one for
/// all files when it takes a list (`%F`/`%U`), otherwise one per file.
fn command_lines(entry: &Entry, files: &[PathBuf]) -> Vec<Vec<OsString>> {
    let whole = |c: char| {
        entry
            .argv
            .iter()
            .any(|w| matches!(&w[..], [Piece::Code(x)] if *x == c))
    };
    let multi = whole('F') || whole('U');
    let expand = |files: &[&PathBuf]| -> Vec<OsString> {
        let mut out: Vec<OsString> = Vec::new();
        for word in &entry.argv {
            match &word[..] {
                [Piece::Code('f')] => out.extend(files.first().map(|f| f.as_os_str().to_owned())),
                [Piece::Code('F')] => out.extend(files.iter().map(|f| f.as_os_str().to_owned())),
                [Piece::Code('u')] => out.extend(files.first().map(|f| file_uri(f).into())),
                [Piece::Code('U')] => out.extend(files.iter().map(|f| file_uri(f).into())),
                [Piece::Code('i')] => {
                    if let Some(i) = &entry.icon {
                        out.extend(["--icon".into(), i.into()]);
                    }
                }
                // An argument of nothing but removed codes goes away.
                w if w
                    .iter()
                    .all(|p| matches!(p, Piece::Code(c) if DEPRECATED_CODES.contains(*c))) => {}
                w => {
                    let mut arg = OsString::new();
                    for piece in w {
                        match piece {
                            Piece::Text(t) => arg.push(t),
                            Piece::Code('c') => arg.push(&entry.name),
                            Piece::Code('i') => arg.push(entry.icon.as_deref().unwrap_or("")),
                            Piece::Code('k') => arg.push(&entry.path),
                            Piece::Code(_) => {}
                        }
                    }
                    out.push(arg);
                }
            }
        }
        out
    };
    if multi {
        vec![expand(&files.iter().collect::<Vec<_>>())]
    } else {
        files.iter().map(|f| expand(&[f])).collect()
    }
}

/// Starts the application `handler_id` on `files` without waiting for it.
/// Tries every launch; reports the first failure.
pub fn launch(dirs: &Dirs, handler_id: &str, files: &[PathBuf]) -> Result<(), PlatformError> {
    let entry = dirs
        .desktop_file(handler_id)
        .and_then(|p| read_entry(dirs, &p))
        .ok_or(PlatformError::NoHandler)?;
    let mut first_error = Ok(());
    for mut line in command_lines(&entry, files) {
        let program = line[0].to_string_lossy().into_owned();
        let Some(program) = resolve_program(&program, &dirs.path_dirs) else {
            first_error = first_error.and(Err(PlatformError::NoHandler));
            continue;
        };
        match Command::new(program)
            .args(line.drain(1..))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(mut child) => {
                // Reap it when it ends, without holding anything up.
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            Err(_) => first_error = first_error.and(Err(PlatformError::Failed)),
        }
    }
    first_error
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn app_with(dir: &Path, id: &str, name: &str, exec: &str, extra: &str) {
        write(
            &dir.join(id),
            &format!(
                "[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\nIcon={id}-icon\n{extra}"
            ),
        );
    }

    fn app(dir: &Path, id: &str, name: &str, exec: &str) {
        app_with(dir, id, name, exec, "");
    }

    fn dirs(tmp: &Path, mimeapps: &[PathBuf]) -> Dirs {
        Dirs {
            mimeapps: mimeapps.to_vec(),
            applications: vec![tmp.join("applications")],
            mime: vec![tmp.join("mime")],
            path_dirs: vec!["/usr/bin".into(), "/bin".into()],
        }
    }

    fn summary(h: &[Handler]) -> Vec<(&str, bool)> {
        h.iter().map(|h| (h.id.as_str(), h.is_default)).collect()
    }

    fn handlers(dirs: &Dirs, mime: &str) -> Vec<Handler> {
        Registry::load(dirs).handlers_for_mime(mime)
    }

    #[test]
    fn handlers_come_from_the_registrations_with_the_default_first_and_marked() {
        let tmp = tempfile::tempdir().unwrap();
        let apps = tmp.path().join("applications");
        app(&apps, "a.desktop", "Alpha", "cat %f");
        app(&apps, "b.desktop", "Beta", "cat %f");
        app(&apps, "c.desktop", "Gamma", "cat %f");
        write(
            &apps.join("mimeinfo.cache"),
            "[MIME Cache]\ntext/plain=a.desktop;b.desktop;c.desktop;\n",
        );
        let user = tmp.path().join("mimeapps.list");
        write(
            &user,
            "[Default Applications]\ntext/plain=b.desktop\n[Removed Associations]\ntext/plain=c.desktop;\n",
        );
        let d = dirs(tmp.path(), &[user]);
        let h = handlers(&d, "text/plain");
        assert_eq!(summary(&h), [("b.desktop", true), ("a.desktop", false)]);
        assert_eq!(h[0].name, "Beta");
        assert_eq!(h[0].icon.as_deref(), Some("b.desktop-icon"));
        assert!(handlers(&d, "image/png").is_empty());
    }

    #[test]
    fn an_unusable_default_falls_through_and_no_default_marks_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let apps = tmp.path().join("applications");
        app(&apps, "a.desktop", "Alpha", "cat %f");
        app(&apps, "b.desktop", "Beta", "cat %f");
        write(
            &apps.join("mimeinfo.cache"),
            "[MIME Cache]\ntext/plain=a.desktop;b.desktop;\n",
        );
        let user = tmp.path().join("mimeapps.list");
        write(
            &user,
            "[Default Applications]\ntext/plain=gone.desktop;b.desktop\n",
        );
        let d = dirs(tmp.path(), &[user]);
        assert_eq!(
            summary(&handlers(&d, "text/plain")),
            [("b.desktop", true), ("a.desktop", false)]
        );
        let d = dirs(tmp.path(), &[]);
        assert_eq!(
            summary(&handlers(&d, "text/plain")),
            [("a.desktop", false), ("b.desktop", false)]
        );
    }

    #[test]
    fn the_desktop_specific_list_beats_the_generic_one() {
        let tmp = tempfile::tempdir().unwrap();
        let apps = tmp.path().join("applications");
        app(&apps, "a.desktop", "Alpha", "cat %f");
        app(&apps, "b.desktop", "Beta", "cat %f");
        let generic = tmp.path().join("mimeapps.list");
        let specific = tmp.path().join("gnome-mimeapps.list");
        write(&generic, "[Default Applications]\ntext/plain=a.desktop\n");
        write(&specific, "[Default Applications]\ntext/plain=b.desktop\n");
        let d = dirs(tmp.path(), &[specific, generic]);
        assert_eq!(summary(&handlers(&d, "text/plain")), [("b.desktop", true)]);
        // The legacy defaults.list is the lowest priority.
        let legacy = tmp.path().join("defaults.list");
        write(&legacy, "[Default Applications]\ntext/html=a.desktop\n");
        let d = dirs(tmp.path(), &[tmp.path().join("none"), legacy]);
        assert_eq!(summary(&handlers(&d, "text/html")), [("a.desktop", true)]);
    }

    #[test]
    fn parent_types_follow_the_types_own_handlers_and_aliases_resolve() {
        let tmp = tempfile::tempdir().unwrap();
        let apps = tmp.path().join("applications");
        app(&apps, "py.desktop", "Py", "cat %f");
        app(&apps, "txt.desktop", "Txt", "cat %f");
        write(
            &apps.join("mimeinfo.cache"),
            "[MIME Cache]\ntext/x-python=py.desktop;\ntext/plain=txt.desktop;\n",
        );
        write(
            &tmp.path().join("mime/subclasses"),
            "text/x-python text/plain\n",
        );
        write(
            &tmp.path().join("mime/aliases"),
            "text/x-python3 text/x-python\n",
        );
        let d = dirs(tmp.path(), &[]);
        let ids = |m: &str| {
            handlers(&d, m)
                .into_iter()
                .map(|h| h.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("text/x-python"), ["py.desktop", "txt.desktop"]);
        assert_eq!(ids("text/x-python3"), ["py.desktop", "txt.desktop"]);
        // Any text type falls back to text/plain.
        assert_eq!(ids("text/x-unknown"), ["txt.desktop"]);
    }

    #[test]
    fn missing_terminal_and_fileless_applications_are_left_out() {
        let tmp = tempfile::tempdir().unwrap();
        let apps = tmp.path().join("applications");
        app(&apps, "a.desktop", "Alpha", "cat %f");
        app_with(&apps, "t.desktop", "T", "cat %f", "Terminal=true\n");
        app(&apps, "nofile.desktop", "N", "cat");
        app_with(
            &apps,
            "try.desktop",
            "Y",
            "cat %f",
            "TryExec=/no/such/program\n",
        );
        app(&apps, "nobin.desktop", "B", "/no/such/program %f");
        app(&apps, "quote.desktop", "Q", "cat \"%f");
        write(
            &apps.join("mimeinfo.cache"),
            "[MIME Cache]\ntext/plain=gone.desktop;t.desktop;nofile.desktop;try.desktop;nobin.desktop;quote.desktop;a.desktop;\n",
        );
        let d = dirs(tmp.path(), &[]);
        let ids: Vec<_> = handlers(&d, "text/plain")
            .into_iter()
            .map(|h| h.id)
            .collect();
        assert_eq!(ids, ["a.desktop"]);
    }

    #[test]
    fn desktop_ids_reach_subdirectories_and_directories_without_a_cache_are_scanned() {
        let tmp = tempfile::tempdir().unwrap();
        let apps = tmp.path().join("applications");
        app_with(
            &apps.join("kde4"),
            "foo.desktop",
            "Foo",
            "cat %f",
            "MimeType=text/plain;\n",
        );
        let d = dirs(tmp.path(), &[]);
        assert_eq!(
            summary(&handlers(&d, "text/plain")),
            [("kde4-foo.desktop", false)]
        );
        let user = tmp.path().join("mimeapps.list");
        write(
            &user,
            "[Default Applications]\ntext/plain=kde4-foo.desktop\n",
        );
        let d = dirs(tmp.path(), &[user]);
        assert_eq!(
            summary(&handlers(&d, "text/plain")),
            [("kde4-foo.desktop", true)]
        );
    }

    #[test]
    fn files_are_typed_by_name_once_per_type_and_a_missing_file_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let apps = tmp.path().join("applications");
        app(&apps, "txt.desktop", "Txt", "cat %f");
        write(
            &apps.join("mimeinfo.cache"),
            "[MIME Cache]\ntext/plain=txt.desktop;\n",
        );
        write(
            &tmp.path().join("mime/globs2"),
            "# c\n50:text/plain:*.txt\n50:image/png:*.png\n60:text/x-make:Makefile\n",
        );
        let files = tmp.path().join("files");
        for f in ["a.txt", "B.TXT", "c.png", "Makefile"] {
            write(&files.join(f), "x");
        }
        let d = dirs(tmp.path(), &[]);
        let mut reg = Registry::load(&d);
        let paths: Vec<PathBuf> = ["a.txt", "B.TXT", "c.png", "Makefile"]
            .iter()
            .map(|f| files.join(f))
            .collect();
        let by_type = reg.handlers_by_type(&paths).unwrap();
        // text/plain, image/png, then text/x-make (which falls back to text/plain).
        assert_eq!(by_type.len(), 3);
        assert_eq!(by_type[0][0].id, "txt.desktop");
        assert!(by_type[1].is_empty());
        assert_eq!(by_type[2][0].id, "txt.desktop");
        assert_eq!(
            reg.handlers_by_type(&[files.join("gone.txt")]).unwrap_err(),
            PlatformError::NotFound
        );
        assert_eq!(
            reg.handlers_by_type(std::slice::from_ref(&files))
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn globs_respect_case_flags_directory_priority_and_first_of_equals() {
        let tmp = tempfile::tempdir().unwrap();
        let user = tmp.path().join("user/mime");
        let system = tmp.path().join("system/mime");
        write(&user.join("globs2"), "50:text/user:*.dat\n");
        write(
            &system.join("globs2"),
            "50:text/system:*.dat\n50:image/a:*.img\n50:image/b:*.img\n50:x/cs:*.CS:cs\n50:x/ci:*.ci\n",
        );
        let d = Dirs {
            mime: vec![user, system],
            ..Dirs::default()
        };
        let reg = Registry::load(&d);
        assert_eq!(reg.mime_of_name("f.dat").as_deref(), Some("text/user"));
        assert_eq!(reg.mime_of_name("f.img").as_deref(), Some("image/a"));
        assert_eq!(reg.mime_of_name("f.CS").as_deref(), Some("x/cs"));
        assert_eq!(reg.mime_of_name("f.cs"), None);
        assert_eq!(reg.mime_of_name("f.CI").as_deref(), Some("x/ci"));
    }

    fn entry(exec: &str) -> Entry {
        let tmp = tempfile::tempdir().unwrap();
        app(tmp.path(), "x.desktop", "Ex", exec);
        let d = Dirs {
            path_dirs: vec!["/usr/bin".into(), "/bin".into()],
            ..Dirs::default()
        };
        read_entry(&d, &tmp.path().join("x.desktop")).expect("valid entry")
    }

    fn os(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    #[test]
    fn a_file_code_inside_a_larger_argument_makes_the_application_unusable() {
        let tmp = tempfile::tempdir().unwrap();
        app(tmp.path(), "sh.desktop", "Sh", "sh -c \"cat %f\"");
        let d = dirs(tmp.path(), &[]);
        assert!(read_entry(&d, &tmp.path().join("sh.desktop")).is_none());
        // So it cannot be launched, whatever the file is called.
        let d = Dirs {
            applications: vec![tmp.path().to_path_buf()],
            ..d
        };
        let files = [PathBuf::from("/tmp/$(touch pwned)")];
        assert_eq!(
            launch(&d, "sh.desktop", &files),
            Err(PlatformError::NoHandler)
        );
    }

    #[test]
    fn exec_with_a_single_file_code_runs_once_per_file() {
        let e = entry("cat --new \"%f\"");
        let files = [PathBuf::from("/a b/1.txt"), PathBuf::from("/2.txt")];
        assert_eq!(
            command_lines(&e, &files),
            [
                os(&["cat", "--new", "/a b/1.txt"]),
                os(&["cat", "--new", "/2.txt"])
            ]
        );
    }

    #[test]
    fn exec_with_a_file_list_code_runs_once_and_expands_the_other_codes() {
        let files = [PathBuf::from("/1.txt"), PathBuf::from("/2 x.txt")];
        let e = entry("cat %c 100%% x%k %U");
        let k = e.path.to_string_lossy().into_owned();
        assert_eq!(
            command_lines(&e, &files),
            [os(&[
                "cat",
                "Ex",
                "100%",
                &format!("x{k}"),
                "file:///1.txt",
                "file:///2%20x.txt"
            ])]
        );
        let e = entry("cat %i %F");
        assert_eq!(
            command_lines(&e, &files),
            [os(&[
                "cat",
                "--icon",
                "x.desktop-icon",
                "/1.txt",
                "/2 x.txt"
            ])]
        );
    }

    #[test]
    fn removed_codes_vanish_and_a_non_utf8_path_is_passed_as_it_is() {
        use std::os::unix::ffi::OsStringExt;
        let e = entry("cat %d \"%D\" a%n %f");
        let bad = PathBuf::from(OsString::from_vec(b"/x/\xff.txt".to_vec()));
        let lines = command_lines(&e, std::slice::from_ref(&bad));
        assert_eq!(
            lines,
            [vec![
                OsString::from("cat"),
                "a".into(),
                bad.into_os_string()
            ]]
        );
    }
}
