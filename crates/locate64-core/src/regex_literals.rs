//! Required literals of a `regex:` pattern, for the name-blob prefilter.
//!
//! A regex that must contain a fixed piece of text lets the search look for
//! that text with `memmem` over the whole case-folded name blob and run the
//! regex only on the Entries that hold it. The literals are a necessary
//! condition, never a sufficient one: the regex still decides.

use crate::text::case_fold;
use regex_syntax::ParserBuilder;
use regex_syntax::hir::literal::{ExtractKind, Extractor};
use regex_syntax::hir::{Hir, HirKind};

/// Fewest bytes a literal needs to be worth a pass over the name blob.
const MIN_LITERAL_LEN: usize = 2;
/// Most literals (each is one pass over the blob).
const MAX_LITERALS: usize = 8;
/// Most tails of a top-level concatenation tried for their prefix literals.
const MAX_TAILS: usize = 64;
/// The most a case-insensitive expansion (`IMG` is eight literals) may reach
/// before the extractor gives up on the literal.
const EXTRACT_LIMIT: usize = 4096;

/// Case-folded literals such that every name the pattern matches, matched
/// case-insensitively (so the case-sensitive match too), has a case-folded
/// form that contains at least one of them. `None` when the pattern has no
/// usable literal: any match could lack all of them, or they are too short
/// or too many.
///
/// `pattern` is what the regex is compiled from (NFC). `case_fold` is NFC, full
/// fold, NFC (on an NFC name the first NFC is a no-op), so the folded form of
/// a literal can be relied on to occur in the folded name only away from its
/// ends: a combining mark next to the literal
/// can compose with its last starter (`J` + U+030C becomes U+01F0), or a
/// starter before it with its first character. Each literal is therefore cut
/// to the part that cannot be reached from outside (see [`safe_core`]).
pub(crate) fn required_literals(pattern: &str) -> Option<Vec<String>> {
    let hir = ParserBuilder::new()
        .case_insensitive(true)
        .build()
        .parse(pattern)
        .ok()?;
    let mut parts = vec![
        (hir.clone(), ExtractKind::Prefix),
        (hir.clone(), ExtractKind::Suffix),
    ];
    // Every match of a concatenation contains a match of each tail of it, so
    // a tail's prefix literals are required too (`.*report\d+`: the tail
    // from `r` on starts with `report`). Letters are one child each.
    let top = match hir.kind() {
        HirKind::Capture(c) => &*c.sub,
        _ => &hir,
    };
    if let HirKind::Concat(children) = top.kind() {
        let starts = children.len().min(MAX_TAILS);
        parts.extend(
            (1..starts).map(|j| (Hir::concat(children[j..].to_vec()), ExtractKind::Prefix)),
        );
    }
    parts
        .iter()
        .filter_map(|(h, kind)| literals_of(h, kind.clone()))
        .max_by_key(|lits| selectivity(lits))
}

/// Better is greater: longer shortest literal, then fewer literals.
fn selectivity(literals: &[String]) -> (usize, std::cmp::Reverse<usize>) {
    let shortest = literals.iter().map(String::len).min().unwrap_or(0);
    (shortest, std::cmp::Reverse(literals.len()))
}

fn literals_of(hir: &Hir, kind: ExtractKind) -> Option<Vec<String>> {
    let mut extractor = Extractor::new();
    extractor
        .kind(kind.clone())
        .limit_total(EXTRACT_LIMIT)
        .limit_class(10)
        .limit_repeat(10);
    let seq = extractor.extract(hir);
    let mut folded: Vec<String> = Vec::new();
    for literal in seq.literals()? {
        // A literal cut inside a character is not text: give up.
        let text = std::str::from_utf8(literal.as_bytes()).ok()?;
        folded.push(safe_core(&case_fold(text)));
    }
    let folded = dedupe(folded);
    let folded = shorten(folded, matches!(kind, ExtractKind::Suffix));
    let usable = !folded.is_empty()
        && folded.len() <= MAX_LITERALS
        && folded.iter().all(|l| l.len() >= MIN_LITERAL_LEN);
    usable.then_some(folded)
}

