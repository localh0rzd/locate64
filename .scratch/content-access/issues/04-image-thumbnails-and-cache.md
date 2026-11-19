# 04: Image thumbnails with disk cache

**What to build:** `thumbnail(size_bucket)` in the content module for common raster formats with pure-Rust decoders and EXIF orientation, and `GET /api/v1/databases/{db}/thumbnail?path=…&size=…` (stories 1, 3–6, 8–11, 13). Buckets 128/256/512 px, WebP output (JPEG fallback), no upscaling. Disk cache under the data directory keyed by (Scan path, size, mtime, bucket), LRU with a byte cap (default 1 GB), negative entries with a TTL. Global generation concurrency limit, per-item timeout, and a maximum source size for full-decode formats.

**Blocked by:** 02

**Status:** ready-for-agent

- [ ] Output dimensions fit the bucket; small images are not upscaled; EXIF rotation applied
- [ ] Second request is a cache hit; changing the file's mtime regenerates
- [ ] A corrupt file is remembered as "no thumbnail" until the TTL
- [ ] A small cap evicts least-recently-used thumbnails
- [ ] Files over the size limit and non-image types return "none" (client shows the icon)
