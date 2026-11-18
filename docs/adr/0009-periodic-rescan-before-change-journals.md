# Updates are periodic full rescans; change journals come later

v1 builds each Index version from a parallel full scan, like locate32/updatedb. It works the same on every OS and on network mounts, where watchers and journals are unavailable. Instant updates via NTFS USN/MFT, FSEvents or fanotify are deferred. The Index format and engine already accept incremental change sets, so these can be added later as extra scanner backends without changing the format.
