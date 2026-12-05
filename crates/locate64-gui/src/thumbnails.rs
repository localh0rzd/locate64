//! Thumbnail policy and executor (content-access/08).
//!
//! [`decide`] is a pure function: from a Hit's source, the `content` grant,
//! what the filesystem probe found out about the local file, the size limit
//! of its mount, the slow-link toggle and the OS thumbnailers this machine
//! has, it picks where the thumbnail comes from. [`Executor`] probes, carries
//! the decision out through [`Backends`], caches built-in results on disk and
//! keeps network-class generation to [`NETWORK_CONCURRENCY`] at a time.
//!
//! Rules (stories 39-49):
//!
//! * A Server Hit with `content` is thumbnailed by the Server, never read
//!   locally (and never probed).
//! * Otherwise the Hit needs a path on this machine: a local Hit's own, or
//!   the remapped path of a Server Hit without `content`. Without one it
//!   gets an icon.
//! * Local disk: an OS thumbnailer when one is available, else the built-in
//!   generator (also when the OS thumbnailer has none).
//! * Network mount (and a filesystem that could not be classified, which is
//!   treated as one): never an OS thumbnailer, the built-in generator only
//!   for a file at or below the mount's limit, and an icon with the slow-link
//!   toggle on.
//!
//! One [`Executor`] must serve the whole GUI: the search window and the
//! Preview pane share it, or the network-class limit of two would apply per
//! caller instead of per machine.

pub use locate64_core::settings_window::ThumbnailSettings;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(unix)]
pub mod freedesktop;
#[cfg(windows)]
mod windows_shell;

/// How long an OS thumbnailer may take before it counts as having none.
pub(crate) const OS_THUMBNAIL_TIMEOUT: Duration = Duration::from_secs(15);

/// Most network-class thumbnails generated at the same time.
pub const NETWORK_CONCURRENCY: usize = 2;

/// How long a read mount table is trusted by [`SystemFsProbe`].
const MOUNTS_TTL: Duration = Duration::from_secs(30);

/// What kind of filesystem a local path is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsKind {
    Local,
    /// A network mount (NFS, SMB, ...): reads are slow and shared.
    Network,
    /// The probe could not tell. Policy treats it as [`FsKind::Network`].
    Unknown,
}

/// What a probe found out about a path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsInfo {
    pub kind: FsKind,
    /// The mount the path is on, the key of the per-mount size limits. For a
    /// bind mount it is the target path, so an override is written for that.
    pub mount: String,
}

/// Looks at the filesystem under a path.
///
/// May block: a `statfs` on a hung NFS mount can take minutes. The
/// [`Executor`] runs on a worker thread, so only that thread waits, but it
/// is then not available to other thumbnails; the hang handling of
/// `exists.rs` is not reused here.
pub trait FsKindProbe: Send + Sync {
    fn probe(&self, path: &str) -> FsInfo;
}

/// An OS thumbnail system that is available on this machine (the backends are
/// content-access/09).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OsThumbnailer {
    /// Windows shell thumbnail cache.
    WindowsShell,
    /// macOS QuickLook.
    QuickLook,
    /// freedesktop thumbnail cache and thumbnailers.
    Freedesktop,
}

/// Where a Hit comes from (CONTEXT.md: Source).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A local Database.
    Local,
    /// A Database on a Server.
    Server {
        server: String,
        database: String,
        /// The signed-in User has the `content` Permission.
        has_content: bool,
    },
}

/// A Hit to thumbnail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub source: Source,
    /// The Published path (what the Server is asked for).
    pub published_path: String,
    /// The path on this machine: a local Hit's own, or the Remap result of a
    /// Server Hit a rule matches. `None` for a Server Hit no rule matches.
    pub local_path: Option<String>,
    /// Only files have thumbnails.
    pub is_file: bool,
    pub size: Option<u64>,
    /// Modification time. With the size it is the cache key: a Hit lacking
    /// either is not cached.
    pub modified: Option<SystemTime>,
}

/// How a thumbnail is to be produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Ask the Server.
    Server,
    OsThumbnailer(OsThumbnailer),
    /// The built-in generator; `network` marks the network class (limited
    /// concurrency).
    BuiltIn {
        network: bool,
    },
    /// No thumbnail: the caller shows the file type icon.
    IconOnly,
}

/// How a Server answered a request for a Server Hit's content
/// (content-access/15): what it says about the `content` grant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    /// It served content, or said "granted, nothing to show" (204).
    Granted,
    /// It refused: no `content` Permission (403).
    Refused,
    /// No connection, or an answer that says nothing about the grant (401,
    /// 404, 429, 5xx ...).
    Unknown,
}

impl Asked {
    /// Whether a remapped Server Hit's own file may be read after this answer
    /// (the Remap policy of [`decide`]'s callers): a Server that granted
    /// `content` is the only source, so its "nothing to show" keeps the icon
    /// or notice.
    pub fn allows_local_read(self) -> bool {
        self != Asked::Granted
    }
}

impl From<&crate::server::ThumbnailAnswer> for Asked {
    fn from(answer: &crate::server::ThumbnailAnswer) -> Asked {
        use crate::server::ThumbnailAnswer as A;
        match answer {
            A::Image(_) | A::GrantedNothing => Asked::Granted,
            A::Refused => Asked::Refused,
            A::Failed(_) | A::Unreachable => Asked::Unknown,
        }
    }
}

