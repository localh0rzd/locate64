//! A Source's Hits, held in chunks of a fixed size: Hits added never move the
//! ones held. A `Vec` of half a million Hits (264 bytes each) copies over a
//! hundred megabytes each time it grows, which held up a stream's batch for
//! tens of milliseconds.

use crate::hit::Hit;

const CHUNK: usize = 4096;

/// Narrowing keeps the Hits that pass where they are and indexes them
/// (`live`): the ones left out stay stored until the whole is let go.
#[derive(Default)]
pub(super) struct Hits {
    /// The Hits it was made from, kept where they are (copying half a million
    /// took tens of milliseconds); those added go to `chunks`.
    first: Vec<Hit>,
    chunks: Vec<Vec<Hit>>,
    stored: usize,
    /// After narrowing: where each Hit is among those stored.
    live: Option<Vec<u32>>,
}

impl Hits {
    pub(super) fn len(&self) -> usize {
        self.live.as_ref().map_or(self.stored, Vec::len)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn slot(&self, i: usize) -> usize {
        match &self.live {
            Some(live) => live[i] as usize,
            None => i,
        }
    }

    pub(super) fn push(&mut self, hit: Hit) {
        match self.chunks.last_mut() {
            Some(last) if last.len() < CHUNK => last.push(hit),
            _ => {
                let mut chunk = Vec::with_capacity(CHUNK);
                chunk.push(hit);
                self.chunks.push(chunk);
            }
        }
        if let Some(live) = &mut self.live {
            live.push(self.stored as u32);
        }
        self.stored += 1;
    }

    pub(super) fn extend(&mut self, hits: impl IntoIterator<Item = Hit>) {
        for hit in hits {
            self.push(hit);
        }
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &Hit> {
        self.iter_from(0)
    }

    /// The Hits from index `start` on.
    pub(super) fn iter_from(&self, start: usize) -> impl Iterator<Item = &Hit> {
        (start.min(self.len())..self.len()).map(move |i| &self[i])
    }

    /// Keeps only the Hits at `kept` (ascending indexes).
    pub(super) fn keep_only(&mut self, kept: &[u32]) {
        let live = kept.iter().map(|&i| self.slot(i as usize) as u32).collect();
        self.live = Some(live);
    }

    /// The chunks, to be freed a piece at a time.
    pub(super) fn into_chunks(self) -> Vec<Vec<Hit>> {
        let mut chunks = self.chunks;
        if !self.first.is_empty() {
            chunks.insert(0, self.first);
        }
        chunks
    }
}

impl From<Vec<Hit>> for Hits {
    fn from(first: Vec<Hit>) -> Hits {
        Hits {
            stored: first.len(),
            first,
            chunks: Vec::new(),
            live: None,
        }
    }
}

impl std::ops::Index<usize> for Hits {
    type Output = Hit;

    fn index(&self, i: usize) -> &Hit {
        let slot = self.slot(i);
        match slot.checked_sub(self.first.len()) {
            None => &self.first[slot],
            Some(slot) => &self.chunks[slot / CHUNK][slot % CHUNK],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Entry, EntryKind, Index, IndexBuilder, Query, SearchContext};

    fn some_hits(n: usize) -> Vec<Hit> {
        let mut builder = IndexBuilder::new();
        builder.add(Entry {
            published_path: "/d".into(),
            kind: EntryKind::Dir,
            size: 0,
            mtime: 0,
            btime: None,
            flags: Default::default(),
        });
        for k in 0..n {
            builder.add(Entry {
                published_path: format!("/d/f{k:05}"),
                kind: EntryKind::File,
                size: 1,
                mtime: 0,
                btime: None,
                flags: Default::default(),
            });
        }
        let index = Index::load(builder.build().expect("builds")).expect("loads");
        let query = Query::parse("f").expect("parses");
        index.search_with(&query, &SearchContext::utc(0))
    }

    #[test]
    fn hits_are_found_by_index_however_they_were_added() {
        let all = some_hits(9001);
        assert_eq!(all.len(), 9001);
        let mut hits = Hits::from(all[..5000].to_vec());
        hits.extend(all[5000..9000].iter().cloned());
        hits.push(all[9000].clone());
        assert_eq!(hits.len(), 9001);
        for i in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 8191, 8192, 9000] {
            assert_eq!(hits[i].published_path(), all[i].published_path());
        }
        let from: Vec<&str> = hits
            .iter_from(CHUNK - 2)
            .take(4)
            .map(|h| h.published_path())
            .collect();
        let want: Vec<&str> = all[CHUNK - 2..CHUNK + 2]
            .iter()
            .map(|h| h.published_path())
            .collect();
        assert_eq!(from, want);
        assert_eq!(hits.iter_from(9001).count(), 0);
        assert_eq!(hits.iter_from(20_000).count(), 0);
        assert_eq!(hits.iter().count(), 9001);
        // narrowed twice, then added to
        let even: Vec<u32> = (0..9001).filter(|i| i % 2 == 0).collect();
        hits.keep_only(&even);
        let quarter: Vec<u32> = (0..even.len() as u32).filter(|i| i % 2 == 0).collect();
        hits.keep_only(&quarter);
        hits.push(all[1].clone());
        assert_eq!(hits.len(), quarter.len() + 1);
        for (k, hit) in hits.iter().enumerate().take(quarter.len()) {
            assert_eq!(hit.published_path(), all[4 * k].published_path());
        }
        assert_eq!(
            hits[quarter.len()].published_path(),
            all[1].published_path()
        );
        assert_eq!(hits.into_chunks().iter().map(Vec::len).sum::<usize>(), 9002);
    }
}
