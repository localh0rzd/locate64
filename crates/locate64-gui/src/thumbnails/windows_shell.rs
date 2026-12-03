//! The Windows shell thumbnailer (content-access/13): the thumbnail Explorer
//! would show, from `IShellItemImageFactory::GetImage` with
//! `SIIGBF_THUMBNAILONLY` (so a file-type icon never counts), fitted to the
//! bucket by the core thumbnail code like the freedesktop backend's output.
//! The call blocks, and the shell runs third-party handlers inside it, so it
//! runs on a helper thread that is abandoned after [`super::OS_THUMBNAIL_TIMEOUT`].

use super::{Image, OS_THUMBNAIL_TIMEOUT};
use crate::win32::{Bitmap, ComPtr, ComScope, bitmap_pixels, wide_path};
use locate64_core::content::ThumbnailLimits;
use std::collections::BTreeSet;
use std::ffi::c_void;
use std::path::Path;
use std::ptr::null_mut;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use std::time::SystemTime;
use windows_sys::Win32::Foundation::SIZE;
use windows_sys::Win32::UI::Shell::{SHCreateItemFromParsingName, SIIGBF_THUMBNAILONLY};
use windows_sys::core::GUID;

/// `IID_IShellItemImageFactory`.
const IID_ISHELLITEMIMAGEFACTORY: GUID = GUID {
    data1: 0xBCC18B79,
    data2: 0xBA16,
    data3: 0x442F,
    data4: [0x80, 0xC4, 0x8A, 0x59, 0xC3, 0x0C, 0x46, 0x3B],
};

/// Longest side of a bucket or of the bitmap the shell hands back.
const MAX_SIDE: u32 = 4096;

/// The shell's thumbnail of `path` as an image fitting `bucket`, or `None`
/// (the shell has no thumbnail, the path is missing or a UNC path, the shell
/// took longer than the timeout now or on an earlier try of this file, too
/// many abandoned calls are still running, or the result does not decode
/// within the core limits). Never an error.
///
/// Local versus network is decided by the policy's filesystem probe before
/// this is called; the UNC check here is only a second guard.
///
/// The shell hands back premultiplied alpha; a provider that returned straight
/// alpha instead would come out brightened where it is translucent.
pub fn thumbnail(path: &str, bucket: u32) -> Option<Image> {
    if bucket == 0 || bucket > MAX_SIDE || !is_not_unc_path(path) {
        return None;
    }
    let file = (path.to_owned(), modified(path));
    if SLOW_FILES.contains(&file) {
        return None;
    }
    let owned = path.to_owned();
    let found = run_with_timeout(
        move || shell_bitmap(Path::new(&owned), bucket),
        OS_THUMBNAIL_TIMEOUT,
    );
    match found {
        Ok(found) => {
            let (width, height, bgra) = found?;
            fit(width, height, bgra, bucket)
        }
        Err(RunError::TimedOut) => {
            SLOW_FILES.remember(file);
            None
        }
        Err(RunError::Busy) => None,
    }
}

fn modified(path: &str) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// Files (by path and modification time) whose shell call timed out in this
/// session; asking again would only wait the whole timeout again.
struct SlowFiles(Mutex<BTreeSet<(String, Option<SystemTime>)>>);

/// Most files remembered; the set is cleared when it would grow past this.
const MAX_SLOW_FILES: usize = 1024;

static SLOW_FILES: SlowFiles = SlowFiles(Mutex::new(BTreeSet::new()));

impl SlowFiles {
    fn contains(&self, file: &(String, Option<SystemTime>)) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(file)
    }

    fn remember(&self, file: (String, Option<SystemTime>)) {
        let mut set = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if set.len() >= MAX_SLOW_FILES {
            set.clear();
        }
        set.insert(file);
    }
}

/// Whether `path` is not a UNC path (two leading separators, `\\server\share`
/// or `//server/share`); only the `\\?\C:\...` form of two leading
/// backslashes passes.
fn is_not_unc_path(path: &str) -> bool {
    let norm: String = path
        .chars()
        .map(|c| if c == '/' { '\\' } else { c })
        .collect();
    match norm.strip_prefix("\\\\") {
        None => true,
        Some(rest) => {
            let mut chars = rest.strip_prefix("?\\").unwrap_or("").chars();
            matches!((chars.next(), chars.next()), (Some(l), Some(':')) if l.is_ascii_alphabetic())
        }
    }
}

