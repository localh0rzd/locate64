//! What the Preview pane shows for a Hit's content (content-access/10), as
//! plain data. Local Hits, and Server Hits the User may not read the content
//! of but that a Remap rule maps to a local file, run the content module on
//! the local file; Server Hits with the `content` Permission ask the Server's
//! preview and thumbnail endpoints. Both give the same [`Body`] for the same
//! file, because the Server runs the same module.
//!
//! Everything here blocks (files, HTTP): call from a worker thread.

use crate::server::{Failure, PreviewAnswer, ServerContent, ThumbnailAnswer};
use crate::thumbnails::{
    Asked, Backends, Executor, FsKindProbe, Image, OsBackends, OsThumbnailer, Outcome, Request,
    Source, SystemFsProbe, ThumbnailSettings,
};
use locate64_core::EntryKind;
use locate64_core::content::{
    ArchiveEntry, ArchiveError, ArchiveLimits, ContentKind, SNIFF_BYTES, ThumbnailLimits,
    archive_listing, sniff, svg_thumbnail, text_preview, thumbnail,
};
use locate64_core::search_window::SourceKind;
use serde_json::Value;
use std::io::{Read, Seek};

/// The thumbnail bucket the Preview pane asks for.
pub const PREVIEW_BUCKET: u32 = 512;

/// A Hit to preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// Whether the Hit is local or a Server's.
    pub source: SourceKind,
    /// The Published path (what the Server is asked for).
    pub published_path: String,
    /// The path on this machine: a local Hit's own, or the Remap result of a
    /// Server Hit a rule matches. `None` for a Server Hit no rule matches.
    pub local_path: Option<String>,
    pub name: String,
    pub kind: EntryKind,
    pub size: Option<u64>,
}

/// The [`Target`] of the Hit in `row`. A Server Hit has a local path only
/// when a Remap rule applied to it (`row.remapped`; a rule that leaves the
/// path as it was still counts). Its `content` Permission is not known here:
/// the Server answers 403 when it is missing.
pub fn target_of(row: &locate64_core::search_window::Row) -> Target {
    let hit = &row.hit;
    Target {
        source: row.source_kind,
        published_path: hit.published_path().to_string(),
        local_path: (row.source_kind == SourceKind::Local || row.remapped)
            .then(|| row.path.clone()),
        name: hit.name().to_string(),
        kind: hit.kind(),
        size: hit.size(),
    }
}

/// Bounds on what is read for a local preview. (The Server applies its own.)
#[derive(Clone, Debug)]
pub struct Limits {
    pub text_bytes: usize,
    pub archive: ArchiveLimits,
    pub thumbnail: ThumbnailLimits,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            text_bytes: 64 * 1024,
            archive: ArchiveLimits::default(),
            thumbnail: ThumbnailLimits::default(),
        }
    }
}

/// A kind of file the pane shows a thumbnail, metadata and Open for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Pdf,
    Audio,
    Video,
}

/// Why there is nothing to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    Binary,
    /// A Server Hit the User may see but not read.
    NoContentPermission,
    /// Indexed earlier, gone from disk: the Index is stale.
    FileMissing,
    ArchiveEncrypted,
    ArchiveCorrupt,
    ArchiveUnsupported,
    ArchiveLimit,
    /// An image that does not decode.
    ImageUnreadable,
    /// The file or the Server could not be read.
    Unavailable,
    /// The Server limits the requests (429): try again in `seconds`.
    RateLimited {
        seconds: u64,
    },
    /// The Server does not take the token (or the Guest) any more (401).
    SignInAgain,
}

/// The content of the Preview pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Body {
    Text {
        text: String,
        /// The label of the detected encoding.
        encoding: String,
        truncated: bool,
    },
    /// An encoded (JPEG or WebP) image that fits the pane.
    Image(Vec<u8>),
    Archive {
        entries: Vec<ArchiveEntry>,
        /// Entries not listed.
        remaining: u64,
        /// `remaining` is a lower bound.
        remaining_exact: bool,
    },
    /// A PDF or audio/video: thumbnail (when there is one), metadata, Open.
    Media {
        kind: MediaKind,
        thumbnail: Option<Vec<u8>>,
    },
    Notice(Notice),
    /// Nothing beyond the details line (folders and links).
    None,
}

/// The body of the Preview pane for `target`.
///
/// `server` is the Server's content endpoints for the Hit's Database, when
/// it is a Server Hit of a signed-in Server. `media_thumbnail` makes a local
/// PDF or media thumbnail of a bucket's size (the thumbnail Executor).
pub fn body_of(
    target: &Target,
    server: Option<&ServerContent<'_>>,
    limits: &Limits,
    media_thumbnail: &dyn Fn(u32) -> Option<Vec<u8>>,
) -> Body {
    if target.kind != EntryKind::File {
        return Body::None;
    }
    let local = |path: &str| local_body(path, &target.name, limits, media_thumbnail);
    match (target.source, &target.local_path) {
        (SourceKind::Local, Some(path)) => local(path),
        (SourceKind::Local, None) => Body::Notice(Notice::Unavailable),
        (SourceKind::Server, local_path) => {
            let (body, asked) = server
                .map(|server| server_body(server, &target.published_path))
                .unwrap_or((Body::Notice(Notice::Unavailable), Asked::Unknown));
            match local_path {
                // refused or no verdict: a remapped Hit still has its file
                Some(path) if asked.allows_local_read() => local(path),
                _ => body,
            }
        }
    }
}

