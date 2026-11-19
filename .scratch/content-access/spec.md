# Spec: Content access — thumbnails, previews and downloads

Status: ready-for-agent

Vocabulary follows CONTEXT.md. Decisions follow design.md §5 ("Content access"), §6 ("GUI — Thumbnails", "Web app") and §7, and ADR-0006 and ADR-0007. Builds on the Server (`.scratch/server/`), which stores the `content` Permission and defers everything else here. The search window (`.scratch/search-window/`, issues 11 and 13) decides when the Preview pane and Thumbnails view ask for content; this spec defines what they get back.

## Problem Statement

I can find files by name, but a name is often not enough: is `IMG_2041.jpg` the photo I want, is `notes.txt` the right version, what's inside `backup.zip`? Today I have to open each Hit in another app, and for Hits on a Server I can't open them at all unless I've mounted the share. I want a Thumbnails view that shows pictures and video frames, a Preview pane that shows text, images, PDFs, archive listings and plays audio/video, and a Download button in the browser. On a Server, only people with the `content` Permission may see any of this, and nobody may use it to read a file outside the indexed, allowed Roots. On my desktop, thumbnails for files on a slow network share must not drag whole video files over Wi-Fi.

## Solution

- **Server content endpoints** for thumbnails, previews and downloads, all gated by the `content` Permission in the caller's Rule set and resolved from a Published path to the Scan path only inside the Server (ADR-0006). A path must be an Entry of the current Index version that the caller can see; nothing else is ever opened.
- **Thumbnails** are generated on the Server with pure-Rust image decoders, plus video frames through ffmpeg when it is present at runtime, and cached on disk with LRU eviction (default cap 1 GB).
- **Previews:** text/code (first N KB), images, PDF, archive listings, and audio/video through HTTP range requests.
- **Downloads** with range support.
- **One content module** does the sniffing, text extraction, archive listing and thumbnail generation for both the Server and the native GUI, so a local file previews the same way a remote one does.
- **The GUI's thumbnail policy** picks a source for each Hit: the Server's thumbnails for Server Hits with `content`; OS thumbnailers for local disks; the built-in generator as fallback; and for network filesystems, local generation only for files up to 16 MB (configurable per mount), at most two at a time, never through OS thumbnailers, and switchable off with a "slow link" toggle.
- **The web app** renders previews with the browser's own media players and a bundled pdf.js.

## User Stories

### Thumbnails

1. As a user, I want image Hits to show thumbnails in the Thumbnails view, so that I can recognise photos at a glance.
2. As a user, I want video Hits to show a frame as a thumbnail when the Server has ffmpeg, so that I can tell videos apart.
3. As a user, I want thumbnails to respect EXIF orientation, so that portrait photos aren't sideways.
4. As a user, I want thumbnails sized to the Thumbnails-view slider without blurry upscaling, so that large previews look sharp.
5. As a user, I want a file type icon instead of a thumbnail for types that have none, so that the grid is never empty.
6. As a user, I want thumbnails to load lazily for the rows in view, so that scrolling a long result stays fast.
7. As a user, I want thumbnails for SVG files rasterized safely, so that I can see vector images without running their scripts.
8. As an Admin, I want generated thumbnails cached on disk and reused until the file's size or mtime changes, so that the Server doesn't regenerate them.
9. As an Admin, I want the thumbnail cache capped (default 1 GB) with LRU eviction, so that it can't fill `/config`.
10. As an Admin, I want a file that fails to decode remembered as "no thumbnail" for a while, so that broken files aren't retried on every scroll.
11. As an Admin, I want a concurrency limit and a time limit on thumbnail generation, so that one huge or malicious file can't stall the Server.
12. As an Admin, I want ffmpeg detected at runtime and its absence logged once, so that the `-ffmpeg` image is the only difference.
13. As an Admin, I want thumbnails generated only for files below a configurable size for formats that need a full decode, so that a 2 GB TIFF doesn't exhaust memory.

### Previews

