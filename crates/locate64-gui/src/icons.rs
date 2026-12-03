//! OS file-type icons (desktop-integration/06): the cache and the lookup
//! policy, independent of the OS; the OS itself sits behind [`IconBackend`].
//!
//! * Type icons are cached by (type, size, colour scheme): one backend lookup
//!   per type however many rows show it.
//! * Per-file icons (the extensions the platform declares in
//!   [`DesktopPlatform::per_file_icon_extensions`]: `.exe`, `.ico`, `.lnk`,
//!   `.desktop`, `.app` where the OS has such icons) are looked
//!   up only for Hits of a local Database whose file exists, and cached by
//!   (path, mtime, size). A server Hit only ever gets its type icon.
//! * Per-file lookups touch the file and run on a thread of their own, so a
//!   hung network mount cannot hold up the type icons.
//! * [`IconService::lookup`] never blocks: a miss queues the lookup on a
//!   worker thread and returns `None` (the caller shows the bundled icon)
//!   until the icon is ready; a failed lookup stays `None`, so the bundled
//!   icon is the fallback and the failure is not retried.
//!
//! The OS side is [`DesktopPlatform::icon_for`]: freedesktop icon theme +
//! shared-mime-info on Linux ([`freedesktop`]), the shell image lists on Windows
//! (not theme-aware). macOS is not implemented: the default `icon_for` reports
//! "unavailable" there and every row keeps the bundled icon.

use crate::desktop::DesktopPlatform;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};

#[cfg(target_os = "linux")]
pub mod freedesktop;

/// The pixel size of the icon in a table row.
pub const ROW_ICON_SIZE: u32 = 16;

/// Sizes icons are looked up at, so that dragging the thumbnail slider does
/// not fill the cache with a size per pixel.
const ICON_SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

/// More entries than this and the cache starts over.
const MAX_ENTRIES: usize = 4096;

/// The lookup size for an icon shown `wanted` pixels wide.
pub fn icon_size_for(wanted: u32) -> u32 {
    ICON_SIZES
        .into_iter()
        .find(|s| *s >= wanted)
        .unwrap_or(ICON_SIZES[ICON_SIZES.len() - 1])
}

/// A decoded icon: straight RGBA, 8 bits per channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// What a type icon is looked up by.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TypeKey {
    Folder,
    /// A lower-case extension, without the dot.
    Extension(String),
    /// A file without an extension.
    Plain,
}

/// What [`DesktopPlatform::icon_for`] is asked for.
#[derive(Clone, Copy, Debug)]
pub enum IconTarget<'a> {
    /// The icon of a type.
    Type(&'a TypeKey),
    /// The icon of this very file (a local file that exists).
    File(&'a Path),
}

/// A Hit to show an icon for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconRequest {
    pub name: String,
    pub is_dir: bool,
    /// The file on this machine, for a Hit of a local Database; with its
    /// modification time (the cache key of a per-file icon). `None` for a
    /// server Hit.
    pub local: Option<(PathBuf, i64)>,
}

impl IconRequest {
    /// A Hit of a Server's Database: only its type icon.
    pub fn server(name: &str, is_dir: bool) -> IconRequest {
        IconRequest {
            name: name.to_string(),
            is_dir,
            local: None,
        }
    }

    /// A Hit of a local Database at `path`, modified at `mtime`.
    pub fn local(name: &str, is_dir: bool, path: PathBuf, mtime: i64) -> IconRequest {
        IconRequest {
            name: name.to_string(),
            is_dir,
            local: Some((path, mtime)),
        }
    }

    fn extension(&self) -> Option<String> {
        locate64_core::name_extension(&self.name).map(str::to_lowercase)
    }

