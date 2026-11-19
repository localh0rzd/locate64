//! Text normalization shared by the Index builder, the Query parser and the
//! search engine.

use std::borrow::Cow;
use unicode_normalization::char::canonical_combining_class;
use unicode_normalization::{IsNormalized, UnicodeNormalization, is_nfc_quick};

/// NFC normalization: the form names are stored in and compared by.
pub(crate) fn nfc(text: &str) -> String {
    nfc_cow(text).into_owned()
}

/// [`nfc`] without a copy when `text` already is NFC: ASCII always is, and the
/// quick check settles most other names without normalizing them.
pub(crate) fn nfc_cow(text: &str) -> Cow<'_, str> {
    if text.is_ascii() || is_nfc_quick(text.chars()) == IsNormalized::Yes {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(text.nfc().collect())
    }
}

/// NFC, then Unicode full case folding, then NFC again (folding can
/// denormalize). The form used for case-insensitive comparison. This is the
/// always-on normalization, not a Transform's Folded name.
pub(crate) fn case_fold(text: &str) -> String {
    let mut folded = String::with_capacity(text.len());
    case_fold_into(&mut folded, text);
    folded
}

/// [`case_fold`], appended to `out`.
pub(crate) fn case_fold_into(out: &mut String, text: &str) {
    if text.is_ascii() {
        let start = out.len();
        out.push_str(text);
        out[start..].make_ascii_lowercase();
    } else {
        out.push_str(&nfc(&caseless::default_case_fold_str(&nfc(text))));
    }
}

/// Case-folded text with, per folded char, the byte range of the original
/// text it came from. Folding can change length (`ß` becomes `ss`), so a
/// match in the folded text is mapped back to whole original segments: a
/// starter char with its combining marks. When folding recomposes across a
/// starter boundary (Hangul L+V jamo), the segments involved form one group.
pub(crate) struct FoldedText {
    pub(crate) chars: Vec<char>,
    /// Per folded char: byte range of its source segment group.
    spans: Vec<(usize, usize)>,
    original_len: usize,
}

impl FoldedText {
    /// `text` must be NFC (names and Published paths are).
    pub(crate) fn new(text: &str) -> FoldedText {
        let whole: Vec<char> = case_fold(text).chars().collect();
        let mut spans = Vec::with_capacity(whole.len());
        let mut pos = 0;
        let mut group_start = 0;
        let ends = text
            .char_indices()
            .filter(|&(i, c)| i > 0 && canonical_combining_class(c) == 0)
            .map(|(i, _)| i)
            .chain(std::iter::once(text.len()));
        for end in ends {
            // Fold the group so far; it is complete once it equals the next
            // stretch of the whole folded text.
            let folded: Vec<char> = case_fold(&text[group_start..end]).chars().collect();
            if whole.get(pos..pos + folded.len()) == Some(&folded[..]) {
                spans.extend(folded.iter().map(|_| (group_start, end)));
                pos += folded.len();
                group_start = end;
            }
        }
        if pos != whole.len() || group_start != text.len() {
            spans.clear();
        }
        FoldedText {
            chars: whole,
            spans,
            original_len: text.len(),
        }
    }

    /// The original byte range covering folded chars `start..end`.
    pub(crate) fn original_range(&self, start: usize, end: usize) -> std::ops::Range<usize> {
        match (self.spans.get(start), self.spans.get(end.wrapping_sub(1))) {
            (Some(&(s, _)), Some(&(_, e))) if start < end => s..e,
            _ => 0..self.original_len,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `nfc` and `case_fold` were before their fast paths.
    fn slow_nfc(text: &str) -> String {
        text.nfc().collect()
    }

    fn slow_case_fold(text: &str) -> String {
        slow_nfc(&caseless::default_case_fold_str(&slow_nfc(text)))
    }

    #[test]
    fn fast_paths_agree_with_full_normalization() {
        let ascii: String = (0u8..128).map(char::from).collect();
        let samples = [
            ascii.as_str(),
            "",
            "Report-Q3.PDF",
            "caf\u{e9}",
            "cafe\u{301}",
            "\u{c9}CLAIR",
            "E\u{301}clair",
            "stra\u{df}e",
            "\u{3a3}\u{39f}\u{3a3}",
            "\u{1112}\u{1161}\u{11ab}",
            "\u{d55c}",
            "\u{4e2d}\u{6587}",
            "a\u{323}\u{307}",
            "a\u{307}\u{323}",
            "\u{fb01}le",
            "\u{212b}",
        ];
        for text in samples {
            assert_eq!(nfc(text), slow_nfc(text), "nfc of {text:?}");
            assert_eq!(nfc_cow(text), slow_nfc(text), "nfc_cow of {text:?}");
            assert_eq!(
                case_fold(text),
                slow_case_fold(text),
                "case_fold of {text:?}"
            );
        }
        for c in 0u8..128 {
            let one = char::from(c).to_string();
            assert_eq!(case_fold(&one), slow_case_fold(&one));
        }
    }

    #[test]
    fn nfc_cow_borrows_text_that_is_already_nfc() {
        assert!(matches!(nfc_cow("plain"), Cow::Borrowed(_)));
        assert!(matches!(nfc_cow("caf\u{e9}"), Cow::Borrowed(_)));
        assert!(matches!(nfc_cow("cafe\u{301}"), Cow::Owned(_)));
    }

    // Not reachable through the public API (the builder NFC-normalizes names),
    // so the edge is tested here.
    #[test]
    fn composition_across_a_starter_boundary_maps_by_group() {
        // Hangul L + V jamo compose into one syllable when folded.
        let text = "\u{1100}\u{1161}x";
        let f = FoldedText::new(text);
        assert_eq!(f.chars, ['\u{ac00}', 'x']);
        assert_eq!(f.original_range(0, 1), 0..6);
        assert_eq!(f.original_range(1, 2), 6..7);
    }
}
