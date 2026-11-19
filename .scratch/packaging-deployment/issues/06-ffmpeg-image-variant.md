# 06: `-ffmpeg` image variant

**What to build:** A variant adding a static ffmpeg in `/usr/local/bin`, tagged with a `-ffmpeg` suffix (story 16).

**Blocked by:** 04; external prerequisite: `.scratch/content-access/issues/05` (ffmpeg probing)

**Status:** ready-for-agent

- [ ] The `-ffmpeg` image reports ffmpeg present at start-up; the plain image reports it absent
- [ ] A fixture video gets a thumbnail in the `-ffmpeg` image
