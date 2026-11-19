//! Text normalization shared by the Index builder, the Query parser and the
//! search engine.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::canonical_combining_class;

/// NFC normalization: the form names are stored in and compared by.
pub(crate) fn nfc(text: &str) -> String {
    text.nfc().collect()
}

/// NFC, then Unicode full case folding, then NFC again (folding can
/// denormalize). The form used for case-insensitive comparison. This is the
/// always-on normalization, not a Transform's Folded name.
pub(crate) fn case_fold(text: &str) -> String {
    nfc(&caseless::default_case_fold_str(&nfc(text)))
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
