//! Video thumbnails through ffmpeg, run as a subprocess.
//!
//! ffmpeg parses hostile files, so it is held tightly: fixed arguments (no
//! caller-supplied text reaches the command line), the input handed over as
//! the already-opened, no-follow file descriptor (stdin, read back as
//! `/dev/fd/0`, which reopens that same inode: no path that could be swapped
//! is ever passed), only the `file` protocol and a list of container
//! formats, no network, an empty environment but for `LD_LIBRARY_PATH` (the
//! Server's secrets stay with the Server), and a deadline after which the whole process group is
//! killed and the child reaped. The executable is resolved to an absolute
//! path once, at start-up.
//!
//! Only unix runs ffmpeg; elsewhere the probe finds nothing, so video has no
//! thumbnails.
use crate::subprocess::{resolve, run};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long the start-up probe may take.
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// The only variable ffmpeg inherits, when set: a Server that keeps its
/// shared libraries somewhere unusual (a bundled ffmpeg, a nix profile)
/// needs it for the child to start. It names directories, not secrets.
const FORWARDED: &[&str] = &["LD_LIBRARY_PATH"];

/// The largest frame (as PNG) read back from ffmpeg.
const MAX_FRAME_BYTES: usize = 64 << 20;

/// Containers a thumbnail is made from; anything else (a playlist that
/// names other files or URLs, say) is refused by ffmpeg itself.
const FORMATS: &str = "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,avi,flv,mpegts,mpeg,mpegps,ogg,asf,m4v,\
                       h264,hevc,mpegvideo";

/// Resolves the setting and runs `<path> -version` once with a timeout; the
/// absolute path if it is a working ffmpeg. Logs the outcome, once (this
/// runs once, at start-up): `ffmpeg found: <path>` or the absence.
pub(crate) fn probe(setting: &str, log: &crate::LogSink) -> Option<PathBuf> {
    let found = resolve(setting, std::env::var_os("PATH")).filter(|path| {
        let mut command = std::process::Command::new(path);
        command.arg("-version").stdin(std::process::Stdio::null());
        run(command, &[], Instant::now() + PROBE_TIMEOUT, 1 << 16)
            .is_some_and(|(status, _)| status.success())
    });
    match &found {
        Some(path) => log(&format!("ffmpeg found: {}", path.display())),
        None => log(&format!(
            "ffmpeg not found or not working (`{setting}`): video files will have no thumbnails"
        )),
    }
    found
}

/// One frame of the video in `file`, as PNG bytes no larger than `bucket`
/// on a side (never enlarged): the frame at one second, or the first when
/// the video is shorter. `None` when ffmpeg fails, gives nothing or runs
/// past `timeout` (it is then killed and reaped).
pub(crate) fn frame(ffmpeg: &Path, file: &File, bucket: u32, timeout: Duration) -> Option<Vec<u8>> {
    use std::io::Seek;
    let deadline = Instant::now() + timeout;
    let scale = format!(
        "scale=w='min({bucket},iw)':h='min({bucket},ih)':force_original_aspect_ratio=decrease"
    );
    for seek in ["1", "0"] {
        // /dev/fd/0 may share the offset of the descriptor (macOS)
        (&*file).rewind().ok()?;
        let mut command = std::process::Command::new(ffmpeg);
        command
            .args(["-nostdin", "-v", "error"])
            .args(["-protocol_whitelist", "file"])
            .args(["-format_whitelist", FORMATS])
            .args(["-ss", seek, "-i", "/dev/fd/0"])
            .args(["-vf", &scale])
            .args(["-frames:v", "1", "-an", "-sn", "-dn"])
            .args(["-f", "image2pipe", "-c:v", "png", "pipe:1"])
            .stdin(file.try_clone().ok()?);
        let (status, png) = run(command, FORWARDED, deadline, MAX_FRAME_BYTES)?;
        if status.success() && !png.is_empty() {
            return Some(png);
        }
        if Instant::now() >= deadline {
            return None;
        }
    }
    None
}
