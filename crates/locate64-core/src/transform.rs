//! Transform: the per-Database text transform applied at Update time to fill
//! the Folded-name column (ADR-0008), and to Query terms at search time.
//!
//! The core only knows the [`Transform`] trait. The one implementation is
//! ICU4X's transliterator (`icu_experimental`, pinned to an exact version
//! because its API is unstable), selected by BCP-47 T-extension ID such as
//! `und-t-und-latn-d0-ascii`. It also builds for WASM, so Query terms can be
//! transformed there.

use crate::text::nfc_cow;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// A text transform. Implementations must be deterministic: the same text
/// always yields the same output. Not required
/// to be `Send` or `Sync` (ICU4X's transliterator is neither); see
/// [`transform_for_id`].
pub(crate) trait Transform {
    /// Transforms `text`. The output is not normalized.
    fn apply(&self, text: &str) -> String;

    /// Whether every ASCII text comes out of [`Transform::apply`] unchanged, so
    /// that names which are plain ASCII need not be run through it. `false`
    /// when unsure.
    fn keeps_ascii(&self) -> bool {
        false
    }
}

thread_local! {
    /// Built Transforms by ID, so each thread builds one at most once.
    static CACHE: RefCell<HashMap<String, Option<Rc<dyn Transform>>>> = RefCell::default();
}

/// The Transform with this ID, if it is compiled into this build. The
/// Transform is cached per thread, because building one is costly and it
/// cannot be shared between threads.
pub(crate) fn transform_for_id(id: &str) -> Option<Rc<dyn Transform>> {
    CACHE.with(|cache| {
        cache
            .borrow_mut()
            .entry(id.to_string())
            .or_insert_with(|| build(id))
            .clone()
    })
}

fn build(id: &str) -> Option<Rc<dyn Transform>> {
    let locale = icu_locale_core::Locale::try_from_str(id).ok()?;
    let inner = icu_experimental::transliterate::Transliterator::try_new(&locale).ok()?;
    Some(Rc::new(IcuTransform {
        inner,
        keeps_ascii: KEEPS_ASCII.contains(&id),
    }))
}

/// IDs known to leave every ASCII text unchanged. A Transform cannot be probed
/// for this (a rule can rewrite ASCII in a context: `ma3` to `m\u{1ce}` in pinyin,
/// `ss` to `s` in IPA), so only IDs checked by hand are listed: accent folding
/// (Latin to ASCII) and half-width forms. Every other ID is applied to every name.
const KEEPS_ASCII: &[&str] = &["und-t-und-latn-d0-ascii", "und-t-d0-hwidth"];

struct IcuTransform {
    inner: icu_experimental::transliterate::Transliterator,
    keeps_ascii: bool,
}

impl Transform for IcuTransform {
    fn apply(&self, text: &str) -> String {
        self.inner.transliterate(text.to_string())
    }

    fn keeps_ascii(&self) -> bool {
        self.keeps_ascii
    }
}

/// A Folded name: the Transform's output on the (NFC) name, NFC again. ASCII
/// names a Transform leaves alone are returned as they are.
pub(crate) fn folded<'a>(transform: &dyn Transform, text: &'a str) -> Cow<'a, str> {
    if text.is_ascii() && transform.keeps_ascii() {
        return Cow::Borrowed(text);
    }
    Cow::Owned(nfc_cow(&transform.apply(&nfc_cow(text))).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Upper;

    impl Transform for Upper {
        fn apply(&self, text: &str) -> String {
            text.to_uppercase()
        }
    }

    struct Identity;

    impl Transform for Identity {
        fn apply(&self, text: &str) -> String {
            text.to_string()
        }

        fn keeps_ascii(&self) -> bool {
            true
        }
    }

    #[test]
    fn a_transform_that_changes_ascii_is_applied_to_ascii_names() {
        assert_eq!(folded(&Upper, "abc.txt"), "ABC.TXT");
    }

    #[test]
    fn a_transform_that_keeps_ascii_is_skipped_for_ascii_names_only() {
        assert!(matches!(folded(&Identity, "abc.txt"), Cow::Borrowed(_)));
        assert_eq!(folded(&Identity, "cafe\u{301}"), "caf\u{e9}");
    }

    /// The allowlist's claim, checked: every listed ID leaves each ASCII char alone
    /// and all of them together alone.
    #[test]
    fn listed_transforms_leave_ascii_alone() {
        let all: String = (0u8..128).map(char::from).collect();
        for id in KEEPS_ASCII {
            let t = transform_for_id(id).unwrap_or_else(|| panic!("{id} is compiled in"));
            assert!(t.keeps_ascii());
            assert_eq!(t.apply(&all), all, "{id}");
            for c in all.chars() {
                assert_eq!(t.apply(&c.to_string()), c.to_string(), "{id}: {c:?}");
            }
        }
    }

    #[test]
    fn transforms_not_on_the_list_are_applied_to_ascii() {
        let t = transform_for_id("und-pinyin-t-s0-npinyin").unwrap();
        assert!(!t.keeps_ascii());
    }

    #[test]
    fn accent_folding_keeps_ascii() {
        let t = transform_for_id("und-t-und-latn-d0-ascii").unwrap();
        assert!(t.keeps_ascii());
        assert_eq!(folded(&*t, "caf\u{e9}"), "cafe");
        assert_eq!(folded(&*t, "Report-Q3.PDF"), "Report-Q3.PDF");
    }
}