/// Whether [`decide`] needs [`FsInfo`] for `request`: it is read locally.
pub fn needs_fs_info(request: &Request) -> bool {
    !matches!(
        request.source,
        Source::Server {
            has_content: true,
            ..
        }
    ) && request.local_path.is_some()
        && request.is_file
}

/// Picks the thumbnail source for `request`. `fs` is the probe's answer for
/// the local path (see [`needs_fs_info`]); `None` means it could not be
/// asked and counts as [`FsKind::Unknown`].
pub fn decide(
    request: &Request,
    settings: &ThumbnailSettings,
    fs: Option<&FsInfo>,
    os_thumbnailers: &[OsThumbnailer],
) -> Decision {
    if !needs_fs_info(request) {
        return match request.source {
            Source::Server {
                has_content: true, ..
            } => Decision::Server,
            _ => Decision::IconOnly,
        };
    }
    let (kind, mount) = fs.map_or((FsKind::Unknown, ""), |i| (i.kind, i.mount.as_str()));
    match kind {
        FsKind::Local => match os_thumbnailers.first() {
            Some(os) => Decision::OsThumbnailer(*os),
            None => Decision::BuiltIn { network: false },
        },
        FsKind::Network | FsKind::Unknown => {
            if settings.slow_link {
                return Decision::IconOnly;
            }
            match request.size {
                Some(size) if size <= settings.limit_bytes(mount) => {
                    Decision::BuiltIn { network: true }
                }
                _ => Decision::IconOnly,
            }
        }
    }
}

/// An encoded thumbnail image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub bytes: Vec<u8>,
}

/// The things that make thumbnails. Each returns `None` for "none".
pub trait Backends: Send + Sync {
    fn server(&self, server: &str, database: &str, path: &str, bucket: u32) -> Option<Image>;
    fn os(&self, which: OsThumbnailer, path: &str, bucket: u32) -> Option<Image>;
    fn built_in(&self, path: &str, bucket: u32) -> Option<Image>;
}

/// The OS thumbnail systems of this machine (content-access/09), for the
/// `os` method of a [`Backends`] implementation. Every call blocks (files,
/// subprocesses), so call from the worker thread running the [`Executor`];
/// it is `Send + Sync` and keeps no state between calls.
///
/// * Linux and other Unix: [`freedesktop::Freedesktop`].
/// * Windows: the shell's `IShellItemImageFactory::GetImage` with
///   `SIIGBF_THUMBNAILONLY` ([`OsThumbnailer::WindowsShell`]).
/// * macOS (QuickLook `QLThumbnailGenerator`) is not implemented (wontfix):
///   it reports "unavailable" and the Executor falls back to the built-in
///   generator.
#[derive(Clone, Debug)]
pub struct OsBackends {
    #[cfg(unix)]
    freedesktop: freedesktop::Freedesktop,
}

impl OsBackends {
    /// Reads the XDG variables once.
    pub fn from_env() -> OsBackends {
        OsBackends {
            #[cfg(unix)]
            freedesktop: freedesktop::Freedesktop::from_env(),
        }
    }

    /// The OS thumbnailers worth passing to [`Executor::new`].
    pub fn available(&self) -> Vec<OsThumbnailer> {
        #[cfg(all(unix, not(target_os = "macos")))]
        if self.freedesktop.is_available() {
            return vec![OsThumbnailer::Freedesktop];
        }
        #[cfg(windows)]
        return vec![OsThumbnailer::WindowsShell];
        #[cfg(not(windows))]
        Vec::new()
    }

    /// A thumbnail of the file at `path` of about `bucket` pixels, or `None`
    /// when `which` has none (or is not available here).
    pub fn thumbnail(&self, which: OsThumbnailer, path: &str, bucket: u32) -> Option<Image> {
        match which {
            #[cfg(unix)]
            OsThumbnailer::Freedesktop => self.freedesktop.thumbnail(path, bucket),
            #[cfg(windows)]
            OsThumbnailer::WindowsShell => windows_shell::thumbnail(path, bucket),
            _ => {
                let _ = (path, bucket);
                None
            }
        }
    }
}

/// What a view of a Hit shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Image(Image),
    IconOnly,
}

/// Counting gate for network-class generation.
struct Gate {
    running: Mutex<usize>,
    freed: Condvar,
}

struct Permit<'a>(&'a Gate);

impl Gate {
    fn enter(&self) -> Permit<'_> {
        let mut running = lock(&self.running);
        while *running >= NETWORK_CONCURRENCY {
            running = self.freed.wait(running).unwrap_or_else(|e| e.into_inner());
        }
        *running += 1;
        Permit(self)
    }
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        *lock(&self.0.running) -= 1;
        self.0.freed.notify_one();
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Carries out [`decide`]. [`Executor::thumbnail`] blocks: run it on a worker
/// thread, never the UI thread. Share one Executor (see the module docs).
pub struct Executor<B, P> {
    backends: B,
    probe: P,
    settings: Mutex<ThumbnailSettings>,
    os_thumbnailers: Vec<OsThumbnailer>,
    cache_dir: PathBuf,
    network: Gate,
}