14. As a user, I want a text or code file's first N KB shown in the Preview pane, so that I can check its contents without opening it.
15. As a user, I want text previews to handle UTF-8, UTF-16 with BOM and legacy encodings without crashing, so that old files show something readable.
16. As a user, I want binary files detected and not shown as garbage text, so that the Preview pane stays useful.
17. As a user, I want images shown in the Preview pane at a size that fits, so that I can look closer than the thumbnail.
18. As a web user, I want PDFs rendered in the Preview pane with pdf.js, so that I can read them in the browser.
19. As a web user, I want audio and video playable in the Preview pane with seeking, so that I can check media without downloading it.
20. As a user, I want an archive (zip, tar, tar.gz, tar.xz, tar.zst, tar.bz2, 7z) to show its listing (names, sizes, dates) in the Preview pane, so that I can see what's inside without extracting it.
21. As a user, I want long archive listings truncated with a count of what's left, so that a huge archive previews quickly.
22. As a user, I want encrypted or corrupt archives to show a clear message, so that I know why there's no listing.
23. As a GUI user, I want PDFs and audio/video in the Preview pane to show their thumbnail and basic metadata with an Open button, so that I get something useful even without an embedded renderer.
24. As a user, I want a folder in the Preview pane to show "Folder · N Entries · Folder size" (Folder size spec), so that folders preview too.
25. As a user, I want the Preview pane to say "no `content` Permission" for a Server Hit I may only see metadata for, so that I know it's a permission and not a bug.
26. As a user, I want the Preview pane to say when a file indexed earlier no longer exists on disk, so that I know the Index is stale.

### Downloads

27. As a web user, I want to download a Hit with the `content` Permission, so that I can get files the browser can't open directly.
28. As a web user, I want interrupted downloads to resume (HTTP range), so that large files survive a flaky connection.
29. As a web user, I want the downloaded file to keep its original name, including non-ASCII names, so that I don't have to rename it.
30. As a web user, I want Download unavailable (with a reason) for folders and symlinks, so that I'm not offered something that can't work.

### Access and safety

31. As an Admin, I want every thumbnail, preview and download request checked against the caller's Rule set for the `content` Permission, so that `metadata`-only Users never see file bytes.
32. As an Admin, I want content requests to accept only Published paths of Entries in the current Index version the caller can see, so that nobody can read excluded files, files outside Roots or files created after the last Update.
33. As an Admin, I want path traversal (`..`, encoded separators, symlinks escaping the Root) refused, so that the content API can't read arbitrary files.
34. As an Admin, I want symlinks never followed when serving content, matching how they are indexed, so that content access can't escape a Root.
35. As an Admin, I want content read through the Scan path and Published paths translated back only inside the Server, so that clients never see container paths (ADR-0006).
36. As an Admin, I want content served with `X-Content-Type-Options: nosniff`, a restrictive Content-Security-Policy and `Content-Disposition: attachment` for anything that a browser could execute (HTML, SVG, XML), so that a file on the share can't run script in the web app's origin.
37. As an Admin, I want content requests audit-logged (User, Database, path, kind), so that I can see who read what.
38. As an Admin, I want Roots mounted read-only to work for all content features, so that the Server never needs write access.

### GUI thumbnails

39. As a GUI user, I want Server Hits with `content` to always use the Server's thumbnails, so that remote files never need a local read.
40. As a GUI user, I want local files to use the OS thumbnail system (Windows shell, QuickLook, freedesktop thumbnail cache and thumbnailers), so that thumbnails look like everywhere else on my desktop.
41. As a GUI user, I want the built-in generator as a fallback when the OS has no thumbnail, so that common formats always work.
42. As a GUI user on a network share, I want local thumbnail generation limited to files up to 16 MB, so that videos aren't pulled over the network.
43. As a GUI user, I want that limit configurable per mount, so that a fast NAS can use a higher one.
44. As a GUI user on a network share, I want at most two thumbnails generated at a time, so that the share stays usable for others.
45. As a GUI user on a network share, I want OS thumbnailers never called, so that they can't read whole files behind my back.
46. As a GUI user, I want a "slow link" toggle that turns local generation off for network shares, so that I can stop all thumbnail traffic.
47. As a GUI user, I want network filesystems detected automatically, so that I don't have to configure each mount.
48. As a GUI user, I want locally generated thumbnails cached in the cache directory, so that the second view is instant.
49. As a GUI user, I want remapped Server Hits without `content` to be thumbnailed from the local path like local files (subject to the network rules), so that I still get thumbnails for shares I've mounted.

