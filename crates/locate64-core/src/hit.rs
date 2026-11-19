use crate::index::{Entry, EntryKind, last_segment};

/// An Entry that matches a Query: the public view every client renders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    entry: Entry,
    name: String,
}

impl Hit {
    pub(crate) fn new(entry: Entry) -> Hit {
        let name = last_segment(&entry.published_path).to_string();
        Hit { entry, name }
    }

    /// The Published path.
    pub fn published_path(&self) -> &str {
        &self.entry.published_path
    }

    /// The last path segment (`/` for a filesystem root).
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn kind(&self) -> EntryKind {
        self.entry.kind
    }

    /// Size in bytes for files; `None` for other types.
    pub fn size(&self) -> Option<u64> {
        (self.entry.kind == EntryKind::File).then_some(self.entry.size)
    }

    /// Modified time in seconds since the Unix epoch.
    pub fn mtime(&self) -> i64 {
        self.entry.mtime
    }
}