impl<B: Backends, P: FsKindProbe> Executor<B, P> {
    /// Removes temporary files an earlier run left in `cache_dir`.
    pub fn new(
        backends: B,
        probe: P,
        settings: ThumbnailSettings,
        os_thumbnailers: Vec<OsThumbnailer>,
        cache_dir: PathBuf,
    ) -> Self {
        remove_orphans(&cache_dir);
        Executor {
            backends,
            probe,
            settings: Mutex::new(settings),
            os_thumbnailers,
            cache_dir,
            network: Gate {
                running: Mutex::new(0),
                freed: Condvar::new(),
            },
        }
    }

    /// Replaces the settings (a config reload); the concurrency gate and the
    /// work in flight are untouched.
    pub fn set_settings(&self, settings: ThumbnailSettings) {
        *lock(&self.settings) = settings;
    }

    /// The thumbnail of `request` at `bucket` pixels (see `locate64_core::thumbnail_bucket_for`).
    pub fn thumbnail(&self, request: &Request, bucket: u32) -> Outcome {
        let settings = lock(&self.settings).clone();
        let path = request.local_path.as_deref().unwrap_or_default();
        let fs = needs_fs_info(request).then(|| self.probe.probe(path));
        let decision = decide(request, &settings, fs.as_ref(), &self.os_thumbnailers);
        let image = match decision {
            Decision::IconOnly => None,
            Decision::Server => match &request.source {
                Source::Server {
                    server, database, ..
                } => self
                    .backends
                    .server(server, database, &request.published_path, bucket),
                Source::Local => None,
            },
            // the same cache and key as the built-in generator: the OS
            // thumbnailer may run a subprocess, and a repeat view must not
            Decision::OsThumbnailer(which) => self.cached(request, path, bucket, false, || {
                self.backends
                    .os(which, path, bucket)
                    .or_else(|| self.backends.built_in(path, bucket))
            }),
            Decision::BuiltIn { network } => self.cached(request, path, bucket, network, || {
                self.backends.built_in(path, bucket)
            }),
        };
        image.map_or(Outcome::IconOnly, Outcome::Image)
    }

    /// `make`'s image, kept in the cache (see [`Executor::cache_path`]); a
    /// cached one is returned without calling `make`.
    fn cached(
        &self,
        request: &Request,
        path: &str,
        bucket: u32,
        network: bool,
        make: impl FnOnce() -> Option<Image>,
    ) -> Option<Image> {
        let cached = self.cache_path(request, path, bucket);
        if let Some(cached) = &cached
            && let Ok(bytes) = std::fs::read(cached)
        {
            return Some(Image { bytes });
        }
        let _permit = network.then(|| self.network.enter());
        let image = make()?;
        if let Some(cached) = &cached {
            // a cache that cannot be written only costs the next view
            let _ = crate::fsio::write_atomic(cached, &image.bytes);
        }
        Some(image)
    }

    /// `None` when the file has no known size or modification time: it could
    /// not be told from a changed one.
    fn cache_path(&self, request: &Request, path: &str, bucket: u32) -> Option<PathBuf> {
        let size = request.size?;
        let age = request.modified?.duration_since(UNIX_EPOCH).ok()?;
        let mut hash = Sha256::new();
        hash.update(path.as_bytes());
        hash.update([0]);
        hash.update(bucket.to_le_bytes());
        hash.update(size.to_le_bytes());
        hash.update(age.as_secs().to_le_bytes());
        hash.update(age.subsec_nanos().to_le_bytes());
        let name: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        Some(self.cache_dir.join(name))
    }
}

