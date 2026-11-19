//! Text normalization shared by the Index builder, the Query parser and the
//! search engine.

use unicode_normalization::UnicodeNormalization;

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
