//! The shared-mime-info database: file name to MIME type (`globs2`), and a
//! type's aliases and parents (`aliases`, `subclasses`). Shared by Open with
//! and the icon backend.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// A `*suffix` glob of `globs2`.
struct Suffix {
    /// Lower-cased unless the glob is case-sensitive.
    suffix: String,
    case_sensitive: bool,
    weight: i32,
    mime: String,
}

/// The MIME database of some `mime` directories, read once.
#[derive(Default)]
pub struct MimeDb {
    subclasses: HashMap<String, Vec<String>>,
    aliases: HashMap<String, String>,
    /// Exact file names, and `*suffix` globs as (lower-case suffix, weight, type).
    literals: HashMap<String, String>,
    suffixes: Vec<Suffix>,
}

impl MimeDb {
    /// Reads `globs2`, `subclasses` and `aliases` of each directory, the
    /// most preferred first.
    pub fn load(dirs: &[PathBuf]) -> MimeDb {
        let read = |p: &Path| std::fs::read_to_string(p).ok();
        let mut reg = MimeDb::default();
        // The first directory to give a pattern wins.
        let mut seen: HashSet<String> = HashSet::new();
        for dir in dirs {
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

    /// The MIME type the database gives a file name, if any.
    pub fn mime_of_name(&self, name: &str) -> Option<String> {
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
    pub fn chain(&self, mime: &str) -> Vec<String> {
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

    /// Whether the database knows any file name.
    pub fn is_empty(&self) -> bool {
        self.literals.is_empty() && self.suffixes.is_empty()
    }
}
