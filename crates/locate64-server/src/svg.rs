//! SVG thumbnails through the renderer process (see `svg_render`).
//!
//! Rasterizing cannot be interrupted, so it runs in a process that is killed
//! at the per-item timeout and reaped, with an empty environment, its own
//! process group and limits on its memory and CPU. The document reaches it
//! through stdin, from the already-opened, no-follow file; no path is
//! passed. Without a renderer, SVGs have no thumbnails.
use crate::subprocess::{resolve, run};
use locate64_core::content::ThumbnailFormat;
use std::fs::File;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// The largest thumbnail read back (a lossless 512 by 512 RGBA is 1 MiB).
const MAX_OUTPUT_BYTES: usize = 16 << 20;

/// What to run to rasterize an SVG.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Renderer {
    program: PathBuf,
    /// The argument that selects the renderer mode of a binary that does
    /// more (the Server's own executable); an explicit helper has none.
    mode: Option<&'static str>,
}

/// The renderer to use: with an empty `setting`, the Server's own
/// executable in its hidden mode; otherwise the command it names (a path,
/// or a name searched for in `PATH`). Logs the absence, once (this runs once,
/// at start-up).
pub(crate) fn probe(setting: &str, log: &crate::LogSink) -> Option<Renderer> {
    let found = if setting.is_empty() {
        std::env::current_exe().ok().map(|program| Renderer {
            program,
            mode: Some(crate::svg_render::SVG_RENDER_ARG),
        })
    } else {
        resolve(setting, std::env::var_os("PATH")).map(|program| Renderer {
            program,
            mode: None,
        })
    };
    if found.is_none() {
        log(&format!(
            "SVG renderer not found ({}): SVG files will have no thumbnails",
            if setting.is_empty() {
                "own executable"
            } else {
                setting
            }
        ));
    }
    found
}

/// The thumbnail of the SVG in `file` within `bucket`; `None` when the
/// renderer refuses it, fails or runs past `timeout` (it is then killed and
/// reaped).
pub(crate) fn render(
    renderer: &Renderer,
    file: &File,
    bucket: u32,
    max_source_bytes: u64,
    timeout: Duration,
) -> Option<(Vec<u8>, ThumbnailFormat)> {
    use std::io::Seek;
    (&*file).rewind().ok()?;
    let mut command = std::process::Command::new(&renderer.program);
    if let Some(mode) = renderer.mode {
        command.arg(mode);
    }
    command
        .arg(bucket.to_string())
        .arg(max_source_bytes.to_string())
        // CPU time is only a backstop behind the deadline
        .arg((timeout.as_secs() + 2).to_string())
        .stdin(file.try_clone().ok()?);
    let (status, mut out) = run(command, &[], Instant::now() + timeout, MAX_OUTPUT_BYTES)?;
    if !status.success() || out.is_empty() {
        return None;
    }
    let format = match out.remove(0) {
        b'J' => ThumbnailFormat::Jpeg,
        b'W' => ThumbnailFormat::WebP,
        _ => return None,
    };
    Some((out, format))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_setting_means_the_own_executable_in_its_hidden_mode() {
        let renderer = probe("", &(std::sync::Arc::new(|_: &str| {}) as crate::LogSink)).unwrap();
        assert_eq!(renderer.program, std::env::current_exe().unwrap());
        assert_eq!(renderer.mode, Some("__svg-render"));
    }

    #[test]
    fn a_named_helper_takes_the_arguments_directly() {
        let log: crate::LogSink = std::sync::Arc::new(|_: &str| {});
        // any program that exists on every OS: the test binary itself
        let exe = std::env::current_exe().unwrap();
        let renderer = probe(exe.to_str().unwrap(), &log).unwrap();
        assert_eq!((renderer.program, renderer.mode), (exe, None));
        assert_eq!(probe("/nonexistent/render", &log), None);
    }
}