/// Most calls that may be running at once, abandoned ones included.
const MAX_IN_FLIGHT: usize = 4;

static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, PartialEq, Eq)]
enum RunError {
    /// `f` did not finish within the limit; its thread is abandoned.
    TimedOut,
    /// [`MAX_IN_FLIGHT`] calls are already running (abandoned ones count).
    Busy,
}

/// Counts one running call in `counter`; ends the count on drop.
struct InFlight(&'static AtomicUsize);

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn run_with_timeout<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
    limit: Duration,
) -> Result<T, RunError> {
    run_capped(&IN_FLIGHT, MAX_IN_FLIGHT, f, limit)
}

/// Runs `f` on a new thread and waits at most `limit` for its result. On
/// timeout the thread is abandoned (it ends whenever `f` does) but keeps
/// counting in `in_flight`; at `cap` running calls nothing new is started.
fn run_capped<T: Send + 'static>(
    in_flight: &'static AtomicUsize,
    cap: usize,
    f: impl FnOnce() -> T + Send + 'static,
    limit: Duration,
) -> Result<T, RunError> {
    if in_flight.fetch_add(1, Ordering::SeqCst) >= cap {
        in_flight.fetch_sub(1, Ordering::SeqCst);
        return Err(RunError::Busy);
    }
    let guard = InFlight(in_flight);
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("shell-thumbnail".into())
        .spawn(move || {
            let _guard = guard;
            let _ = send.send(f());
        })
        .map_err(|_| RunError::Busy)?;
    receive.recv_timeout(limit).map_err(|_| RunError::TimedOut)
}

/// `(width, height, top-down BGRA)` of the shell thumbnail. Runs on its own
/// thread, with its own COM scope.
fn shell_bitmap(path: &Path, bucket: u32) -> Option<(u32, u32, Vec<u8>)> {
    let _com = ComScope::enter();
    let name = wide_path(path);
    let mut raw: *mut c_void = null_mut();
    // SAFETY: `name` is NUL-terminated; on success `raw` is an owned reference.
    let hr = unsafe {
        SHCreateItemFromParsingName(
            name.as_ptr(),
            null_mut(),
            &IID_ISHELLITEMIMAGEFACTORY,
            &mut raw,
        )
    };
    let factory = ComPtr::new(raw);
    if hr < 0 || factory.is_null() {
        return None;
    }
    // IShellItemImageFactory vtable: IUnknown (0..=2), then GetImage (3).
    type GetImage = unsafe extern "system" fn(*mut c_void, SIZE, i32, *mut *mut c_void) -> i32;
    // SAFETY: slot 3 of IShellItemImageFactory is GetImage.
    let get_image = unsafe { factory.slot::<GetImage>(3) };
    let side = bucket as i32;
    let mut handle: *mut c_void = null_mut();
    // SAFETY: `factory` is live; `handle` receives an HBITMAP we own below.
    let hr = unsafe {
        get_image(
            factory.as_ptr(),
            SIZE { cx: side, cy: side },
            SIIGBF_THUMBNAILONLY,
            &mut handle,
        )
    };
    let bitmap = Bitmap::new(handle);
    if hr < 0 || handle.is_null() {
        return None;
    }
    let (width, height, bgra) = bitmap_pixels(bitmap.handle(), MAX_SIDE as i32)?;
    Some((width as u32, height as u32, bgra))
}

/// Straight RGBA, PNG-encoded and fitted to `bucket` by the core code.
fn fit(width: u32, height: u32, bgra: Vec<u8>, bucket: u32) -> Option<Image> {
    let png = encode_png(width, height, &straight_rgba(bgra))?;
    let thumb = locate64_core::content::thumbnail(
        std::io::Cursor::new(png),
        bucket,
        &ThumbnailLimits::default(),
    )
    .ok()?;
    Some(Image { bytes: thumb.bytes })
}

