# 05: SVG and video thumbnails

**What to build:** SVG thumbnails through a pure-Rust rasterizer with scripts and external references disabled; video thumbnails through ffmpeg when probed present at start-up (logged once when absent), run as a subprocess with fixed arguments (one frame at ~10% or 1 s) and a timeout (stories 2, 7, 12).

**Blocked by:** 04

**Status:** ready-for-agent

- [ ] An SVG with a script and an external image reference rasterizes without running or fetching either
- [ ] With ffmpeg present, a short fixture video yields a thumbnail; the test is skipped when ffmpeg is absent
- [ ] Without ffmpeg, video returns "none" and start-up logs the absence once
- [ ] A hanging ffmpeg is killed at the timeout
