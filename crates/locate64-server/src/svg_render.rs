//! The SVG renderer process: renders the SVG on stdin to a thumbnail on
//! stdout, for the Server.
//!
//! Drawing an SVG cannot be interrupted and a few hundred bytes can take
//! minutes or gigabytes, so the Server runs this in a process it kills at
//! its deadline. The process also limits itself (address space, CPU time) as
//! a backstop. It is a hidden mode of the binaries that host the Server
//! (`locate64`): their `main` calls `run_if_requested` before anything else, and the
//! Server runs its own executable with `__svg-render`.
//!
//! Arguments: `<bucket> <max-source-bytes> <cpu-seconds>`, all integers,
//! the bucket one of `THUMBNAIL_BUCKETS`. Output: one byte, `J` (JPEG) or
//! `W` (WebP), then the thumbnail. Exit status 0 only when a thumbnail was
//! written.
use locate64_core::content::THUMBNAIL_BUCKETS;

/// The first argument that selects this mode.
pub const SVG_RENDER_ARG: &str = "__svg-render";

/// The most address space the renderer may use.
#[cfg(unix)]
const MAX_ADDRESS_SPACE: u64 = 1 << 30;

/// Call first thing in `main`, before logging, runtimes or a UI: when the
/// first argument is `__svg-render` this renders and exits the process,
/// otherwise it returns.
pub fn run_if_requested() {
    // not `args()`: an ordinary command line may hold anything, and this
    // runs before the program has looked at it
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|a| a == SVG_RENDER_ARG) {
        let rest: Vec<String> = args.map(|a| a.to_string_lossy().into_owned()).collect();
        std::process::exit(run(&rest));
    }
}

#[cfg(unix)]
fn limit(resource: i32, value: u64) {
    let limit = libc::rlimit {
        rlim_cur: value as libc::rlim_t,
        rlim_max: value as libc::rlim_t,
    };
    // SAFETY: `setrlimit` reads the struct for the duration of the call. The
    // resource's type differs between platforms (an enum on glibc, an int
    // elsewhere), hence the cast.
    unsafe { libc::setrlimit(resource as _, &limit) };
}

/// Renders the SVG on stdin as `args` say (see the module docs); the exit
/// status.
pub fn run(args: &[String]) -> i32 {
    let Ok(values) = args
        .iter()
        .map(|a| a.parse::<u64>())
        .collect::<Result<Vec<u64>, _>>()
    else {
        return 2;
    };
    let [bucket, max_source_bytes, cpu_seconds] = values[..] else {
        return 2;
    };
    let Some(bucket) = u32::try_from(bucket)
        .ok()
        .filter(|b| THUMBNAIL_BUCKETS.contains(b))
    else {
        return 2;
    };
    render(bucket, max_source_bytes, cpu_seconds)
}

#[cfg(unix)]
fn render(bucket: u32, max_source_bytes: u64, cpu_seconds: u64) -> i32 {
    use locate64_core::content::{ThumbnailFormat, ThumbnailLimits, svg_thumbnail};
    use std::io::Write;
    limit(libc::RLIMIT_AS as i32, MAX_ADDRESS_SPACE);
    limit(libc::RLIMIT_CPU as i32, cpu_seconds.max(1));
    let limits = ThumbnailLimits {
        max_source_bytes,
        ..ThumbnailLimits::default()
    };
    let Ok(thumbnail) = svg_thumbnail(std::io::stdin().lock(), bucket, &limits) else {
        return 1;
    };
    let tag = match thumbnail.format {
        ThumbnailFormat::Jpeg => b'J',
        ThumbnailFormat::WebP => b'W',
    };
    let mut out = std::io::stdout().lock();
    let written = out
        .write_all(&[tag])
        .and_then(|()| out.write_all(&thumbnail.bytes))
        .and_then(|()| out.flush());
    i32::from(written.is_err())
}

/// Content is not served off unix, so there is nothing to render for.
#[cfg(not(unix))]
fn render(_bucket: u32, _max_source_bytes: u64, _cpu_seconds: u64) -> i32 {
    1
}
