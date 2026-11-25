//! An Index written natively, loaded from bytes and searched. The same file
//! runs natively and under wasm32-wasip1 (see `docs/benchmarks.md` and
//! `.github/workflows/ci.yml`), so the Hits asserted here are the ones the
//! wasm build must return too. Expected Hits are literals, not recomputed.
//!
//! The committed fixtures are the bytes `IndexBuilder` writes for
//! `sample_tree()` (plain, and with the accent-folding Transform). A native
//! test checks they are current; `LOCATE64_REGENERATE_FIXTURES=1 cargo test
//! -p locate64-core --test wasm_fixture` rewrites them.
use crate::common;
use common::*;
use locate64_core::{Index, Query, SearchContext};

const PLAIN: &[u8] = include_bytes!("fixtures/sample.l64");
const ACCENT: &[u8] = include_bytes!("fixtures/accent.l64");
const CTX: SearchContext = SearchContext { now: 1_700_000_000 };

fn run(index: &Index, q: &str) -> Vec<String> {
    paths(&index.search_with(&Query::parse(q).unwrap(), &CTX))
}

#[test]
fn plain_index_loaded_from_bytes_returns_the_native_hits() {
    let index = Index::load(PLAIN).expect("fixture loads");
    assert_eq!(index.len(), 9);
    assert_eq!(
        run(&index, "report"),
        [
            "/data/Docs/Report-Q3.pdf",
            "/data/Media/REPORT.mkv",
            "/data/report-link"
        ]
    );
    assert_eq!(
        run(&index, "*.mkv"),
        ["/data/Media/REPORT.mkv", "/data/Media/movie.mkv"]
    );
    assert_eq!(
        run(&index, r"regex:-q\d\.pdf$"),
        ["/data/Docs/Report-Q3.pdf"]
    );
    assert_eq!(
        run(&index, "ext:mkv size:>1M type:file"),
        ["/data/Media/movie.mkv"]
    );
    assert_eq!(run(&index, "type:dir media"), ["/data/Media"]);
}

#[test]
fn transform_index_loaded_from_bytes_matches_folded_names() {
    let index = Index::load(ACCENT).expect("fixture loads");
    assert_eq!(
        run(&index, "cafe"),
        ["/d/cafe-plain.txt", "/d/caf\u{e9}.txt"]
    );
    assert_eq!(run(&index, "cafe fold:off"), ["/d/cafe-plain.txt"]);
}

#[cfg(feature = "native")]
mod native_only {
    use super::*;
    use locate64_core::{Entry, TransformPreset};

    fn accent_tree() -> Vec<Entry> {
        vec![
            dir("/d", 1),
            file("/d/caf\u{e9}.txt", 1, 1),
            file("/d/cafe-plain.txt", 1, 1),
            file("/d/other.txt", 1, 1),
        ]
    }

    #[test]
    fn committed_fixtures_are_what_the_builder_writes() {
        let plain = bytes_of(sample_tree(), None);
        let accent = bytes_of(accent_tree(), TransformPreset::AccentFolding.id());
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
        if std::env::var_os("LOCATE64_REGENERATE_FIXTURES").is_some() {
            std::fs::write(format!("{dir}/sample.l64"), &plain).unwrap();
            std::fs::write(format!("{dir}/accent.l64"), &accent).unwrap();
            return; // the fixtures compiled into this run are the old ones
        }
        assert!(PLAIN == plain, "sample.l64 is stale; regenerate it");
        assert!(ACCENT == accent, "accent.l64 is stale; regenerate it");
    }
}
