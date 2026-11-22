//! What the freedesktop `.desktop` and `.thumbnailer` files share: the key
//! file format, the `Exec` word syntax, and finding the program to run.

use std::path::{Path, PathBuf};

/// A parsed key file: its groups, each with its `key=value` pairs in order.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Keyfile {
    groups: Vec<(String, Vec<(String, String)>)>,
}

impl Keyfile {
    /// Parses `text`; comments and blank lines are skipped, and string
    /// values are unescaped (`\s \n \t \r \\`).
    pub fn parse(text: &str) -> Keyfile {
        let mut groups: Vec<(String, Vec<(String, String)>)> = Vec::new();
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                groups.push((name.to_string(), Vec::new()));
            } else if let (Some((k, v)), Some(group)) = (line.split_once('='), groups.last_mut()) {
                group.1.push((k.trim().to_string(), unescape(v.trim())));
            }
        }
        Keyfile { groups }
    }

    /// The first value of `key` in the first group named `group`.
    pub fn get(&self, group: &str, key: &str) -> Option<&str> {
        self.groups
            .iter()
            .find(|(g, _)| g == group)?
            .1
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    /// Every value of `key` in every group named `group`, in file order.
    pub fn all<'a>(&'a self, group: &'a str, key: &'a str) -> impl Iterator<Item = &'a str> {
        self.groups
            .iter()
            .filter(move |(g, _)| g == group)
            .flat_map(|(_, keys)| keys.iter())
            .filter(move |(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Every `key`/`value` pair of the first group named `group`.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn pairs<'a>(&'a self, group: &'a str) -> impl Iterator<Item = (&'a str, &'a str)> {
        self.groups
            .iter()
            .find(move |(g, _)| g == group)
            .into_iter()
            .flat_map(|(_, keys)| keys.iter())
            .map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// The `;`-separated list value of `key` (empty items dropped).
    pub fn list(&self, group: &str, key: &str) -> Vec<&str> {
        self.get(group, key)
            .map(|v| {
                v.split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    }
}

fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// A piece of one `Exec` argument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    /// Literal text (`%%` is a literal `%`).
    Text(String),
    /// A field code such as `%f`.
    Code(char),
}

/// Splits `exec` into arguments (double quotes group, a backslash inside them
/// escapes) with their field codes marked. `None` for an unterminated quote
/// or a trailing `%`, or when there is no argument at all.
pub fn tokenize_exec(exec: &str) -> Option<Vec<Vec<Piece>>> {
    fn push_text(word: &mut Vec<Piece>, c: char) {
        if let Some(Piece::Text(t)) = word.last_mut() {
            t.push(c);
        } else {
            word.push(Piece::Text(c.to_string()));
        }
    }
    let mut words: Vec<Vec<Piece>> = Vec::new();
    let mut word: Vec<Piece> = Vec::new();
    let (mut quoted, mut started) = (false, false);
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            '\\' if quoted => push_text(&mut word, chars.next()?),
            c if c.is_whitespace() && !quoted => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            '%' => {
                started = true;
                match chars.next()? {
                    '%' => push_text(&mut word, '%'),
                    code => word.push(Piece::Code(code)),
                }
            }
            c => {
                push_text(&mut word, c);
                started = true;
            }
        }
    }
    if quoted {
        return None;
    }
    if started {
        words.push(word);
    }
    (!words.is_empty()).then_some(words)
}

/// An executable `program` as an absolute path: itself when it has a slash,
/// else the first match in `path_dirs`.
pub fn resolve_program(program: &str, path_dirs: &[PathBuf]) -> Option<String> {
    let found = if program.contains('/') {
        PathBuf::from(program)
    } else {
        path_dirs
            .iter()
            .map(|d| d.join(program))
            .find(|p| p.is_absolute() && is_executable(p))?
    };
    // a relative program would run from whatever directory the child has
    (found.is_absolute() && is_executable(&found)).then(|| found.to_string_lossy().into_owned())
}

/// Whether `p` is an executable file.
pub fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// `TryExec` names an executable file (an absolute path, or found in
/// `path_dirs`); no `TryExec` always passes.
pub fn try_exec_ok(try_exec: Option<&str>, path_dirs: &[PathBuf]) -> bool {
    let Some(name) = try_exec.filter(|t| !t.is_empty()) else {
        return true;
    };
    resolve_program(name, path_dirs).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_file_has_groups_comments_and_escapes() {
        let k = Keyfile::parse("# c\n[A]\nx=1\nx=2\nn=a\\sb\\\\c\n[B]\nx=3\nl=a;b;;c;\n");
        assert_eq!(k.get("A", "x"), Some("1"));
        assert_eq!(k.get("A", "n"), Some("a b\\c"));
        assert_eq!(k.get("B", "x"), Some("3"));
        assert_eq!(k.get("C", "x"), None);
        assert_eq!(k.list("B", "l"), ["a", "b", "c"]);
        assert_eq!(k.all("A", "x").collect::<Vec<_>>(), ["1", "2"]);
    }

    #[test]
    fn exec_words_keep_quotes_together_and_mark_field_codes() {
        let t = |s: &str| Piece::Text(s.into());
        assert_eq!(
            tokenize_exec("v \"a b\" x%f 100%% \"%F\" \"\""),
            Some(vec![
                vec![t("v")],
                vec![t("a b")],
                vec![t("x"), Piece::Code('f')],
                vec![t("100%")],
                vec![Piece::Code('F')],
                vec![],
            ])
        );
        assert_eq!(tokenize_exec("v \"open"), None);
        assert_eq!(tokenize_exec("v %"), None);
        assert_eq!(tokenize_exec("   "), None);
    }
}
