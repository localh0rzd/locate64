//! The GUI's software renderer draws text in the system UI font and, on
//! Windows, falls back to no other font: a character Segoe UI lacks draws as
//! nothing (the "⋯" buttons of Settings showed empty, the history toggle began
//! with a gap). So the texts of the windows keep to ASCII and the few symbols
//! Segoe UI has; anything else is an icon.

use std::path::Path;

use crate::design_tokens::{slint_files, without_comments};

/// The non-ASCII characters the windows may show: each is in Segoe UI
/// (checked against `C:\Windows\Fonts\segoeui.ttf`).
const ALLOWED: &[char] = &[
    '\u{00b7}', // ·
    '\u{00d7}', // ×
    '\u{2014}', // —
    '\u{201c}', // “
    '\u{201d}', // ”
    '\u{2022}', // •
    '\u{2026}', // …
    '\u{203a}', // ›
    '\u{2190}', // ←
    '\u{2191}', // ↑
    '\u{2192}', // →
    '\u{2248}', // ≈
    '\u{25b2}', // ▲
    '\u{25bc}', // ▼
];

/// The characters of `source` (comments already blanked) that are neither ASCII
/// nor allowed, written out or as a `\u{…}` escape, with their line numbers.
fn missing_glyphs(source: &str) -> Vec<(usize, char)> {
    let mut found = Vec::new();
    for (n, line) in source.lines().enumerate() {
        let mut rest = line;
        while let Some(at) = rest.find("\\u{") {
            let tail = &rest[at + 3..];
            if let Some(end) = tail.find('}')
                && let Ok(code) = u32::from_str_radix(&tail[..end], 16)
                && let Some(c) = char::from_u32(code)
                && !c.is_ascii()
                && !ALLOWED.contains(&c)
            {
                found.push((n + 1, c));
            }
            rest = &rest[at + 3..];
        }
        for c in line.chars() {
            if !c.is_ascii() && !ALLOWED.contains(&c) {
                found.push((n + 1, c));
            }
        }
    }
    found
}

#[test]
fn window_texts_use_only_characters_segoe_ui_has() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    slint_files(&root.join("ui"), &mut files);
    // the Action bar's labels are written in Rust
    files.push(root.join("src").join("render.rs"));
    let mut bad = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        for (line, c) in missing_glyphs(&without_comments(&text)) {
            bad.push(format!("{}:{line}: U+{:04X} {c}", file.display(), c as u32));
        }
    }
    assert!(
        bad.is_empty(),
        "characters the Windows UI font lacks (use an icon):\n{}",
        bad.join("\n")
    );
}

#[test]
fn the_check_sees_escapes_and_written_characters() {
    assert_eq!(
        missing_glyphs("text: \"\\u{22EF}\";\nok: \"\u{2026}\";\nx: \"\u{2605}\";"),
        vec![(1, '\u{22ef}'), (3, '\u{2605}')]
    );
}
