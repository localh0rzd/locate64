use crate::index::{Entry, EntryFlags, EntryKind, FolderTotals, last_segment};

/// An Entry that matches a Query: the public view every client renders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    entry: Entry,
    name: String,
    /// Directories only.
    folder: Option<FolderTotals>,
}

impl Hit {
    pub(crate) fn new(entry: Entry, folder: Option<FolderTotals>) -> Hit {
        let name = last_segment(&entry.published_path).to_string();
        Hit {
            entry,
            name,
            folder,
        }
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

    /// Folder size in bytes (apparent size of every Entry beneath the
    /// directory, at any depth); `None` for files and symlinks.
    pub fn folder_size(&self) -> Option<u64> {
        self.folder.map(|t| t.size)
    }

    /// Number of Entries beneath the directory at any depth, excluding the
    /// directory itself; `None` for files and symlinks.
    pub fn entry_count(&self) -> Option<u64> {
        self.folder.map(|t| t.entry_count)
    }

    /// Modified time in seconds since the Unix epoch.
    pub fn mtime(&self) -> i64 {
        self.entry.mtime
    }

    /// Birth time in seconds since the Unix epoch; `None` where the OS did not provide one.
    pub fn btime(&self) -> Option<i64> {
        self.entry.btime
    }

    pub fn flags(&self) -> EntryFlags {
        self.entry.flags
    }
}