/// Deletes `*.tmp.*` files (a write that never finished) in `dir`.
fn remove_orphans(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().contains(".tmp.") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The mounts of a Linux `/proc/self/mountinfo`: mount point and fstype.
#[derive(Clone, Debug, Default)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
struct Mounts {
    /// Longest mount point first.
    entries: Vec<(String, String)>,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
impl Mounts {
    fn from_mountinfo(text: &str) -> Mounts {
        let mut entries: Vec<(String, String)> = text
            .lines()
            .filter_map(|line| {
                let mount = crate::exists::unescape_octal(line.split(' ').nth(4)?);
                let (_, after) = line.split_once(" - ")?;
                Some((mount, after.split(' ').next()?.to_string()))
            })
            .collect();
        entries.sort_by_key(|(m, _)| std::cmp::Reverse(m.len()));
        Mounts { entries }
    }

    /// The mount point and fstype of the longest mount containing `path`.
    fn lookup(&self, path: &str) -> Option<(&str, &str)> {
        self.entries
            .iter()
            .find(|(mount, _)| {
                let m = mount.trim_end_matches('/');
                path == mount
                    || path
                        .strip_prefix(m)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
            .map(|(m, t)| (m.as_str(), t.as_str()))
    }
}

/// The Linux `statfs` magic of FUSE (sshfs, rclone, ... and ntfs-3g).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const FUSE_MAGIC: u64 = 0x6573_5546;

/// What a Linux `statfs` `f_type` and the mount's fstype say. `fuseblk`
/// (a FUSE driver on a block device: ntfs-3g, exfat) is local, any other
/// FUSE (`fuse.sshfs`, ...) is network.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn linux_kind(magic: u64, fstype: Option<&str>) -> FsKind {
    let magic = magic & 0xFFFF_FFFF;
    if magic == FUSE_MAGIC {
        return if fstype == Some("fuseblk") {
            FsKind::Local
        } else {
            FsKind::Network
        };
    }
    let network = matches!(
        magic,
        0x6969 // NFS
        | 0x517B // SMB
        | 0xFF53_4D42 // CIFS
        | 0xFE53_4D42 // SMB2
        | 0x7375_7245 // Coda
        | 0x5346_414F // AFS
        | 0x6B41_4653 // kAFS
        | 0x0102_1997 // 9P
        | 0x00C3_6400 // Ceph
        | 0x0BD0_0BD0 // Lustre
        | 0x4750_4653 // GPFS
        | 0x2003_0528 // OrangeFS
        | 0x564C // NCP
    );
    if network {
        FsKind::Network
    } else {
        FsKind::Local
    }
}

#[cfg(unix)]
fn statfs(path: &str) -> Option<libc::statfs> {
    let c = std::ffi::CString::new(path).ok()?;
    let mut st = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: `c` is NUL-terminated and `st` is a valid out buffer.
    let rc = unsafe { libc::statfs(c.as_ptr(), st.as_mut_ptr()) };
    // SAFETY: statfs filled the struct when it returned 0.
    (rc == 0).then(|| unsafe { st.assume_init() })
}

/// The real [`FsKindProbe`]. On Linux it keeps the mount table for a while
/// instead of reading it for every thumbnail.
#[derive(Default)]
pub struct SystemFsProbe {
    mounts: Mutex<Option<(Instant, Mounts)>>,
}

impl FsKindProbe for SystemFsProbe {
    fn probe(&self, path: &str) -> FsInfo {
        self.probe_system(path)
    }
}

impl SystemFsProbe {
    #[cfg(target_os = "linux")]
    fn probe_system(&self, path: &str) -> FsInfo {
        let (mount, fstype) = {
            let mut cache = lock(&self.mounts);
            if cache
                .as_ref()
                .is_none_or(|(at, _)| at.elapsed() > MOUNTS_TTL)
                && let Ok(text) = std::fs::read_to_string("/proc/self/mountinfo")
            {
                *cache = Some((Instant::now(), Mounts::from_mountinfo(&text)));
            }
            cache
                .as_ref()
                .and_then(|(_, m)| m.lookup(path))
                .map(|(m, t)| (m.to_string(), t.to_string()))
                .unzip()
        };
        let kind = statfs(path).map_or(FsKind::Unknown, |st| {
            linux_kind(st.f_type as u64, fstype.as_deref())
        });
        FsInfo {
            kind,
            mount: mount.unwrap_or_else(|| crate::exists::prefix_of(path)),
        }
    }

    #[cfg(any(target_os = "macos", target_os = "freebsd"))]
    fn probe_system(&self, path: &str) -> FsInfo {
        let _ = (&self.mounts, MOUNTS_TTL);
        let kind = statfs(path).map_or(FsKind::Unknown, |st| {
            if (st.f_flags as u64) & (libc::MNT_LOCAL as u64) != 0 {
                FsKind::Local
            } else {
                FsKind::Network
            }
        });
        FsInfo {
            kind,
            mount: crate::exists::prefix_of(path),
        }
    }

    #[cfg(windows)]
    fn probe_system(&self, path: &str) -> FsInfo {
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        use windows_sys::Win32::System::WindowsProgramming::{
            DRIVE_NO_ROOT_DIR, DRIVE_REMOTE, DRIVE_UNKNOWN,
        };
        let _ = (&self.mounts, MOUNTS_TTL);
        let mount = crate::exists::prefix_of(path);
        let kind = if path.starts_with(r"\\") && !path.starts_with(r"\\?\") {
            FsKind::Network
        } else {
            let root: Vec<u16> = mount
                .encode_utf16()
                .chain(std::iter::once(u16::from(b'\\')))
                .chain(std::iter::once(0))
                .collect();
            // SAFETY: `root` is NUL-terminated.
            match unsafe { GetDriveTypeW(root.as_ptr()) } {
                DRIVE_REMOTE => FsKind::Network,
                DRIVE_UNKNOWN | DRIVE_NO_ROOT_DIR => FsKind::Unknown,
                _ => FsKind::Local,
            }
        };
        FsInfo { kind, mount }
    }

    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        target_os = "freebsd",
        windows
    )))]
    fn probe_system(&self, path: &str) -> FsInfo {
        let _ = (&self.mounts, MOUNTS_TTL);
        FsInfo {
            kind: FsKind::Unknown,
            mount: crate::exists::prefix_of(path),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};

    /// A 1x1 PNG.
    pub(crate) const TINY_PNG: &[u8] = b"\x89\x50\x4e\x47\x0d\x0a\x1a\x0a\x00\x00\x00\x0d\x49\x48\x44\x52\x00\x00\x00\x01\x00\x00\x00\x01\x08\x02\x00\x00\x00\x90\x77\x53\xde\x00\x00\x00\x0c\x49\x44\x41\x54\x78\x9c\x63\xf8\xcf\xc0\x00\x00\x03\x01\x01\x00\xc9\xfe\x92\xef\x00\x00\x00\x00\x49\x45\x4e\x44\xae\x42\x60\x82";

    #[test]
    fn os_backends_are_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<OsBackends>();
    }

    /// CI smoke test: the system thumbnailer, asked about a PNG, answers
    /// with an image or says it has none; it never fails or hangs.
    #[test]
    fn system_os_thumbnailer_gives_an_image_or_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("smoke.png");
        std::fs::write(&png, TINY_PNG).unwrap();
        let os = OsBackends::from_env();
        for which in os.available() {
            if let Some(image) = os.thumbnail(which, png.to_str().unwrap(), 128) {
                // it decodes, and fits the bucket
                let decoded = locate64_core::content::thumbnail(
                    std::io::Cursor::new(&image.bytes),
                    u32::MAX,
                    &locate64_core::content::ThumbnailLimits::default(),
                )
                .expect("the OS thumbnail decodes");
                assert!(decoded.width.max(decoded.height) <= 128);
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_lists_the_shell_thumbnailer() {
        assert_eq!(
            OsBackends::from_env().available(),
            vec![OsThumbnailer::WindowsShell]
        );
    }

    const MB: u64 = 1 << 20;
    const WAIT: Duration = Duration::from_secs(10);

    /// Paths by prefix: `/net/...` is on mount `/net` (network), `/fast/...`
    /// on `/fast` (network), `/odd/...` unknown, everything else local.
    fn info_of(path: &str) -> FsInfo {
        let (kind, mount) = if path.starts_with("/net/") {
            (FsKind::Network, "/net")
        } else if path.starts_with("/fast/") {
            (FsKind::Network, "/fast")
        } else if path.starts_with("/odd/") {
            (FsKind::Unknown, "/odd")
        } else {
            (FsKind::Local, "/")
        };
        FsInfo {
            kind,
            mount: mount.into(),
        }
    }

    #[derive(Clone, Default)]
    struct FakeProbe(Arc<AtomicUsize>);

    impl FsKindProbe for FakeProbe {
        fn probe(&self, path: &str) -> FsInfo {
            self.0.fetch_add(1, Ordering::SeqCst);
            info_of(path)
        }
    }

    fn at(secs: u64) -> Option<SystemTime> {
        Some(UNIX_EPOCH + Duration::new(secs, 100))
    }

    fn local(path: &str, size: u64) -> Request {
        Request {
            source: Source::Local,
            published_path: path.into(),
            local_path: Some(path.into()),
            is_file: true,
            size: Some(size),
            modified: at(1),
        }
    }

    fn server(content: bool, local_path: Option<&str>, size: u64) -> Request {
        Request {
            source: Source::Server {
                server: "https://s".into(),
                database: "main".into(),
                has_content: content,
            },
            published_path: "/pub/a.jpg".into(),
            local_path: local_path.map(String::from),
            is_file: true,
            size: Some(size),
            modified: at(1),
        }
    }

    fn pick(r: &Request, s: &ThumbnailSettings, os: &[OsThumbnailer]) -> Decision {
        let fs = r.local_path.as_deref().map(info_of);
        decide(r, s, fs.as_ref(), os)
    }

    const FD: [OsThumbnailer; 1] = [OsThumbnailer::Freedesktop];

    #[test]
    fn server_hit_with_content_uses_server_even_with_a_local_path() {
        let s = ThumbnailSettings::default();
        let r = server(true, Some("/home/a.jpg"), MB);
        assert_eq!(pick(&r, &s, &FD), Decision::Server);
        assert!(!needs_fs_info(&r));
        let r = server(true, None, 10_000 * MB);
        assert_eq!(pick(&r, &s, &[]), Decision::Server);
    }

    #[test]
    fn local_disk_prefers_os_thumbnailer_else_built_in() {
        let s = ThumbnailSettings::default();
        let r = local("/home/a.jpg", 500 * MB);
        assert_eq!(
            pick(&r, &s, &FD),
            Decision::OsThumbnailer(OsThumbnailer::Freedesktop)
        );
        assert_eq!(pick(&r, &s, &[]), Decision::BuiltIn { network: false });
    }

    #[test]
    fn network_mount_builds_in_only_up_to_the_limit_and_never_uses_os() {
        let s = ThumbnailSettings::default();
        let all = [OsThumbnailer::Freedesktop, OsThumbnailer::QuickLook];
        assert_eq!(
            pick(&local("/net/a.jpg", 16 * MB), &s, &all),
            Decision::BuiltIn { network: true }
        );
        assert_eq!(
            pick(&local("/net/a.jpg", 16 * MB + 1), &s, &all),
            Decision::IconOnly
        );
    }

    #[test]
    fn network_file_of_unknown_size_gets_an_icon() {
        let mut r = local("/net/a.jpg", 1);
        r.size = None;
        assert_eq!(
            pick(&r, &ThumbnailSettings::default(), &FD),
            Decision::IconOnly
        );
    }

    #[test]
    fn unclassified_filesystem_is_treated_as_network() {
        let s = ThumbnailSettings::default();
        assert_eq!(
            pick(&local("/odd/a.jpg", MB), &s, &FD),
            Decision::BuiltIn { network: true }
        );
        assert_eq!(
            pick(&local("/odd/a.jpg", 17 * MB), &s, &FD),
            Decision::IconOnly
        );
        // no probe answer at all counts the same
        let r = local("/home/a.jpg", MB);
        assert_eq!(
            decide(&r, &s, None, &FD),
            Decision::BuiltIn { network: true }
        );
    }

    #[test]
    fn per_mount_limit_overrides_the_default_for_that_mount_only() {
        let mut s = ThumbnailSettings::default();
        s.mount_limit_mb.insert("/fast".into(), 200);
        assert_eq!(
            pick(&local("/fast/v.mp4", 100 * MB), &s, &FD),
            Decision::BuiltIn { network: true }
        );
        assert_eq!(
            pick(&local("/net/v.mp4", 100 * MB), &s, &FD),
            Decision::IconOnly
        );
        s.mount_limit_mb.insert("/fast".into(), 1);
        assert_eq!(
            pick(&local("/fast/v.mp4", 2 * MB), &s, &FD),
            Decision::IconOnly
        );
    }

    #[test]
    fn slow_link_gives_network_mounts_icons_but_not_local_disks() {
        let s = ThumbnailSettings {
            slow_link: true,
            ..Default::default()
        };
        assert_eq!(pick(&local("/net/a.jpg", 1), &s, &FD), Decision::IconOnly);
        assert_eq!(
            pick(&local("/home/a.jpg", 1), &s, &[]),
            Decision::BuiltIn { network: false }
        );
        // a Server Hit with content still uses the Server
        assert_eq!(pick(&server(true, None, 1), &s, &FD), Decision::Server);
    }

    #[test]
    fn remapped_server_hit_without_content_follows_local_rules() {
        let s = ThumbnailSettings::default();
        assert_eq!(
            pick(&server(false, Some("/home/a.jpg"), MB), &s, &FD),
            Decision::OsThumbnailer(OsThumbnailer::Freedesktop)
        );
        assert_eq!(
            pick(&server(false, Some("/net/a.jpg"), MB), &s, &FD),
            Decision::BuiltIn { network: true }
        );
        assert_eq!(
            pick(&server(false, Some("/net/a.jpg"), 99 * MB), &s, &FD),
            Decision::IconOnly
        );
    }

    #[test]
    fn server_hit_without_content_or_remap_gets_an_icon() {
        assert_eq!(
            pick(&server(false, None, 1), &ThumbnailSettings::default(), &FD),
            Decision::IconOnly
        );
    }

    #[test]
    fn folders_get_icons() {
        let mut r = local("/home/dir", 0);
        r.is_file = false;
        assert_eq!(
            pick(&r, &ThumbnailSettings::default(), &FD),
            Decision::IconOnly
        );
    }

    #[test]
    fn linux_kinds_from_magic_and_fstype() {
        for magic in [
            0x6969,
            0xFF53_4D42,
            0xFE53_4D42,
            0x6B41_4653,
            0x4750_4653,
            0x2003_0528,
        ] {
            assert_eq!(linux_kind(magic, None), FsKind::Network, "{magic:#x}");
        }
        assert_eq!(linux_kind(0xEF53, Some("ext4")), FsKind::Local); // ext4
        assert_eq!(linux_kind(0x9123_683E, None), FsKind::Local); // btrfs
        assert_eq!(linux_kind(FUSE_MAGIC, Some("fuse.sshfs")), FsKind::Network);
        assert_eq!(linux_kind(FUSE_MAGIC, Some("fuseblk")), FsKind::Local);
        assert_eq!(linux_kind(FUSE_MAGIC, None), FsKind::Network);
    }

    #[test]
    fn mountinfo_gives_the_longest_mount_and_its_fstype() {
        let text = "\
22 1 8:1 / / rw - ext4 /dev/sda1 rw
40 22 0:35 / /mnt/my\\040nas rw,relatime shared:5 - nfs4 srv:/x rw
41 22 0:36 / /mnt rw - tmpfs tmpfs rw
42 22 0:37 / /home/a/ssh rw - fuse.sshfs a@h: rw
";
        let m = Mounts::from_mountinfo(text);
        assert_eq!(m.lookup("/mnt/my nas/a.jpg"), Some(("/mnt/my nas", "nfs4")));
        assert_eq!(m.lookup("/mnt/other"), Some(("/mnt", "tmpfs")));
        assert_eq!(m.lookup("/mntx/a"), Some(("/", "ext4")));
        assert_eq!(m.lookup("/home/a/ssh"), Some(("/home/a/ssh", "fuse.sshfs")));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn real_probe_classifies_a_local_path_and_a_missing_one() {
        let dir = tempfile::tempdir().unwrap();
        let probe = SystemFsProbe::default();
        let info = probe.probe(dir.path().to_str().unwrap());
        assert_ne!(info.kind, FsKind::Network);
        assert!(!info.mount.is_empty());
        // the second call reuses the cached mount table
        assert_eq!(probe.probe(dir.path().to_str().unwrap()), info);
        assert_eq!(probe.probe("/definitely/not/here").kind, FsKind::Unknown);
    }

    type Hold = (Arc<Mutex<Sender<()>>>, Arc<Mutex<Receiver<()>>>);

    /// Backends that count calls; `built_in` can be made to wait.
    #[derive(Clone)]
    struct Fake {
        server: Arc<AtomicUsize>,
        os: Arc<AtomicUsize>,
        built_in: Arc<AtomicUsize>,
        running: Arc<AtomicUsize>,
        peak: Arc<AtomicUsize>,
        os_result: Option<Vec<u8>>,
        built_in_result: Option<Vec<u8>>,
        /// Tells the test a built-in call is inside, then waits to be released.
        hold: Option<Hold>,
    }

    impl Fake {
        fn new() -> Fake {
            Fake {
                server: Arc::default(),
                os: Arc::default(),
                built_in: Arc::default(),
                running: Arc::default(),
                peak: Arc::default(),
                os_result: Some(b"os".to_vec()),
                built_in_result: Some(b"built".to_vec()),
                hold: None,
            }
        }

        /// Backends whose built-in calls block until `release` is sent to;
        /// `entered` gets one message per call that is inside.
        fn held() -> (Fake, Receiver<()>, Sender<()>) {
            let (entered_tx, entered_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let mut fake = Fake::new();
            fake.hold = Some((
                Arc::new(Mutex::new(entered_tx)),
                Arc::new(Mutex::new(release_rx)),
            ));
            (fake, entered_rx, release_tx)
        }

        fn count(c: &Arc<AtomicUsize>) -> usize {
            c.load(Ordering::SeqCst)
        }
    }

    impl Backends for Fake {
        fn server(&self, _: &str, _: &str, _: &str, _: u32) -> Option<Image> {
            self.server.fetch_add(1, Ordering::SeqCst);
            Some(Image {
                bytes: b"server".to_vec(),
            })
        }
        fn os(&self, _: OsThumbnailer, _: &str, _: u32) -> Option<Image> {
            self.os.fetch_add(1, Ordering::SeqCst);
            self.os_result.clone().map(|bytes| Image { bytes })
        }
        fn built_in(&self, _: &str, _: u32) -> Option<Image> {
            self.built_in.fetch_add(1, Ordering::SeqCst);
            let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(now, Ordering::SeqCst);
            if let Some((entered, release)) = &self.hold {
                lock(entered).send(()).unwrap();
                let _ = lock(release).recv_timeout(WAIT);
            }
            self.running.fetch_sub(1, Ordering::SeqCst);
            self.built_in_result.clone().map(|bytes| Image { bytes })
        }
    }

    fn executor(fake: &Fake, os: Vec<OsThumbnailer>, dir: &Path) -> Executor<Fake, FakeProbe> {
        Executor::new(
            fake.clone(),
            FakeProbe::default(),
            ThumbnailSettings::default(),
            os,
            dir.to_path_buf(),
        )
    }

    fn bytes(o: Outcome) -> Vec<u8> {
        match o {
            Outcome::Image(i) => i.bytes,
            Outcome::IconOnly => b"icon".to_vec(),
        }
    }

    #[test]
    fn executor_routes_to_the_chosen_backend() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::new();
        let ex = executor(&fake, FD.to_vec(), dir.path());
        assert_eq!(bytes(ex.thumbnail(&local("/home/a.jpg", 1), 256)), b"os");
        assert_eq!(
            bytes(ex.thumbnail(&local("/net/a.jpg", 99 * MB), 256)),
            b"icon"
        );
        assert_eq!(Fake::count(&fake.built_in), 0);
        assert_eq!(bytes(ex.thumbnail(&local("/net/a.jpg", 1), 256)), b"built");
        assert_eq!(Fake::count(&fake.built_in), 1);
    }

    #[test]
    fn server_hit_with_content_is_never_probed_or_read_locally() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::new();
        let ex = executor(&fake, FD.to_vec(), dir.path());
        let r = server(true, Some("/home/x"), 1);
        assert_eq!(bytes(ex.thumbnail(&r, 256)), b"server");
        assert_eq!(Fake::count(&fake.server), 1);
        assert_eq!(Fake::count(&fake.os), 0);
        assert_eq!(Fake::count(&fake.built_in), 0);
        assert_eq!(ex.probe.0.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn os_thumbnailer_without_a_thumbnail_falls_back_to_built_in() {
        let dir = tempfile::tempdir().unwrap();
        let mut fake = Fake::new();
        fake.os_result = None;
        let ex = executor(&fake, FD.to_vec(), dir.path());
        assert_eq!(bytes(ex.thumbnail(&local("/home/a.jpg", 1), 256)), b"built");
        assert_eq!(Fake::count(&fake.os), 1);
        assert_eq!(Fake::count(&fake.built_in), 1);
    }

    #[test]
    fn second_view_of_a_built_in_thumbnail_comes_from_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::new();
        let ex = executor(&fake, vec![], dir.path());
        let r = local("/net/a.jpg", 5);
        assert_eq!(bytes(ex.thumbnail(&r, 256)), b"built");
        assert_eq!(bytes(ex.thumbnail(&r, 256)), b"built");
        assert_eq!(Fake::count(&fake.built_in), 1);
        // a new executor over the same directory still hits it
        let ex2 = executor(&fake, vec![], dir.path());
        assert_eq!(bytes(ex2.thumbnail(&r, 256)), b"built");
        assert_eq!(Fake::count(&fake.built_in), 1);
    }

    #[test]
    fn second_view_of_an_os_thumbnail_comes_from_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::new();
        let ex = executor(&fake, FD.to_vec(), dir.path());
        let r = local("/home/a.jpg", 5);
        assert_eq!(bytes(ex.thumbnail(&r, 256)), b"os");
        assert_eq!(bytes(ex.thumbnail(&r, 256)), b"os");
        assert_eq!(Fake::count(&fake.os), 1);
        // the OS had none: the built-in fallback is cached under the same key
        let mut none = Fake::new();
        none.os_result = None;
        let dir2 = tempfile::tempdir().unwrap();
        let ex = executor(&none, FD.to_vec(), dir2.path());
        assert_eq!(bytes(ex.thumbnail(&r, 256)), b"built");
        assert_eq!(bytes(ex.thumbnail(&r, 256)), b"built");
        assert_eq!(Fake::count(&none.os), 1);
        assert_eq!(Fake::count(&none.built_in), 1);
    }

    #[test]
    fn cache_is_keyed_by_bucket_size_and_modification_time() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::new();
        let ex = executor(&fake, vec![], dir.path());
        let r = local("/home/a.jpg", 5);
        ex.thumbnail(&r, 128);
        ex.thumbnail(&r, 256);
        let mut newer = r.clone();
        newer.modified = at(2);
        ex.thumbnail(&newer, 128);
        // only the nanoseconds differ
        let mut nanos = r.clone();
        nanos.modified = Some(UNIX_EPOCH + Duration::new(1, 200));
        ex.thumbnail(&nanos, 128);
        let mut bigger = r.clone();
        bigger.size = Some(6);
        ex.thumbnail(&bigger, 128);
        assert_eq!(Fake::count(&fake.built_in), 5);
    }

    #[test]
    fn a_hit_without_size_or_mtime_is_generated_every_time() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::new();
        let ex = executor(&fake, vec![], dir.path());
        let mut no_mtime = local("/home/a.jpg", 5);
        no_mtime.modified = None;
        ex.thumbnail(&no_mtime, 128);
        ex.thumbnail(&no_mtime, 128);
        let mut no_size = local("/home/b.jpg", 5);
        no_size.size = None;
        ex.thumbnail(&no_size, 128);
        ex.thumbnail(&no_size, 128);
        assert_eq!(Fake::count(&fake.built_in), 4);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn failed_generation_is_an_icon_and_is_not_cached() {
        let dir = tempfile::tempdir().unwrap();
        let mut fake = Fake::new();
        fake.built_in_result = None;
        let ex = executor(&fake, vec![], dir.path());
        let r = local("/home/a.jpg", 5);
        assert_eq!(ex.thumbnail(&r, 128), Outcome::IconOnly);
        assert_eq!(ex.thumbnail(&r, 128), Outcome::IconOnly);
        assert_eq!(Fake::count(&fake.built_in), 2);
    }

    #[test]
    fn new_executor_removes_orphaned_temporary_files() {
        let dir = tempfile::tempdir().unwrap();
        let orphan = dir.path().join("abcd.tmp.123.4");
        let keep = dir.path().join("abcd");
        std::fs::write(&orphan, b"x").unwrap();
        std::fs::write(&keep, b"y").unwrap();
        let _ = executor(&Fake::new(), vec![], dir.path());
        assert!(!orphan.exists());
        assert!(keep.exists());
    }

    #[test]
    fn set_settings_applies_to_later_thumbnails_on_the_same_executor() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::new();
        let ex = executor(&fake, vec![], dir.path());
        assert_eq!(bytes(ex.thumbnail(&local("/net/a.jpg", 1), 128)), b"built");
        ex.set_settings(ThumbnailSettings {
            slow_link: true,
            ..Default::default()
        });
        assert_eq!(bytes(ex.thumbnail(&local("/net/b.jpg", 1), 128)), b"icon");
    }

    #[test]
    fn network_class_generation_never_exceeds_two_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let (fake, entered, release) = Fake::held();
        let ex = Arc::new(executor(&fake, FD.to_vec(), dir.path()));
        let threads: Vec<_> = (0..6)
            .map(|i| {
                let ex = ex.clone();
                std::thread::spawn(move || {
                    ex.thumbnail(&local(&format!("/net/{i}.jpg"), 1), 128);
                })
            })
            .collect();
        // two are known to be inside ...
        entered.recv_timeout(WAIT).unwrap();
        entered.recv_timeout(WAIT).unwrap();
        // ... and while they are held no third gets in
        assert_eq!(
            entered.recv_timeout(Duration::from_millis(200)),
            Err(RecvTimeoutError::Timeout)
        );
        assert_eq!(Fake::count(&fake.running), 2);
        for _ in 0..6 {
            release.send(()).unwrap();
        }
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(Fake::count(&fake.built_in), 6);
        assert_eq!(Fake::count(&fake.peak), NETWORK_CONCURRENCY);
    }

    #[test]
    fn local_class_generation_is_not_throttled() {
        let dir = tempfile::tempdir().unwrap();
        let (fake, entered, release) = Fake::held();
        let ex = Arc::new(executor(&fake, vec![], dir.path()));
        let threads: Vec<_> = (0..3)
            .map(|i| {
                let ex = ex.clone();
                std::thread::spawn(move || {
                    ex.thumbnail(&local(&format!("/home/{i}.jpg"), 1), 128);
                })
            })
            .collect();
        for _ in 0..3 {
            entered.recv_timeout(WAIT).unwrap();
        }
        assert_eq!(Fake::count(&fake.running), 3);
        for _ in 0..3 {
            release.send(()).unwrap();
        }
        for t in threads {
            t.join().unwrap();
        }
    }
}