    /// The type icon key. A folder is a folder whatever its name, except
    /// that on macOS an `.app` bundle has the type icon of `.app`.
    pub fn type_key(&self) -> TypeKey {
        match self.extension() {
            Some(ext) if self.is_dir && !(cfg!(target_os = "macos") && ext == "app") => {
                TypeKey::Folder
            }
            Some(ext) => TypeKey::Extension(ext),
            None if self.is_dir => TypeKey::Folder,
            None => TypeKey::Plain,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    Type(TypeKey, u32),
    File(PathBuf, i64, u32),
}

enum Slot {
    Pending,
    Ready(Arc<IconImage>),
    Failed,
}

struct Job {
    key: Key,
    dark: bool,
}

struct State {
    slots: HashMap<Key, Slot>,
    dark: bool,
}

struct Inner {
    /// The extensions whose icon is per file, as the platform declares.
    per_file_extensions: &'static [&'static str],
    state: Mutex<State>,
    on_ready: Box<dyn Fn() + Send + Sync>,
}

fn lock(m: &Mutex<State>) -> MutexGuard<'_, State> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The icon cache with its worker threads. Share one for the whole window.
pub struct IconService {
    inner: Arc<Inner>,
    type_jobs: Sender<Job>,
    file_jobs: Sender<Job>,
}

impl IconService {
    /// `make_platform` is called once on each of the two worker threads (the
    /// platform need not be `Send`). `on_ready` is called from a worker
    /// thread after each lookup finishes (found or not); it should only wake
    /// the UI.
    pub fn new<P: DesktopPlatform + 'static>(
        make_platform: impl Fn() -> P + Send + Sync + 'static,
        on_ready: impl Fn() + Send + Sync + 'static,
    ) -> IconService {
        let inner = Arc::new(Inner {
            per_file_extensions: P::per_file_icon_extensions(),
            state: Mutex::new(State {
                slots: HashMap::new(),
                dark: false,
            }),
            on_ready: Box::new(on_ready),
        });
        let make = Arc::new(make_platform);
        let spawn = || {
            let (jobs, queue) = channel::<Job>();
            let worker = inner.clone();
            let make = make.clone();
            std::thread::spawn(move || {
                let platform = make();
                for job in queue {
                    worker.run(&platform, job);
                }
            });
            jobs
        };
        IconService {
            type_jobs: spawn(),
            file_jobs: spawn(),
            inner,
        }
    }

    /// The icon for `request` at `size` (see [`icon_size_for`]), if it is
    /// ready. Never blocks.
    pub fn lookup(&self, request: &IconRequest, size: u32) -> Option<Arc<IconImage>> {
        let type_key = request.type_key();
        let type_icon = self.slot(Key::Type(type_key, size));
        let per_file = match (&request.local, request.type_key()) {
            (Some((path, mtime)), TypeKey::Extension(ext))
                if self.inner.per_file_extensions.contains(&ext.as_str()) =>
            {
                Some((path, *mtime))
            }
            _ => None,
        };
        match per_file {
            Some((path, mtime)) => {
                let key = Key::File(path.clone(), mtime, size);
                self.slot(key).or(type_icon)
            }
            None => type_icon,
        }
    }

    /// How many entries the cache holds (bounded; for tests).
    #[doc(hidden)]
    pub fn cached_entries(&self) -> usize {
        lock(&self.inner.state).slots.len()
    }

    /// The colour scheme changed: icons are looked up again for it.
    pub fn set_dark(&self, dark: bool) {
        let mut state = lock(&self.inner.state);
        if state.dark != dark {
            state.dark = dark;
            state.slots.clear();
        }
    }

    /// The ready icon of `key`, queueing its lookup when it was never asked for.
    fn slot(&self, key: Key) -> Option<Arc<IconImage>> {
        let dark;
        {
            let mut state = lock(&self.inner.state);
            match state.slots.get(&key) {
                Some(Slot::Ready(icon)) => return Some(icon.clone()),
                Some(Slot::Pending | Slot::Failed) => return None,
                None => {}
            }
            if state.slots.len() >= MAX_ENTRIES {
                // Drop the icons first (failures are cheap to keep, so that
                // they are not retried); when failures fill the cache too,
                // start over. Either way the scan is rare: it runs once per
                // MAX_ENTRIES new keys, not on every insert.
                state.slots.retain(|_, s| !matches!(s, Slot::Ready(_)));
                if state.slots.len() >= MAX_ENTRIES / 2 {
                    state.slots.clear();
                }
            }
            state.slots.insert(key.clone(), Slot::Pending);
            dark = state.dark;
        }
        let jobs = match key {
            Key::Type(..) => &self.type_jobs,
            Key::File(..) => &self.file_jobs,
        };
        let _ = jobs.send(Job { key, dark });
        None
    }
}

impl Inner {
    fn run(&self, platform: &dyn DesktopPlatform, job: Job) {
        let icon = match &job.key {
            Key::Type(type_key, size) => {
                platform.icon_for(IconTarget::Type(type_key), *size, job.dark)
            }
            Key::File(path, _, size) => {
                // Only a file that is there has an icon of its own.
                std::fs::metadata(path)
                    .ok()
                    .and_then(|_| platform.icon_for(IconTarget::File(path), *size, job.dark))
            }
        };
        {
            let mut state = lock(&self.state);
            // A scheme change while the lookup ran dropped the slot: the
            // result is for the old scheme.
            if state.dark == job.dark && state.slots.contains_key(&job.key) {
                let slot = match icon {
                    Some(icon) => Slot::Ready(Arc::new(icon)),
                    None => Slot::Failed,
                };
                state.slots.insert(job.key, slot);
            }
        }
        (self.on_ready)();
    }
}
