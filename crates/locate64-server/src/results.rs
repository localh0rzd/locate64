//! Sorted search results kept for a short time so that later pages come from
//! the same Index versions as the first.
use crate::access::Visibility;
use locate64_core::Hit;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Hits per page of a Server search.
pub const PAGE_SIZE: usize = 1000;

/// The Hits as the API shows them.
pub fn hits_json(hits: &[Hit]) -> Result<Vec<Value>, serde_json::Error> {
    hits.iter()
        .map(|h| serde_json::to_value(h.json_view()))
        .collect()
}

/// What a User may see of each Database.
pub type VisibleSet = HashMap<String, Visibility>;

/// One finished search: every retained Hit in order, with what the pages say
/// about it.
pub struct StoredResult {
    pub owner: String,
    pub hits: Vec<Hit>,
    /// Hits in `hits`. When `capped` this is a lower bound ("N+"): the real
    /// number of Hits is larger.
    pub total: usize,
    pub capped: bool,
    pub warnings: Vec<Value>,
    pub index_versions: Value,
    /// What the owner could see of each searched Database. A page is served
    /// only while this still holds, so a revoked rule ends the result.
    pub visibility: VisibleSet,
}

impl StoredResult {
    /// Whether every Hit is here: nothing capped, nothing unsearchable.
    pub fn complete(&self) -> bool {
        self.warnings.is_empty() && !self.capped
    }

    /// The page starting at `offset` (an offset past the end gives an empty
    /// page), as the API returns it.
    pub fn page(&self, id: &str, offset: usize) -> Result<Value, serde_json::Error> {
        let start = offset.min(self.hits.len());
        let end = start.saturating_add(PAGE_SIZE).min(self.hits.len());
        let hits = hits_json(&self.hits[start..end])?;
        Ok(json!({
            "result_id": id,
            "offset": start,
            "hits": hits,
            // a lower bound ("N+") when `capped`
            "total": self.total,
            "capped": self.capped,
            "complete": self.complete(),
            "warnings": self.warnings,
            "index_versions": self.index_versions,
        }))
    }
}

struct Slot {
    result: Arc<StoredResult>,
    expires_at: u64,
    last_used: u64,
}

struct Slots {
    tick: u64,
    held_hits: usize,
    map: HashMap<String, Slot>,
}

impl Slots {
    fn remove(&mut self, id: &str) {
        if let Some(slot) = self.map.remove(id) {
            self.held_hits -= slot.result.hits.len();
        }
    }
}

/// Results by id. A result lives `ttl` after its creation; the Hits of all
/// kept results together stay within `max_stored_hits`, the least recently
/// read results going first.
pub struct ResultStore {
    ttl: u64,
    max_stored_hits: usize,
    slots: Mutex<Slots>,
}

impl ResultStore {
    pub fn new(ttl: Duration, max_stored_hits: usize) -> ResultStore {
        ResultStore {
            ttl: ttl.as_secs(),
            max_stored_hits,
            slots: Mutex::new(Slots {
                tick: 0,
                held_hits: 0,
                map: HashMap::new(),
            }),
        }
    }

    /// Keeps `result` under `id`, unless it alone exceeds the budget; says
    /// whether it was kept.
    pub fn insert(&self, id: String, result: StoredResult, now: u64) -> bool {
        let size = result.hits.len();
        if size > self.max_stored_hits {
            return false;
        }
        let mut s = self.slots.lock().unwrap();
        let expired: Vec<String> = s
            .map
            .iter()
            .filter(|(_, slot)| slot.expires_at <= now)
            .map(|(k, _)| k.clone())
            .collect();
        for k in expired {
            s.remove(&k);
        }
        while s.held_hits + size > self.max_stored_hits {
            let oldest = s
                .map
                .iter()
                .min_by_key(|(_, slot)| slot.last_used)
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => s.remove(&k),
                None => break,
            }
        }
        s.tick += 1;
        let last_used = s.tick;
        s.held_hits += size;
        s.map.insert(
            id,
            Slot {
                result: Arc::new(result),
                expires_at: now.saturating_add(self.ttl),
                last_used,
            },
        );
        true
    }

    /// The result, if it is still held. A result belonging to another User
    /// is as good as absent.
    pub fn get(&self, id: &str, owner: &str, now: u64) -> Option<Arc<StoredResult>> {
        let mut s = self.slots.lock().unwrap();
        s.tick += 1;
        let tick = s.tick;
        let slot = s.map.get_mut(id)?;
        if slot.expires_at <= now {
            s.remove(id);
            return None;
        }
        if slot.result.owner != owner {
            return None;
        }
        slot.last_used = tick;
        Some(slot.result.clone())
    }

    pub fn remove(&self, id: &str) {
        self.slots.lock().unwrap().remove(id);
    }
}
