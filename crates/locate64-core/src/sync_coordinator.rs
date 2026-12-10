//! When a client syncs a Server's Databases by itself (export-sync/09): the
//! decisions of the GUI host's sync coordinator, without I/O.
//!
//! A host marks Databases for syncing (the client config's `synced` tables,
//! some "sync automatically") and tells the coordinator what happened: the
//! GUI started and the Server is reachable, the Server announced "Index
//! updated", the user asked for a sync, a sync ended. Each call answers
//! whether the host starts a sync now. One sync per Database runs at a time;
//! triggers that arrive meanwhile coalesce into one follow-up.

use crate::chunk_sync::SyncEvent;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default)]
struct Marked {
    /// The config marks it; `false` while its last sync still runs after the
    /// mark was removed (the entry goes when that sync ends).
    marked: bool,
    automatic: bool,
    running: bool,
    /// A trigger arrived while the sync ran: sync again after it.
    follow_up: bool,
}

/// Which syncs to start, and when.
#[derive(Clone, Debug, Default)]
pub struct SyncCoordinator {
    databases: BTreeMap<String, Marked>,
}

impl Marked {
    fn new(automatic: bool) -> Marked {
        Marked {
            marked: true,
            automatic,
            running: false,
            follow_up: false,
        }
    }
}

impl SyncCoordinator {
    /// The marked Databases, each with whether it syncs automatically.
    pub fn new(marked: impl IntoIterator<Item = (String, bool)>) -> SyncCoordinator {
        SyncCoordinator {
            databases: marked
                .into_iter()
                .map(|(name, automatic)| (name, Marked::new(automatic)))
                .collect(),
        }
    }

    /// The config now marks `marked`: a Database no longer marked is forgotten,
    /// a newly marked one is known (idle), one that stays keeps its running
    /// sync and takes its new "automatic" flag. Returns the newly marked names.
    pub fn set_marked(&mut self, marked: impl IntoIterator<Item = (String, bool)>) -> Vec<String> {
        let marked: BTreeMap<String, bool> = marked.into_iter().collect();
        // a running sync is not forgotten: re-marking must not start a second one
        self.databases.retain(|name, m| {
            let stays = marked.contains_key(name);
            if !stays {
                m.marked = false;
                m.follow_up = false;
            }
            stays || m.running
        });
        let mut added = Vec::new();
        for (name, automatic) in marked {
            match self.databases.get_mut(&name) {
                Some(m) if m.marked => m.automatic = automatic,
                Some(m) => {
                    m.marked = true;
                    m.automatic = automatic;
                    added.push(name);
                }
                None => {
                    self.databases.insert(name.clone(), Marked::new(automatic));
                    added.push(name);
                }
            }
        }
        added
    }

    /// The GUI started and the Server is reachable: the Databases to sync
    /// now, in name order (those marked "sync automatically" that are idle).
    pub fn start_up(&mut self) -> Vec<String> {
        let names: Vec<String> = self
            .databases
            .iter()
            .filter(|(_, m)| m.automatic)
            .map(|(name, _)| name.clone())
            .collect();
        names
            .into_iter()
            .filter(|name| self.trigger(name))
            .collect()
    }

    /// The Server announced "Index updated" for `database`: whether to sync
    /// it now. Never for a Database that is not marked "sync automatically".
    pub fn index_updated(&mut self, database: &str) -> bool {
        self.databases.get(database).is_some_and(|m| m.automatic) && self.trigger(database)
    }

    /// The user asked to sync `database` (any marked Database): whether to
    /// sync it now.
    pub fn requested(&mut self, database: &str) -> bool {
        self.trigger(database)
    }

    /// A sync ended and swapped its Synced index in: whether to sync again
    /// now, because a trigger arrived while it ran. At most one follow-up
    /// follows however many triggers arrived.
    pub fn finished(&mut self, database: &str) -> bool {
        let Some(m) = self.databases.get_mut(database) else {
            return false;
        };
        m.running = std::mem::take(&mut m.follow_up);
        let again = m.running;
        if !m.marked {
            self.databases.remove(database);
        }
        again
    }

    /// A sync failed. Triggers that arrived meanwhile are dropped with it,
    /// not retried at once against a Server that just failed.
    pub fn failed(&mut self, database: &str) {
        if let Some(m) = self.databases.get_mut(database) {
            *m = Marked {
                running: false,
                follow_up: false,
                ..*m
            };
            if !m.marked {
                self.databases.remove(database);
            }
        }
    }

    /// Whether a sync of `database` runs.
    pub fn is_running(&self, database: &str) -> bool {
        self.databases.get(database).is_some_and(|m| m.running)
    }

    fn trigger(&mut self, database: &str) -> bool {
        let Some(m) = self.databases.get_mut(database).filter(|m| m.marked) else {
            return false;
        };
        if m.running {
            m.follow_up = true;
            false
        } else {
            m.running = true;
            true
        }
    }
}

/// A running sync as a percentage of the bytes it has to fetch, for the
/// Database's row in the sidebar.
#[derive(Clone, Debug, Default)]
pub struct SyncProgress {
    needed: u64,
    fetched: u64,
    said: Option<u8>,
}

impl SyncProgress {
    pub fn new() -> SyncProgress {
        SyncProgress::default()
    }

    /// Takes a [`SyncEvent`]; the new percentage (0 to 100) when it changed.
    pub fn on(&mut self, event: &SyncEvent) -> Option<u8> {
        match event {
            SyncEvent::Planned { needed_bytes, .. } => {
                self.needed = *needed_bytes;
                self.fetched = 0;
                self.said = None;
            }
            SyncEvent::Fetched { bytes } => self.fetched += bytes,
            SyncEvent::Repairing { bytes, .. } => self.needed += bytes,
            SyncEvent::Rejected { .. } | SyncEvent::Swapped { .. } => return None,
        }
        let percent = if self.needed == 0 {
            100
        } else {
            (u128::from(self.fetched.min(self.needed)) * 100 / u128::from(self.needed)) as u8
        };
        (self.said != Some(percent)).then(|| {
            self.said = Some(percent);
            percent
        })
    }
}
