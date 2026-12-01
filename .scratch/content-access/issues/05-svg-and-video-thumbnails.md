# 05: SVG and video thumbnails

**What to build:** SVG thumbnails through a pure-Rust rasterizer with scripts and external references disabled; video thumbnails through ffmpeg when probed present at start-up (logged once when absent), run as a subprocess with fixed arguments (one frame at ~10% or 1 s) and a timeout (stories 2, 7, 12).

**Blocked by:** 04

**Status:** done

- [x] An SVG with a script and an external image reference rasterizes without running or fetching either
- [x] With ffmpeg present, a short fixture video yields a thumbnail; the test is skipped when ffmpeg is absent
- [x] Without ffmpeg, video returns "none" and start-up logs the absence once
- [x] A hanging ffmpeg is killed at the timeout

## Comments

Decisions to confirm:

- SVG rasterizer is `resvg` 0.49 with default features off: no text/system fonts, no raster-image decoders, no svgz (decompression bombs). `<image>` hrefs of every kind, data URIs included, resolve to nothing: honouring them would need raster decoders and parse more untrusted nested input for little gain. Embedded text in SVGs is therefore not drawn.
- An SVG is scaled to fit the bucket in both directions (a 10x10 icon becomes 256x256 at bucket 256), unlike raster images which are never enlarged. Output is WebP (lossless, RGBA) in practice, since the canvas has alpha.
- Video frame is taken at 1 s, retrying at 0 s for shorter videos; ffprobe is not used, so "10% of the duration" is not implemented.
- ffmpeg input is stdin (the opened no-follow descriptor) read as `/dev/fd/0`, which reopens the same inode so it stays seekable (mp4 with the index at the end works). Defence in depth: `-protocol_whitelist file` and a `-format_whitelist` of common containers, so a playlist cannot pull in URLs or other files.
- New setting `ffmpeg_path` / `LOCATE64_FFMPEG_PATH` (default `ffmpeg` on `PATH`, `ContentSettings::ffmpeg_path`). Probed once at start-up with `-version` and a 5 s timeout; absence is logged once. A path that does not work is treated as absent.
- The ffmpeg deadline is the per-item timeout counted from when the job starts (the existing `run_limited` timeout also counts the permit wait, so a request can answer "none" slightly before ffmpeg is killed). The process group is killed and the child reaped; a timed-out job records its own failure in the negative cache.
- Video is only "Generate"d when ffmpeg was found; otherwise 204 without negative caching.
- SVG rasterizing runs in a separate process that the Server kills at the per-item timeout and reaps, because drawing cannot be interrupted and a few hundred bytes of filter, morphology or path can take minutes. The renderer is a hidden mode of the shipped binary: `locate64_server::svg_render::run_if_requested()` is the first call in the `locate64` binary's `main`, and the Server re-runs `current_exe` with `__svg-render <bucket> <max-source-bytes> <cpu-seconds>` (the default, empty `svg_renderer_path`). A non-empty `svg_renderer_path` / `LOCATE64_SVG_RENDERER_PATH` is an explicit helper that takes those arguments directly (the `locate64-svg-render` bin, used by the tests). The renderer has an empty environment, its own process group, reads the SVG from stdin (the already-opened file) and limits itself (RLIMIT_AS 1 GiB, RLIMIT_CPU as a backstop). The mode is not in the CLI's parser or help. Note: the GUI binary does not link the Server (only its tests do), so it does not carry the mode; it never serves thumbnails. An embedding that hosts the Server in another binary must call `run_if_requested()` first in its `main`, or set `svg_renderer_path`.
- `render_cost` is kept as a cheap pre-filter (filters by primitive weight and region, morphology/convolution by taps, `feImage` roots at every use, layers, paths by box times segments, a node cap), refused as `TooLarge` above 1G weighted pixel operations. One unit is about a plain-shape pixel (measured in release: about 500M per second; blur measured about nine times that per pixel). The earlier 500M-per-tenth-second calibration was wrong by about 50x and was misattributed; the figures here are from the re-review's measurements. Rough numbers; the deadline, not the estimate, is the bound.
- The size limit now applies only to images and SVG; videos are bounded by the timeout alone.
- ffmpeg runs with an empty environment except `LD_LIBRARY_PATH`, passed on only when the Server has it set (a bundled ffmpeg may need it) and from an absolute path resolved at start-up (a bare `ffmpeg_path` is searched for in the Server's `PATH`).
- Presence is now logged at start-up too (`ffmpeg found: <path>`), added by packaging-deployment/06; the absence line is unchanged.
