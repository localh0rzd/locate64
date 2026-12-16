//! The `.slint` windows take spacing, padding and font sizes from the
//! `Spacing` and `Type` tokens in `ui/pal.slint`, never from raw px.

use std::path::{Path, PathBuf};

pub(crate) fn slint_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            slint_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "slint") {
            out.push(path);
        }
    }
}

/// `text` with `//` and `/* */` comments blanked out (newlines kept, so line
/// numbers hold) and string literals left alone.
pub(crate) fn without_comments(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    let (mut in_string, mut line_comment, mut block_comment) = (false, false, false);
    while let Some(c) = chars.next() {
        if line_comment {
            if c == '\n' {
                line_comment = false;
                out.push(c);
            }
        } else if block_comment {
            if c == '*' && chars.peek() == Some(&'/') {
                chars.next();
                block_comment = false;
            } else if c == '\n' {
                out.push(c);
            }
        } else if in_string {
            out.push(c);
            if c == '\\' {
                out.extend(chars.next());
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '/' && chars.peek() == Some(&'/') {
            line_comment = true;
        } else if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            block_comment = true;
        } else {
            if c == '"' {
                in_string = true;
            }
            out.push(c);
        }
    }
    out
}

/// A non-zero px length in `value`, as `12px` or `10.5px`.
fn has_raw_px(value: &str) -> bool {
    value
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
        .any(|w| {
            w.strip_suffix("px")
                .and_then(|n| n.parse::<f32>().ok())
                .is_some_and(|n| n != 0.0)
        })
}

/// The raw-px offences in `.slint` source: `(line, text)`.
fn raw_px_in(source: &str) -> Vec<(usize, String)> {
    let code = without_comments(source);
    let mut found = Vec::new();
    for key in ["spacing", "padding", "font-size"] {
        let mut from = 0;
        while let Some(at) = code[from..].find(key) {
            let start = from + at;
            from = start + key.len();
            let boundary = code[..start]
                .chars()
                .next_back()
                .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'));
            // `padding-left`, `default-font-size`: the name continues to the colon.
            let tail = &code[from..];
            let name_len = tail
                .find(|c: char| !(c.is_ascii_lowercase() || c == '-'))
                .unwrap_or(tail.len());
            let is_font_suffix =
                key == "font-size" && !boundary && code[..start].ends_with("default-");
            if !(boundary || is_font_suffix) {
                continue;
            }
            let Some(value) = tail[name_len..].trim_start().strip_prefix(':') else {
                continue;
            };
            let value = value.split(';').next().unwrap();
            if has_raw_px(value) {
                let line = code[..start].matches('\n').count() + 1;
                found.push((line, value.trim().to_string()));
            }
        }
    }
    found
}

#[test]
fn slint_windows_use_the_design_tokens_not_raw_px() {
    let ui = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    let mut files = Vec::new();
    slint_files(&ui, &mut files);
    let mut raw = Vec::new();
    for path in files {
        if path.file_name().unwrap() == "pal.slint" {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        for (line, value) in raw_px_in(&source) {
            raw.push(format!("{}:{line}: {value}", path.display()));
        }
    }
    assert!(
        raw.is_empty(),
        "raw px in spacing, padding or font-size:\n{}",
        raw.join("\n")
    );
}

#[test]
fn the_check_sees_raw_px_across_lines_and_ignores_comments_and_strings() {
    assert_eq!(raw_px_in("Text { font-size: 12px; }").len(), 1);
    assert_eq!(raw_px_in("padding-left:\n    Spacing.m + 4px;").len(), 1);
    assert_eq!(raw_px_in("default-font-size: 13px;").len(), 1);
    assert_eq!(raw_px_in("spacing: 0px;").len(), 0);
    assert_eq!(
        raw_px_in("spacing: Spacing.s; // was spacing: 6px;").len(),
        0
    );
    assert_eq!(
        raw_px_in("/* padding: 4px; */ spacing: Spacing.s;").len(),
        0
    );
    assert_eq!(
        raw_px_in("Text { text: \"a // b\"; spacing: 6px; }").len(),
        1
    );
}