/// Whether `c` may compose with a character before it under NFC.
fn composes_backwards(c: char) -> bool {
    use unicode_normalization::{IsNormalized, is_nfc_quick};
    is_nfc_quick(std::iter::once(c)) == IsNormalized::Maybe
}

/// The middle of a folded literal that the characters around it in a name
/// cannot change when the name is normalized again: without its leading
/// characters that are non-starters or can compose with a previous one, and
/// without its last starter (and what follows it), which a following mark
/// could compose with. A removed last starter that could itself compose
/// backwards takes the one before it along.
fn safe_core(literal: &str) -> String {
    use unicode_normalization::char::canonical_combining_class as ccc;
    let chars: Vec<char> = literal.chars().collect();
    let Some(start) = chars
        .iter()
        .position(|&c| ccc(c) == 0 && !composes_backwards(c))
    else {
        return String::new();
    };
    let mut end = chars.len();
    while let Some(p) = chars[start..end].iter().rposition(|&c| ccc(c) == 0) {
        end = start + p;
        if !composes_backwards(chars[end]) {
            break;
        }
    }
    chars[start..end].iter().collect()
}

fn dedupe(mut literals: Vec<String>) -> Vec<String> {
    literals.sort();
    literals.dedup();
    literals
}

/// Case variants and alternatives multiply the literals (`IMG_` and `IMG-`):
/// cut them all to the same number of characters (3 at least) from the side
/// they are anchored on when that leaves fewer distinct ones, because each
/// literal is a pass over the blob. Of equally many, the longest wins.
fn shorten(literals: Vec<String>, from_end: bool) -> Vec<String> {
    let shortest = literals
        .iter()
        .map(|l| l.chars().count())
        .min()
        .unwrap_or(0);
    let mut best = literals;
    for len in (3..=shortest).rev() {
        let cut = dedupe(
            best.iter()
                .map(|l| {
                    let chars = l.chars().count();
                    let skip = if from_end { chars - len } else { 0 };
                    l.chars().skip(skip).take(len).collect()
                })
                .collect(),
        );
        if cut.len() < best.len() {
            best = cut;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use regex::RegexBuilder;

    /// A small deterministic generator (xorshift64*), no dependency needed.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize % n
        }
    }

    /// Whatever name a literal occurs in, the cut folded literal occurs in
    /// the folded name: for random NFC names built from combining marks,
    /// characters that compose backwards (Hangul V/T jamo, Indic vowel signs),
    /// composites and their decomposed forms, and expanding folds, every
    /// substring (what a regex literal could match) is checked.
    #[test]
    fn a_cut_literal_occurs_in_the_folded_name_whatever_surrounds_it() {
        let pool: Vec<&str> = vec![
            "a", "J", "t", "e", "s", "S", "k", "x", "\u{30c}", "\u{308}", "\u{301}", "\u{323}",
            "\u{345}", "\u{1100}", "\u{1161}", "\u{11a8}", "\u{ac00}", "\u{b47}", "\u{b3e}",
            "\u{e9}", "e\u{301}", "\u{1f0}", "\u{df}", "\u{fb01}", "\u{390}", "\u{149}", "\u{130}",
            "\u{212a}", "\u{17f}", "\u{3a5}",
        ];
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for _ in 0..3000 {
            let raw: String = (0..1 + rng.below(7))
                .map(|_| pool[rng.below(pool.len())])
                .collect();
            let name = crate::text::nfc(&raw);
            let folded_name = case_fold(&name);
            let bounds: Vec<usize> = name
                .char_indices()
                .map(|(i, _)| i)
                .chain([name.len()])
                .collect();
            for (a, &from) in bounds.iter().enumerate() {
                for &to in &bounds[a + 1..] {
                    let literal = safe_core(&case_fold(&name[from..to]));
                    assert!(
                        folded_name.contains(&literal),
                        "{:?} in {name:?}: cut literal {literal:?} is not in {folded_name:?}",
                        &name[from..to]
                    );
                }
            }
        }
    }

    #[test]
    fn a_plain_word_is_required_in_its_case_folded_form() {
        // Without its last character, which a following mark could compose with.
        assert_eq!(required_literals("Report"), Some(vec!["repor".to_string()]));
    }

    #[test]
    fn alternatives_and_case_variants_collapse_to_a_few_literals() {
        // `(IMG|Screenshot)` is 8 + 1024 case variants before folding.
        assert_eq!(
            required_literals(r"^(IMG|Screenshot)[_-]\d{4}"),
            Some(vec!["im".to_string(), "screensho".to_string()])
        );
    }

    #[test]
    fn a_literal_inside_the_pattern_is_found() {
        assert_eq!(
            required_literals(r".*report\d+"),
            Some(vec!["repor".to_string()])
        );
        assert_eq!(
            required_literals(r"\d+\.jpg$"),
            Some(vec![".jp".to_string()])
        );
    }

    #[test]
    fn a_pattern_a_match_can_satisfy_without_literal_text_has_none() {
        for pattern in [".*", r"\d+", "a|", "x*", "[a-z]+", "a", r"\w{3}", "(?i)"] {
            assert_eq!(required_literals(pattern), None, "{pattern}");
        }
        assert_eq!(
            required_literals("report|\\d"),
            None,
            "one branch without a literal"
        );
    }

    #[test]
    fn the_kelvin_sign_and_long_s_fold_to_ascii() {
        // `keek` matches `\u{212a}EEK` case-insensitively; the folded name has `keek`.
        assert_eq!(required_literals("keek"), Some(vec!["kee".to_string()]));
        assert_eq!(required_literals("ssss"), Some(vec!["sss".to_string()]));
    }

    #[test]
    fn a_literal_is_cut_where_a_neighbouring_mark_could_change_it() {
        // `J` + U+030C composes to U+01F0, so a literal may not end in `j`
        // or start with the mark; too short afterwards means no literal.
        assert_eq!(required_literals("aj"), None);
        assert_eq!(required_literals("abj"), Some(vec!["ab".to_string()]));
        assert_eq!(
            required_literals("\u{30c}xyz"),
            Some(vec!["xy".to_string()])
        );
    }

    /// The condition itself: whenever the regex matches a name (either case
    /// mode), the folded name holds one of the literals.
    #[test]
    fn every_match_of_the_regex_holds_a_literal_in_the_folded_name() {
        let names = [
            "IMG_1234.jpg",
            "img-0001.PNG",
            "Screenshot_2020.png",
            "screenshot-1",
            "Report.pdf",
            "REPORT_Q3.docx",
            "ke.txt",
            "\u{212a}E.txt",
            "Stra\u{df}e.txt",
            "STRASSE.txt",
            "\u{17f}s.txt",
            "\u{c9}clair.pdf",
            "eclair.pdf",
            "\u{e9}t\u{e9}.jpg",
            "\u{c9}T\u{c9}.JPG",
            "a.b.c",
            "x",
            "",
            "photo (1).jpg",
            "Fi\u{fb01}.txt",
            "aJ\u{30c}x",
            "AT\u{308}x",
            "J\u{30c}x",
            "\u{1f0}x",
        ];
        let patterns = [
            r"^(IMG|Screenshot)[_-]\d{4}",
            ".*report",
            r"\.jpg$",
            r"\.(jpg|png)$",
            "ke",
            "ss",
            "stra(ss|\u{df})e",
            r"\p{Lu}clair",
            "\u{e9}t\u{e9}",
            r"(?-i)Report",
            r"(?i)eclair|photo",
            "fi",
            r"a\.b",
            r"^x$",
            "aj",
            "^aj",
            r"aJ.x",
            r"(?-i)aJ",
            "at",
            "ajx|atx",
            "\\.\u{30c}x",
            r"j.x",
            "abj",
            "(?-i)ab",
        ];
        for pattern in patterns {
            let Some(literals) = required_literals(pattern) else {
                continue;
            };
            for case_insensitive in [true, false] {
                let regex = RegexBuilder::new(pattern)
                    .case_insensitive(case_insensitive)
                    .build()
                    .unwrap();
                for name in names {
                    if regex.is_match(name) {
                        let folded = case_fold(name);
                        assert!(
                            literals.iter().any(|l| folded.contains(l.as_str())),
                            "{pattern} matches {name:?} but its folded name {folded:?} \
                             holds none of {literals:?}"
                        );
                    }
                }
            }
        }
    }
}