/// Premultiplied BGRA (what the shell gives) to straight RGBA. A bitmap with
/// no alpha anywhere (the shell leaves it 0 for opaque thumbnails) is opaque.
fn straight_rgba(mut pixels: Vec<u8>) -> Vec<u8> {
    let has_alpha = pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
    for p in pixels.as_chunks_mut::<4>().0 {
        let a = u32::from(p[3]);
        if !has_alpha {
            p[3] = 255;
        } else if a != 0 && a != 255 {
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
        p.swap(0, 2);
    }
    pixels
}

fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(rgba).ok()?;
    writer.finish().ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn straight_rgba_swaps_channels_and_unpremultiplies() {
        // half-transparent premultiplied blue-ish (B=100, G=50, R=20, A=128)
        let out = straight_rgba(vec![100, 50, 20, 128]);
        assert_eq!(out, vec![40, 100, 199, 128]);
    }

    #[test]
    fn straight_rgba_makes_a_bitmap_without_alpha_opaque() {
        let out = straight_rgba(vec![1, 2, 3, 0, 4, 5, 6, 0]);
        assert_eq!(out, vec![3, 2, 1, 255, 6, 5, 4, 255]);
    }

    #[test]
    fn straight_rgba_keeps_opaque_and_clear_pixels() {
        let out = straight_rgba(vec![1, 2, 3, 255, 9, 9, 9, 0]);
        assert_eq!(out, vec![3, 2, 1, 255, 9, 9, 9, 0]);
    }

    #[test]
    fn a_bitmap_is_fitted_to_the_bucket() {
        let bgra = vec![[10u8, 20, 30, 255]; 300 * 200].concat();
        let image = fit(300, 200, bgra, 128).expect("fits");
        let decoded = locate64_core::content::decode_rgba(&image.bytes).unwrap();
        assert!(decoded.width.max(decoded.height) <= 128);
        assert_eq!((decoded.width, decoded.height), (128, 85));
    }

    #[test]
    fn unc_paths_are_refused_but_drive_paths_are_not() {
        assert!(is_not_unc_path("C:\\a\\b.png"));
        assert!(is_not_unc_path("C:/a/b.png"));
        assert!(is_not_unc_path("\\\\?\\C:\\a\\b.png"));
        assert!(!is_not_unc_path("\\\\server\\share\\b.png"));
        assert!(!is_not_unc_path("//server/share/b.png"));
        assert!(!is_not_unc_path("\\\\?\\UNC\\server\\share\\b.png"));
    }

    /// Blocks until the test drops the sender.
    fn blocked(release: std::sync::mpsc::Receiver<()>) -> impl FnOnce() -> u8 + Send + 'static {
        move || {
            let _ = release.recv();
            7
        }
    }

    #[test]
    fn a_slow_call_times_out_and_a_fast_one_answers() {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let (hold, release) = std::sync::mpsc::channel::<()>();
        let slow = run_capped(&COUNT, 4, blocked(release), Duration::from_millis(1));
        assert_eq!(slow, Err(RunError::TimedOut));
        drop(hold);
        assert_eq!(run_capped(&COUNT, 4, || 2, Duration::from_secs(10)), Ok(2));
    }

    #[test]
    fn abandoned_calls_are_capped_and_the_cap_frees_when_they_end() {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let mut holds = Vec::new();
        for _ in 0..4 {
            let (hold, release) = std::sync::mpsc::channel::<()>();
            holds.push(hold);
            let r = run_capped(&COUNT, 4, blocked(release), Duration::from_millis(1));
            assert_eq!(r, Err(RunError::TimedOut));
        }
        assert_eq!(
            run_capped(&COUNT, 4, || 1, Duration::from_secs(10)),
            Err(RunError::Busy)
        );
        drop(holds);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while COUNT.load(Ordering::SeqCst) != 0 {
            assert!(std::time::Instant::now() < deadline, "threads did not end");
            std::thread::yield_now();
        }
        assert_eq!(run_capped(&COUNT, 4, || 1, Duration::from_secs(10)), Ok(1));
    }

    #[test]
    fn a_timed_out_file_is_remembered_by_path_and_modification_time() {
        let slow = SlowFiles(Mutex::new(BTreeSet::new()));
        let t = Some(SystemTime::UNIX_EPOCH);
        let file = ("C:\\a.png".to_owned(), t);
        assert!(!slow.contains(&file));
        slow.remember(file.clone());
        assert!(slow.contains(&file));
        assert!(!slow.contains(&("C:\\a.png".to_owned(), None)));
        assert!(!slow.contains(&("C:\\b.png".to_owned(), t)));
    }

    #[test]
    fn a_missing_file_has_no_thumbnail() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nope.png");
        assert!(thumbnail(missing.to_str().unwrap(), 128).is_none());
    }
}