## Implementation Decisions

- **Content module** (new, native-only, shared by `locate64-server` and `locate64-gui`; a module in `locate64-core` behind a `content` feature or a small `locate64-content` crate). Interface (indicative): given an opened file handle plus its name, size and mtime:
  - `sniff` → content kind (text, image, svg, pdf, audio, video, archive, other) from extension plus magic bytes;
  - `text_preview(max_bytes)` → decoded text, detected encoding, truncated flag, or "binary";
  - `archive_listing(max_entries)` → entries (name, size, mtime, dir flag), truncated count, or a typed error (encrypted, corrupt, unsupported);
  - `thumbnail(size_bucket)` → encoded image or "none", applying EXIF orientation; SVG through a pure-Rust rasterizer with scripts and external references disabled; video through ffmpeg when available.
  All operations are bounded by byte, entry, pixel and time limits passed in by the caller. It does no path resolution or access checks.
- **Server content service** (`locate64-server`):
  - **Resolve:** (Database, Published path) → look up the Entry in the caller's Rule-set filtered view of the current Index version (404 if absent, 403 if visible but without `content`) → map to the Scan path via the Root → open with no-follow semantics and verify the opened file is a regular file inside the Root's Scan path. Symlink Entries never yield content.
  - **Thumbnails:** size buckets (e.g. 128, 256, 512 px) chosen by the client from the slider; output WebP (JPEG fallback). Cache key: (Scan path, size, mtime, bucket); disk cache under the data directory with LRU eviction and a byte cap (default 1 GB); negative entries with a TTL; a global generation concurrency limit and per-item timeout. ffmpeg is probed once at start-up (`ffmpeg -version`) and invoked as a subprocess with a time limit and fixed arguments (seek to ~10% or 1 s, one frame).
  - **Previews:** one endpoint returns a JSON preview descriptor by kind: text (with encoding and truncated flag), archive listing, image/pdf/media (with the URL of the raw-content endpoint to render or play), or "none" with a reason. Default text limit 64 KiB, archive listing limit 1,000 entries, both configurable.
  - **Raw content / downloads:** one endpoint streams file bytes with `Range`, `If-Range`, `ETag` (from size + mtime) and `Last-Modified`; `?download=1` sets `Content-Disposition: attachment` with an RFC 5987 filename. Types a browser could execute (HTML, SVG, XML, XHTML) are always attachment. All content responses carry `X-Content-Type-Options: nosniff` and `Content-Security-Policy: sandbox; default-src 'none'`.
  - **Endpoints** (indicative, under base path and `/api/v1`): `GET databases/{db}/thumbnail?path=…&size=…`, `GET databases/{db}/preview?path=…`, `GET databases/{db}/content?path=…[&download=1]`. Paths are Published paths in a query parameter (no path-segment encoding games). Errors use the existing `{code, message_id, args, status}` shape.
  - **Audit:** content requests go to the existing audit log (server issue 15) with User, Database, Published path and kind; thumbnail hits from cache are counted, not logged per request.
- **Web app:** previews render from the descriptor: plain text in a `<pre>` (never as HTML), images in `<img>`, PDFs in a bundled pdf.js viewer pointed at the raw-content URL, audio/video in native `<audio>`/`<video>` elements using range requests. Thumbnails use `<img loading="lazy">` with the bucket matching the slider. Cookie auth with the existing CSRF rules (GETs need no CSRF header).
- **GUI preview:** for Server Hits with `content`, the GUI uses the same endpoints; for local or remapped Hits it runs the content module on the local file. Text, images, archive listings and folders render in Slint. PDF and audio/video show the thumbnail, metadata and Open in v1 (no embedded PDF or media renderer in Slint).
- **GUI thumbnail policy** (`locate64-gui`, a pure decision function plus an executor): inputs are the Hit (Source, remapped local path or none, size, kind), whether its Server grants `content`, the filesystem kind of the local path (from a probe trait: `statfs` / `MNT_LOCAL` / `GetDriveType`), per-mount size limit (default 16 MB), the slow-link toggle and which OS thumbnailers exist. Output is one of: Server thumbnail, OS thumbnailer, built-in generator (with concurrency class "local" or "network"), or icon only. The executor enforces concurrency 2 for the network class and caches built-in results in the platform cache directory keyed like the Server cache.
- **OS thumbnailer backends** are behind a trait with per-OS implementations (`IShellItemImageFactory`, QuickLook `QLThumbnailGenerator`, freedesktop thumbnail cache lookup + `.thumbnailer` entries). They are only invoked for local filesystems.
- **Settings keys** (edited by the Settings window spec): per-mount network size limit, slow-link toggle, Server-side thumbnail cache cap, text preview limit, archive listing limit, generation concurrency.