fn archive_notice(error: ArchiveError) -> Notice {
    match error {
        ArchiveError::Encrypted => Notice::ArchiveEncrypted,
        ArchiveError::Corrupt => Notice::ArchiveCorrupt,
        ArchiveError::Unsupported => Notice::ArchiveUnsupported,
        ArchiveError::LimitExceeded => Notice::ArchiveLimit,
    }
}

/// The Notice for the `reason` of a Server's `none` descriptor about an
/// archive (the same errors as [`archive_notice`]); anything else is
/// `Unavailable`.
fn archive_reason_notice(reason: &str) -> Notice {
    match reason {
        "archive_encrypted" => archive_notice(ArchiveError::Encrypted),
        "archive_corrupt" => archive_notice(ArchiveError::Corrupt),
        "archive_unsupported" => archive_notice(ArchiveError::Unsupported),
        "archive_limit" => archive_notice(ArchiveError::LimitExceeded),
        _ => Notice::Unavailable,
    }
}

fn local_body(
    path: &str,
    name: &str,
    limits: &Limits,
    media_thumbnail: &dyn Fn(u32) -> Option<Vec<u8>>,
) -> Body {
    let mut file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Body::Notice(Notice::FileMissing);
        }
        Err(_) => return Body::Notice(Notice::Unavailable),
    };
    let mut head = Vec::new();
    if (&mut file)
        .take(SNIFF_BYTES as u64)
        .read_to_end(&mut head)
        .is_err()
        || file.rewind().is_err()
    {
        return Body::Notice(Notice::Unavailable);
    }
    let media = |kind| Body::Media {
        kind,
        thumbnail: media_thumbnail(PREVIEW_BUCKET),
    };
    match sniff(name, &head) {
        ContentKind::Image => match thumbnail(&file, PREVIEW_BUCKET, &limits.thumbnail) {
            Ok(t) => Body::Image(t.bytes),
            Err(_) => Body::Notice(Notice::ImageUnreadable),
        },
        ContentKind::Svg => match svg_thumbnail(&file, PREVIEW_BUCKET, &limits.thumbnail) {
            Ok(t) => Body::Image(t.bytes),
            Err(_) => Body::Notice(Notice::ImageUnreadable),
        },
        ContentKind::Pdf => media(MediaKind::Pdf),
        ContentKind::Audio => media(MediaKind::Audio),
        ContentKind::Video => media(MediaKind::Video),
        ContentKind::Archive => match archive_listing(&file, name, &limits.archive) {
            Ok(l) => Body::Archive {
                entries: l.entries,
                remaining: l.remaining,
                remaining_exact: !l.remaining_is_lower_bound,
            },
            Err(e) => Body::Notice(archive_notice(e)),
        },
        ContentKind::Text | ContentKind::Other => match text_preview(&file, limits.text_bytes) {
            Ok(Some(p)) => Body::Text {
                text: p.text,
                encoding: p.encoding.label().to_string(),
                truncated: p.truncated,
            },
            Ok(None) => Body::Notice(Notice::Binary),
            Err(_) => Body::Notice(Notice::Unavailable),
        },
    }
}

/// The notice for an answer that says nothing about the grant, for both
/// endpoints: 401 asks to sign in, 429 says when to try again.
fn failure_notice(failure: Failure) -> Notice {
    match failure.status {
        401 => Notice::SignInAgain,
        429 => Notice::RateLimited {
            seconds: failure.retry_after.unwrap_or(1).max(1),
        },
        _ => Notice::Unavailable,
    }
}

