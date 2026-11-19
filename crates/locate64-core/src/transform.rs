//! Transform: the per-Database text transform applied at Update time to fill
//! the Folded-name column (ADR-0008), and to Query terms at search time.
//!
//! The core only knows the [`Transform`] trait. The one implementation is
//! ICU4X's transliterator (`icu_experimental`, pinned to an exact version
//! because its API is unstable), selected by BCP-47 T-extension ID such as
//! `und-t-und-latn-d0-ascii`. It also builds for WASM, so Query terms can be
//! transformed there.

use crate::text::nfc;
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
    Some(Rc::new(IcuTransform { inner }))
}

struct IcuTransform {
    inner: icu_experimental::transliterate::Transliterator,
}

impl Transform for IcuTransform {
    fn apply(&self, text: &str) -> String {
        self.inner.transliterate(text.to_string())
    }
}

/// A Folded name: the Transform's output on the (NFC) name, NFC again.
pub(crate) fn folded(transform: &dyn Transform, text: &str) -> String {
    nfc(&transform.apply(&nfc(text)))
}