## Testing Decisions

- **Two seams:**
  - **`/api/v1` over real HTTP (existing server seam).** Tests start the Server in-process with a temp data directory and Roots made of real fixture files on disk (small JPEG/PNG with EXIF rotation, SVG with a script, UTF-8/UTF-16/Latin-1/binary text files, zip/tar.gz/7z including an encrypted and a corrupt one, a short media file, a symlink pointing outside the Root, an excluded file, an HTML file), seed Users with `metadata` and `content` Permissions, and request thumbnails, previews and content. This covers the content module end to end.
  - **GUI thumbnail policy** through its public decision function with a fake filesystem-kind probe and fake OS-thumbnailer availability; the executor is tested with fake backends to check concurrency limits and caching.
- **A good test** checks external behaviour: files + rules + request in, status codes, headers, JSON descriptors and decoded image dimensions out. It does not compare thumbnail bytes or inspect the cache layout.
- **Cases to cover:**
  - access: `metadata` User gets 403 on every content endpoint; hidden Entry gets 404; excluded file, file outside Roots, file created after the last Update, `..` and encoded separators all 404; symlink Entry yields no content and a symlink escaping the Root is never followed;
  - thumbnails: dimensions within the bucket, EXIF orientation applied, SVG rasterized with script ignored, cache hit after the first request and regeneration after the file's mtime changes, negative cache for a corrupt file, size limit respected, cache cap evicts LRU, video thumbnails only when ffmpeg is present (test skipped otherwise);
  - previews: encodings decoded, binary detected, truncation flag at the limit; archive listings for each format, truncation count, encrypted and corrupt errors; folder descriptor;
  - downloads: full body, single range, resumption with `If-Range`, 416 for bad ranges, attachment for HTML/SVG, non-ASCII filename header, `nosniff` and CSP present;
  - Scan path vs Published path: requests use Published paths only and no response leaks a Scan path;
  - audit log entries for content requests;
  - GUI policy: Server Hit with `content` → Server; local disk → OS thumbnailer, else built-in; network mount → built-in only below the limit, never OS; slow link → icon only; per-mount override; network concurrency never exceeds 2.
- **Not tested automatically:** the real OS thumbnailer backends and the Slint/Svelte rendering (manual check per OS; consistent with the search-window spec's decision not to UI-test v1).
- **Prior art:** in-process Server + HTTP client with fixture Databases (`.scratch/server/issues/01`); core fixture trees (`.scratch/local-index-core/`). The repo has no code yet.

## Out of Scope

- Office document previews (design.md §1).
- Embedded PDF or media rendering in the Slint GUI (v1 shows thumbnail + Open).
- Extracting or downloading single files from inside archives.
- Transcoding media for the browser; files play only if the browser supports their format.
- Uploads, writes, renames or deletes of any kind.
- Live content search ("grep the Hits"), after v1.
- Thumbnails or previews in the CLI.
- Deciding when the Preview pane or Thumbnails view requests content (search-window spec).

## Further Notes

- The GUI's PDF/media fallback (thumbnail + metadata + Open) is a decision made in this spec because Slint has no built-in PDF or media widget; revisit if a lightweight pure-Rust PDF renderer proves good enough.
- WebP output, the size buckets and the default preview limits are decisions made here to fill gaps in design.md; tune after measuring.
- ffmpeg is a large attack surface. It runs as a subprocess with a timeout, on files the caller may already read, and only in the `-ffmpeg` image or where the Admin installed it.