/// The pane's body for a Server Hit, and what the Server's answers said
/// about the `content` grant (the answers are classified in `server.rs`;
/// here they become bodies).
fn server_body(server: &ServerContent<'_>, path: &str) -> (Body, Asked) {
    let notice = |notice, asked| (Body::Notice(notice), asked);
    let d = match server.preview(path) {
        PreviewAnswer::Descriptor(d) => d,
        PreviewAnswer::Refused => return notice(Notice::NoContentPermission, Asked::Refused),
        PreviewAnswer::FileMissing => return notice(Notice::FileMissing, Asked::Unknown),
        PreviewAnswer::Failed(failure) => return notice(failure_notice(failure), Asked::Unknown),
        PreviewAnswer::Unreachable => return notice(Notice::Unavailable, Asked::Unknown),
    };
    let d = &d;
    let ask_thumbnail = || {
        let answer = server.thumbnail(path, PREVIEW_BUCKET);
        let asked = Asked::from(&answer);
        (answer, asked)
    };
    let media = |kind| {
        let (answer, asked) = ask_thumbnail();
        let thumbnail = match answer {
            ThumbnailAnswer::Image(bytes) => Some(bytes),
            _ => None,
        };
        (Body::Media { kind, thumbnail }, asked)
    };
    let granted = |body| (body, Asked::Granted);
    match d["kind"].as_str() {
        Some("text") => granted(Body::Text {
            text: d["text"].as_str().unwrap_or_default().to_string(),
            encoding: d["encoding"].as_str().unwrap_or_default().to_string(),
            truncated: d["truncated"].as_bool().unwrap_or(false),
        }),
        Some("archive") => granted(Body::Archive {
            entries: d["entries"]
                .as_array()
                .into_iter()
                .flatten()
                .map(archive_entry)
                .collect(),
            remaining: d["remaining"].as_u64().unwrap_or(0),
            remaining_exact: d["remaining_exact"].as_bool().unwrap_or(true),
        }),
        Some("image") => {
            let (answer, asked) = ask_thumbnail();
            let body = match answer {
                ThumbnailAnswer::Image(bytes) => Body::Image(bytes),
                ThumbnailAnswer::GrantedNothing => Body::Notice(Notice::ImageUnreadable),
                ThumbnailAnswer::Refused => Body::Notice(Notice::NoContentPermission),
                ThumbnailAnswer::Failed(failure) => Body::Notice(failure_notice(failure)),
                ThumbnailAnswer::Unreachable => Body::Notice(Notice::Unavailable),
            };
            (body, asked)
        }
        Some("pdf") => media(MediaKind::Pdf),
        Some("audio") => media(MediaKind::Audio),
        Some("video") => media(MediaKind::Video),
        Some("folder") => granted(Body::None),
        Some("none") => granted(match d["reason"].as_str() {
            Some("binary") => Body::Notice(Notice::Binary),
            Some("symlink") => Body::None,
            Some(reason) => Body::Notice(archive_reason_notice(reason)),
            None => Body::Notice(Notice::Unavailable),
        }),
        _ => notice(Notice::Unavailable, Asked::Unknown),
    }
}

fn archive_entry(e: &Value) -> ArchiveEntry {
    ArchiveEntry {
        name: e["name"].as_str().unwrap_or_default().to_string(),
        size: e["size"].as_u64().unwrap_or(0),
        mtime: e["mtime"].as_i64(),
        is_dir: e["is_dir"].as_bool().unwrap_or(false),
    }
}

/// The thumbnail makers of this machine: the OS ones, and the built-in
/// generator for pictures. It has no Server arm: the Preview pane asks a
/// Server through [`ServerContent`].
pub struct SystemBackends {
    os: OsBackends,
}

impl Backends for SystemBackends {
    fn server(&self, _: &str, _: &str, _: &str, _: u32) -> Option<Image> {
        None
    }

    fn os(&self, which: OsThumbnailer, path: &str, bucket: u32) -> Option<Image> {
        self.os.thumbnail(which, path, bucket)
    }

    fn built_in(&self, path: &str, bucket: u32) -> Option<Image> {
        let mut file = std::fs::File::open(path).ok()?;
        let mut head = Vec::new();
        (&mut file)
            .take(SNIFF_BYTES as u64)
            .read_to_end(&mut head)
            .ok()?;
        file.rewind().ok()?;
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        let limits = ThumbnailLimits::default();
        let made = match sniff(name, &head) {
            ContentKind::Svg => svg_thumbnail(file, bucket, &limits),
            _ => thumbnail(file, bucket, &limits),
        };
        made.ok().map(|t| Image { bytes: t.bytes })
    }
}

/// The thumbnail Executor the Preview pane's PDF and media files use. Share
/// one with the rest of the window, so that the network limit is per machine.
pub type MediaExecutor = Executor<SystemBackends, SystemFsProbe>;

/// A [`MediaExecutor`] caching into `cache_dir`.
pub fn media_executor(settings: ThumbnailSettings, cache_dir: std::path::PathBuf) -> MediaExecutor {
    let os = OsBackends::from_env();
    let available = os.available();
    Executor::new(
        SystemBackends { os },
        SystemFsProbe::default(),
        settings,
        available,
        cache_dir,
    )
}

/// The thumbnail of `target`'s local file at `bucket` pixels, by the policy
/// of content-access/08; `None` when it has no local file or no thumbnail.
pub fn media_thumbnail<B: Backends, P: FsKindProbe>(
    executor: &Executor<B, P>,
    target: &Target,
    bucket: u32,
) -> Option<Vec<u8>> {
    let path = target.local_path.clone()?;
    let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let request = Request {
        // only called to read the local file, never to ask the Server
        source: Source::Local,
        published_path: target.published_path.clone(),
        local_path: Some(path),
        is_file: true,
        size: target.size,
        modified,
    };
    match executor.thumbnail(&request, bucket) {
        Outcome::Image(image) => Some(image.bytes),
        Outcome::IconOnly => None,
    }
}
