//! The freedesktop OS thumbnailer (content-access/09): the shared thumbnail
//! cache of the Thumbnail Managing Standard, then `.thumbnailer` entries run
//! as subprocesses.
//!
//! Every directory and the `PATH` is injected through [`Freedesktop`], so
//! tests never touch the process environment. Generated thumbnails are not
//! written to the shared cache (other programs own and validate it); the
//! [`super::Executor`] keeps them in its own cache instead, so a repeat view
//! does not run the thumbnailer again. The shared cache is read first, so
//! anything a file manager made is reused.
//!
//! Blocking: [`Freedesktop::thumbnail`] reads files and waits for a
//! subprocess (bounded by the timeout). Call it from a worker thread.

use super::Image;
use locate64_core::content::ThumbnailLimits;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long a `.thumbnailer` may run before its process group is killed.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);

/// A thumbnail bigger than this is not read (cache file or thumbnailer output).
const MAX_PNG_BYTES: u64 = 16 << 20;

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// The freedesktop thumbnail cache and thumbnailers of this user.
#[derive(Clone, Debug)]
pub struct Freedesktop {
    /// `$XDG_CACHE_HOME`; thumbnails live in its `thumbnails` directory.
    pub cache_home: PathBuf,
    /// Where a `TryExec` or `Exec` program without a slash is searched; also
    /// the `PATH` the thumbnailer runs with.
    pub path_dirs: Vec<PathBuf>,
    pub timeout: Duration,
    /// Read once by [`Freedesktop::new`]; a thumbnailer installed later is
    /// found after a restart.
    entries: Vec<Entry>,
}

impl Freedesktop {
    /// Reads the `.thumbnailer` files in `thumbnailer_dirs` (most preferred
    /// first; a name in an earlier directory hides the same name in a later
    /// one; a file that cannot be read or parsed is skipped).
    pub fn new(
        cache_home: PathBuf,
        thumbnailer_dirs: &[PathBuf],
        path_dirs: Vec<PathBuf>,
        timeout: Duration,
    ) -> Freedesktop {
        Freedesktop {
            cache_home,
            path_dirs,
            timeout,
            entries: read_entries(thumbnailer_dirs),
        }
    }

    /// From `XDG_CACHE_HOME`, `XDG_DATA_HOME`, `XDG_DATA_DIRS` and `PATH`,
    /// with the standard defaults.
    pub fn from_env() -> Freedesktop {
        let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
        let home = var("HOME").map(PathBuf::from);
        let under_home = |rel: &str| home.as_ref().map(|h| h.join(rel));
        let cache_home = var("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| under_home(".cache"))
            .unwrap_or_default();
        let data_home = var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| under_home(".local/share"));
        let data_dirs =
            var("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        let thumbnailer_dirs: Vec<PathBuf> = data_home
            .into_iter()
            .chain(std::env::split_paths(&data_dirs))
            .filter(|d| d.is_absolute())
            .map(|d| d.join("thumbnailers"))
            .collect();
        let path_dirs = var("PATH")
            .map(|p| {
                std::env::split_paths(&p)
                    .filter(|d| d.is_absolute())
                    .collect()
            })
            .unwrap_or_default();
        Freedesktop::new(cache_home, &thumbnailer_dirs, path_dirs, DEFAULT_TIMEOUT)
    }

    /// Whether this machine has anything to ask: a thumbnail cache or at
    /// least one thumbnailer entry.
    pub fn is_available(&self) -> bool {
        self.cache_home.join("thumbnails").is_dir() || !self.entries.is_empty()
    }

    /// A cached thumbnail, else one made by a matching `.thumbnailer`,
    /// decoded within the core limits and shrunk to fit `bucket`. `None` when
    /// there is none, the output is not a usable image, or the file is marked
    /// as one the thumbnailers failed on; never an error.
    pub fn thumbnail(&self, path: &str, bucket: u32) -> Option<Image> {
        let png = self
            .lookup_cache(path, bucket)
            .or_else(|| self.run_thumbnailer(path, bucket))?;
        // the cache may hold a bigger size than asked for, and a thumbnailer's
        // output is untrusted: decode within limits and fit the bucket
        let thumb = locate64_core::content::thumbnail(
            std::io::Cursor::new(png),
            bucket,
            &ThumbnailLimits::default(),
        )
        .ok()?;
        Some(Image { bytes: thumb.bytes })
    }

    /// The URI of `path` and its mtime in seconds, as the cache records them.
    fn identity(path: &str) -> Option<(String, u64)> {
        let mtime = std::fs::metadata(path)
            .ok()?
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs();
        Some((file_uri(path)?, mtime))
    }

    /// Whether `file` is a PNG whose `Thumb::URI` and `Thumb::MTime` are
    /// `uri` and `mtime`; returns its bytes if so.
    fn matching_png(file: &Path, uri: &str, mtime: u64) -> Option<Vec<u8>> {
        let bytes = read_capped(file)?;
        let (cached_uri, cached_mtime) = png_thumb_text(&bytes)?;
        (cached_uri == uri && cached_mtime.trim().parse() == Ok(mtime)).then_some(bytes)
    }

    /// The PNG in the shared cache for `path` whose `Thumb::URI` and
    /// `Thumb::MTime` match the file now, from the size directory of
    /// `bucket` or a larger one. A thumbnail of a file that has changed since
    /// (a different mtime) is stale and is not used.
    fn lookup_cache(&self, path: &str, bucket: u32) -> Option<Vec<u8>> {
        let (uri, mtime) = Self::identity(path)?;
        let name = format!("{}.png", md5_hex(uri.as_bytes()));
        size_dirs_from(bucket).into_iter().find_map(|dir| {
            let file = self.cache_home.join("thumbnails").join(dir).join(&name);
            Self::matching_png(&file, &uri, mtime)
        })
    }

    /// Whether a thumbnailer already failed on the file as it is now: a
    /// marker in `thumbnails/fail/gnome-thumbnail-factory`.
    fn failed_before(&self, uri: &str, mtime: u64) -> bool {
        let name = format!("{}.png", md5_hex(uri.as_bytes()));
        let file = self
            .cache_home
            .join("thumbnails/fail/gnome-thumbnail-factory")
            .join(name);
        Self::matching_png(&file, uri, mtime).is_some()
    }

    /// Runs the first `.thumbnailer` that handles the file's MIME type and
    /// whose `TryExec` exists. No shell is involved and the environment is
    /// bare; the process group is killed on timeout. The thumbnailer is not
    /// sandboxed (accepted risk, see the ticket).
    fn run_thumbnailer(&self, path: &str, bucket: u32) -> Option<Vec<u8>> {
        let (uri, mtime) = Self::identity(path)?;
        if self.failed_before(&uri, mtime) {
            return None;
        }
        let name = Path::new(path).file_name()?.to_str()?;
        let mut head = [0u8; locate64_core::content::SNIFF_BYTES];
        let n = std::io::Read::read(&mut std::fs::File::open(path).ok()?, &mut head).ok()?;
        let mime = locate64_core::content::mime_for(name, &head[..n])?;
        let entry = self
            .entries
            .iter()
            .find(|e| e.handles(mime) && e.try_exec_ok(&self.path_dirs))?;
        let dir = tempfile::Builder::new()
            .prefix("locate64-thumb-")
            .tempdir()
            .ok()?;
        let out = dir.path().join("out.png");
        let mut argv = expand_exec(&entry.exec, path, &out, bucket, &uri)?;
        // the program is looked up in the same directories TryExec used and
        // that the child gets as its PATH
        argv[0] = resolve_program(&argv[0], &self.path_dirs)?;
        let (program, args) = argv.split_first()?;
        let mut command = Command::new(program);
        command
            .args(args)
            .env_clear()
            .env("PATH", std::env::join_paths(&self.path_dirs).ok()?)
            .env("LANG", "C.UTF-8")
            .current_dir(dir.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        if !run_bounded(&mut command, self.timeout) {
            return None;
        }
        let bytes = read_capped(&out)?;
        bytes.starts_with(PNG_SIGNATURE).then_some(bytes)
    }
}

/// All entries of the `.thumbnailer` files in `dirs`.
fn read_entries(dirs: &[PathBuf]) -> Vec<Entry> {
    let mut seen = std::collections::HashSet::new();
    let mut entries = Vec::new();
    for dir in dirs {
        let Ok(read) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<_> = read
            .flatten()
            .filter(|f| f.file_name().to_string_lossy().ends_with(".thumbnailer"))
            .collect();
        files.sort_by_key(|f| f.file_name());
        for file in files {
            if !seen.insert(file.file_name()) {
                continue;
            }
            if let Some(entry) = std::fs::read_to_string(file.path())
                .ok()
                .and_then(|t| Entry::parse(&t))
            {
                entries.push(entry);
            }
        }
    }
    entries
}

/// An executable `program` as an absolute path: itself when it has a slash,
/// else the first match in `path_dirs`.
fn resolve_program(program: &str, path_dirs: &[PathBuf]) -> Option<String> {
    let found = if program.contains('/') {
        PathBuf::from(program)
    } else {
        path_dirs
            .iter()
            .map(|d| d.join(program))
            .find(|p| p.is_absolute() && is_executable(p))?
    };
    // a relative program would run from whatever directory the child has
    (found.is_absolute() && is_executable(&found)).then(|| found.to_string_lossy().into_owned())
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Size directories to try for `bucket` pixels: the one that holds it, then
/// the larger ones.
fn size_dirs_from(bucket: u32) -> Vec<&'static str> {
    const DIRS: [(u32, &str); 4] = [
        (128, "normal"),
        (256, "large"),
        (512, "x-large"),
        (1024, "xx-large"),
    ];
    let start = DIRS
        .iter()
        .position(|(size, _)| *size >= bucket)
        .unwrap_or(DIRS.len() - 1);
    DIRS[start..].iter().map(|(_, name)| *name).collect()
}

/// The `file://` URI of an absolute path, percent-encoded the way GLib's
/// `g_filename_to_uri` does (what the programs that fill the cache use, and
/// the thumbnail's name is the MD5 of it): ASCII letters, digits and
/// `-_.~!$&'()*+,=:@/` stay (`;` is encoded, as GLib does), every other byte is `%XX` in upper case.
fn file_uri(path: &str) -> Option<String> {
    if !path.starts_with('/') {
        return None;
    }
    let mut uri = String::from("file://");
    for &b in path.as_bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~!$&'()*+,=:@/".contains(&b) {
            uri.push(char::from(b));
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    Some(uri)
}

/// The bytes of `file`, or `None` when it cannot be read or is over
/// [`MAX_PNG_BYTES`]. Reads at most one byte past the cap, whatever the file
/// does meanwhile.
fn read_capped(file: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(file)
        .ok()?
        .take(MAX_PNG_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_PNG_BYTES).then_some(bytes)
}

/// `Thumb::URI` and `Thumb::MTime` from the `tEXt` chunks of a PNG. A
/// truncated final chunk ends the scan; what was found before it counts.
fn png_thumb_text(png: &[u8]) -> Option<(String, String)> {
    let mut rest = png.strip_prefix(PNG_SIGNATURE)?;
    let (mut uri, mut mtime) = (None, None);
    while rest.len() >= 8 {
        let len = u32::from_be_bytes(rest[..4].try_into().ok()?) as usize;
        let kind = &rest[4..8];
        if kind == b"IEND" {
            break;
        }
        let Some(data) = 8usize.checked_add(len).and_then(|end| rest.get(8..end)) else {
            break;
        };
        if kind == b"tEXt"
            && let Some(nul) = data.iter().position(|b| *b == 0)
        {
            // Latin-1; the URI is ASCII after encoding and the mtime digits
            let text: String = data[nul + 1..].iter().map(|b| char::from(*b)).collect();
            match &data[..nul] {
                b"Thumb::URI" => uri = Some(text),
                b"Thumb::MTime" => mtime = Some(text),
                _ => {}
            }
        }
        // 4 bytes of CRC follow the data
        rest = rest.get(12 + len..).unwrap_or_default();
    }
    Some((uri?, mtime?))
}

/// One `[Thumbnailer Entry]`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    try_exec: Option<String>,
    exec: String,
    mime_types: Vec<String>,
}

impl Entry {
    fn parse(text: &str) -> Option<Entry> {
        let mut in_entry = false;
        let (mut try_exec, mut exec, mut mimes) = (None, None, Vec::new());
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                in_entry = line == "[Thumbnailer Entry]";
            } else if in_entry && !line.starts_with('#') {
                let Some((key, value)) = line.split_once('=') else {
                    continue;
                };
                let value = value.trim();
                match key.trim() {
                    "TryExec" => try_exec = Some(value.to_string()),
                    "Exec" => exec = Some(value.to_string()),
                    "MimeType" => {
                        mimes = value
                            .split(';')
                            .filter(|m| !m.is_empty())
                            .map(|m| m.to_ascii_lowercase())
                            .collect()
                    }
                    _ => {}
                }
            }
        }
        Some(Entry {
            try_exec: try_exec.filter(|t| !t.is_empty()),
            exec: exec.filter(|e| !e.is_empty())?,
            mime_types: mimes,
        })
    }

    fn handles(&self, mime: &str) -> bool {
        self.mime_types.iter().any(|m| m == mime)
    }

    /// `TryExec` names an executable file (an absolute path, or found in
    /// `path_dirs`); no `TryExec` always passes.
    fn try_exec_ok(&self, path_dirs: &[PathBuf]) -> bool {
        let Some(name) = &self.try_exec else {
            return true;
        };
        resolve_program(name, path_dirs).is_some_and(|p| is_executable(Path::new(&p)))
    }
}

/// Splits `exec` into words (Desktop Entry quoting: double quotes group, a
/// backslash inside them escapes) and expands `%i` (input path), `%o` (output
/// path), `%s` (size), `%u` (input URI) and `%%` inside each word. Every word
/// becomes exactly one argument, whatever the values hold, so no value can
/// add or split arguments. Any other `%x` code makes the entry unusable.
fn expand_exec(
    exec: &str,
    input: &str,
    output: &Path,
    size: u32,
    uri: &str,
) -> Option<Vec<String>> {
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let (mut quoted, mut started) = (false, false);
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            '\\' if quoted => word.push(chars.next()?),
            c if c.is_whitespace() && !quoted => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            '%' => {
                started = true;
                match chars.next()? {
                    'i' => word.push_str(input),
                    'o' => word.push_str(&output.to_string_lossy()),
                    's' => word.push_str(&size.to_string()),
                    'u' => word.push_str(uri),
                    '%' => word.push('%'),
                    _ => return None,
                }
            }
            c => {
                word.push(c);
                started = true;
            }
        }
    }
    if quoted {
        return None;
    }
    if started {
        words.push(word);
    }
    (!words.is_empty()).then_some(words)
}

/// Runs `command` (already set up as its own process group leader) and waits
/// at most `timeout`. On timeout the whole group is killed. The child is
/// always reaped. `true` when it exited with success in time.
fn run_bounded(command: &mut Command, timeout: Duration) -> bool {
    let Ok(mut child) = command.spawn() else {
        return false;
    };
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                // the child is not reaped yet, so its pid still names its group
                // SAFETY: plain signal to a process group this call created.
                unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// The MD5 of `data` as lower-case hex: the cache file name is defined as
/// the MD5 of the URI.
fn md5_hex(data: &[u8]) -> String {
    use md5::{Digest, Md5};
    Md5::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::thumbnails::tests::TINY_PNG as PNG;

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut c = (data.len() as u32).to_be_bytes().to_vec();
        c.extend_from_slice(kind);
        c.extend_from_slice(data);
        let mut checked = kind.to_vec();
        checked.extend_from_slice(data);
        c.extend_from_slice(&crc32(&checked).to_be_bytes());
        c
    }

    /// A grey `side` x `side` PNG (stored, uncompressed) with the given texts.
    fn grey_png(side: u32, texts: &[(&str, &str)]) -> Vec<u8> {
        let mut png = PNG_SIGNATURE.to_vec();
        let mut header = side.to_be_bytes().to_vec();
        header.extend_from_slice(&side.to_be_bytes());
        header.extend_from_slice(&[8, 0, 0, 0, 0]);
        png.extend(chunk(b"IHDR", &header));
        for (key, value) in texts {
            png.extend(chunk(b"tEXt", format!("{key}\0{value}").as_bytes()));
        }
        let mut raw = Vec::new();
        for _ in 0..side {
            raw.push(0);
            raw.extend(std::iter::repeat_n(128u8, side as usize));
        }
        let mut z = vec![0x78, 0x01];
        let blocks: Vec<&[u8]> = raw.chunks(60_000).collect();
        for (i, block) in blocks.iter().enumerate() {
            z.push(u8::from(i + 1 == blocks.len()));
            z.extend_from_slice(&(block.len() as u16).to_le_bytes());
            z.extend_from_slice(&(!(block.len() as u16)).to_le_bytes());
            z.extend_from_slice(block);
        }
        let (mut a, mut b) = (1u32, 0u32);
        for &x in &raw {
            a = (a + u32::from(x)) % 65521;
            b = (b + a) % 65521;
        }
        z.extend_from_slice(&((b << 16) | a).to_be_bytes());
        png.extend(chunk(b"IDAT", &z));
        png.extend(chunk(b"IEND", b""));
        png
    }

    fn thumb_png(side: u32, uri: &str, mtime: &str) -> Vec<u8> {
        grey_png(side, &[("Thumb::URI", uri), ("Thumb::MTime", mtime)])
    }

    fn mtime_of(path: &Path) -> u64 {
        std::fs::metadata(path)
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    fn dims(image: &Image) -> (u32, u32) {
        let t = locate64_core::content::thumbnail(
            std::io::Cursor::new(&image.bytes),
            u32::MAX,
            &ThumbnailLimits::default(),
        )
        .unwrap();
        (t.width, t.height)
    }

    struct Setup {
        _dir: tempfile::TempDir,
        root: PathBuf,
    }

    impl Setup {
        fn new() -> Setup {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().to_path_buf();
            std::fs::create_dir_all(root.join("thumbnailers")).unwrap();
            Setup { _dir: dir, root }
        }

        /// A backend over this setup; entries are read now, so add
        /// thumbnailers first.
        fn fd(&self) -> Freedesktop {
            self.fd_with(vec!["/usr/bin".into(), "/bin".into()])
        }

        fn fd_with(&self, path_dirs: Vec<PathBuf>) -> Freedesktop {
            Freedesktop::new(
                self.root.join("cache"),
                &[self.root.join("thumbnailers")],
                path_dirs,
                Duration::from_secs(10),
            )
        }

        fn put_cached(&self, dir_in_thumbnails: &str, file: &str, png: &[u8]) {
            let uri = file_uri(file).unwrap();
            let dir = self.root.join("cache/thumbnails").join(dir_in_thumbnails);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(format!("{}.png", md5_hex(uri.as_bytes()))), png).unwrap();
        }
    }

    /// A thumbnailer entry running `body` as a `sh` script (no exec bit
    /// needed); `%i %o %s` arrive as `$1 $2 $3`.
    fn add_thumbnailer(s: &Setup, name: &str, mime: &str, body: &str) {
        let script = s.root.join(format!("{name}.sh"));
        std::fs::write(&script, body).unwrap();
        std::fs::write(
            s.root.join("thumbnailers").join(format!("{name}.thumbnailer")),
            format!(
                "[Thumbnailer Entry]\nTryExec=/bin/sh\nExec=/bin/sh {} %i %o %s\nMimeType={mime};\n",
                script.display()
            ),
        )
        .unwrap();
    }

    /// A 256 px grey PNG on disk for thumbnailer scripts to copy.
    fn png_fixture(s: &Setup) -> PathBuf {
        let p = s.root.join("fixture.png");
        std::fs::write(&p, grey_png(256, &[])).unwrap();
        p
    }

    #[test]
    fn md5_matches_the_rfc_vectors() {
        assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            md5_hex(
                b"12345678901234567890123456789012345678901234567890123456789012345678901234567890"
            ),
            "57edf4a22be3c955ac49da2e2107b67a"
        );
    }

    #[test]
    fn tiny_png_constant_decodes() {
        let image = Image {
            bytes: PNG.to_vec(),
        };
        assert_eq!(dims(&image), (1, 1));
    }

    #[test]
    fn uri_is_percent_encoded_and_named_by_its_md5() {
        let uri = file_uri("/home/jens/photo album/exam.png").unwrap();
        assert_eq!(uri, "file:///home/jens/photo%20album/exam.png");
        // md5sum of that string
        assert_eq!(md5_hex(uri.as_bytes()), "9d9bbb119190d47bf92f9ef2c7564fd6");
        assert_eq!(
            file_uri("/a/b#c%d?e é.png").unwrap(),
            "file:///a/b%23c%25d%3Fe%20%C3%A9.png"
        );
        // GLib encodes ; (g_filename_to_uri("/a;b") is file:///a%3Bb)
        assert_eq!(file_uri("/a;b").unwrap(), "file:///a%3Bb");
        assert_eq!(file_uri("/a+b,c=d@e:f").unwrap(), "file:///a+b,c=d@e:f");
        assert_eq!(file_uri("relative/x.png"), None);
    }

    #[test]
    fn size_directory_follows_the_bucket() {
        assert_eq!(
            size_dirs_from(128),
            ["normal", "large", "x-large", "xx-large"]
        );
        assert_eq!(size_dirs_from(256), ["large", "x-large", "xx-large"]);
        assert_eq!(size_dirs_from(512), ["x-large", "xx-large"]);
        assert_eq!(size_dirs_from(5000), ["xx-large"]);
    }

    #[test]
    fn cache_hit_needs_matching_uri_and_mtime() {
        let s = Setup::new();
        let file = s.root.join("pic.png");
        std::fs::write(&file, PNG).unwrap();
        let path = file.to_str().unwrap();
        let uri = file_uri(path).unwrap();
        let mtime = mtime_of(&file).to_string();
        let fd = s.fd();
        // valid, in the directory of the bucket
        s.put_cached("large", path, &thumb_png(256, &uri, &mtime));
        assert!(fd.lookup_cache(path, 256).is_some());
        // a smaller bucket is served by the larger directory, a larger is not
        assert!(fd.lookup_cache(path, 128).is_some());
        assert!(fd.lookup_cache(path, 512).is_none());
        // the MTime text is compared as a number
        s.put_cached("large", path, &thumb_png(256, &uri, &format!(" {mtime}\n")));
        assert!(fd.lookup_cache(path, 256).is_some());
        // stale: the file changed after the thumbnail was made
        s.put_cached("large", path, &thumb_png(256, &uri, "1"));
        assert!(fd.lookup_cache(path, 256).is_none());
        // right name, wrong URI inside
        s.put_cached("large", path, &thumb_png(256, "file:///other.png", &mtime));
        assert!(fd.lookup_cache(path, 256).is_none());
        // no Thumb:: texts at all
        s.put_cached("large", path, &grey_png(256, &[]));
        assert!(fd.lookup_cache(path, 256).is_none());
    }

    #[test]
    fn a_cached_thumbnail_bigger_than_the_bucket_is_shrunk_to_it() {
        let s = Setup::new();
        let file = s.root.join("pic.png");
        std::fs::write(&file, PNG).unwrap();
        let path = file.to_str().unwrap();
        let uri = file_uri(path).unwrap();
        let mtime = mtime_of(&file).to_string();
        s.put_cached("x-large", path, &thumb_png(300, &uri, &mtime));
        let image = s.fd().thumbnail(path, 128).unwrap();
        let (w, h) = dims(&image);
        assert!(w.max(h) <= 128 && w.max(h) > 0, "{w}x{h}");
    }

    #[test]
    fn png_text_survives_a_truncated_last_chunk() {
        let full = thumb_png(8, "file:///x", "5");
        // cut inside the IDAT chunk: the texts come before it
        let idat = full.windows(4).position(|w| w == b"IDAT").unwrap();
        let cut = &full[..idat + 10];
        assert_eq!(
            png_thumb_text(cut),
            Some(("file:///x".to_string(), "5".to_string()))
        );
        assert_eq!(png_thumb_text(&full[..20]), None);
    }

    #[test]
    fn oversized_files_are_not_read() {
        let s = Setup::new();
        let big = s.root.join("big");
        let f = std::fs::File::create(&big).unwrap();
        f.set_len(MAX_PNG_BYTES + 1).unwrap();
        assert!(read_capped(&big).is_none());
        let ok = s.root.join("ok");
        std::fs::write(&ok, b"abc").unwrap();
        assert_eq!(read_capped(&ok).unwrap(), b"abc");
        assert!(read_capped(&s.root.join("missing")).is_none());
    }

    #[test]
    fn thumbnailer_entry_parses_and_matches() {
        let e = Entry::parse(
            "# c\n[Other]\nExec=no\n[Thumbnailer Entry]\nTryExec=conv\nExec=conv %i %o\nMimeType=image/PNG;application/pdf;\n",
        )
        .unwrap();
        assert_eq!(e.try_exec.as_deref(), Some("conv"));
        assert_eq!(e.exec, "conv %i %o");
        assert!(e.handles("image/png") && e.handles("application/pdf"));
        assert!(!e.handles("video/mp4"));
        assert_eq!(Entry::parse("[Thumbnailer Entry]\nMimeType=a/b\n"), None);
    }

    #[test]
    fn exec_expands_codes_into_separate_arguments_without_a_shell() {
        let out = Path::new("/tmp/o dir/out.png");
        let argv = expand_exec(
            r#"conv -s %s "a b" %i %o %u 100%% x%i"#,
            "/p/a b; rm -rf $HOME `x`.png",
            out,
            256,
            "file:///u",
        )
        .unwrap();
        assert_eq!(
            argv,
            [
                "conv",
                "-s",
                "256",
                "a b",
                "/p/a b; rm -rf $HOME `x`.png",
                "/tmp/o dir/out.png",
                "file:///u",
                "100%",
                "x/p/a b; rm -rf $HOME `x`.png",
            ]
        );
        assert_eq!(expand_exec("conv %z", "/a", out, 1, "u"), None);
        assert_eq!(expand_exec("conv \"open", "/a", out, 1, "u"), None);
        assert_eq!(expand_exec("   ", "/a", out, 1, "u"), None);
    }

    #[test]
    fn thumbnailer_subprocess_makes_an_image_within_the_bucket() {
        let s = Setup::new();
        let fixture = png_fixture(&s);
        let source = s.root.join("photo.jpg");
        std::fs::write(&source, b"\xff\xd8\xffnot really").unwrap();
        // records its arguments so the test sees what it was given
        add_thumbnailer(
            &s,
            "fake",
            "image/jpeg",
            &format!(
                "echo \"$3 $(env | wc -l)\" > {r}/args; cp {f} \"$2\"\n",
                r = s.root.display(),
                f = fixture.display()
            ),
        );
        let image = s.fd().thumbnail(source.to_str().unwrap(), 128).unwrap();
        let (w, h) = dims(&image);
        assert!(w.max(h) <= 128 && w.max(h) > 0, "{w}x{h}");
        let args = std::fs::read_to_string(s.root.join("args")).unwrap();
        let (size, env_vars) = args.trim().split_once(' ').unwrap();
        assert_eq!(size, "128");
        // PATH and LANG, plus what sh adds itself (PWD, SHLVL, _)
        assert!(env_vars.parse::<u32>().unwrap() <= 6, "{args}");
    }

    #[test]
    fn thumbnailer_program_is_looked_up_in_the_path_dirs_it_runs_with() {
        let s = Setup::new();
        let bin = s.root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::os::unix::fs::symlink("/bin/sh", bin.join("mysh")).unwrap();
        let script = s.root.join("p.sh");
        // only builtins: PATH holds nothing but the injected directory
        std::fs::write(
            &script,
            format!("echo \"$PATH\" > {}/path\n: > \"$1\"\n", s.root.display()),
        )
        .unwrap();
        std::fs::write(
            s.root.join("thumbnailers/p.thumbnailer"),
            format!(
                "[Thumbnailer Entry]\nTryExec=mysh\nExec=mysh {} %o\nMimeType=image/jpeg;\n",
                script.display()
            ),
        )
        .unwrap();
        let source = s.root.join("a.jpg");
        std::fs::write(&source, b"\xff\xd8\xff").unwrap();
        // not in the default dirs: neither TryExec nor Exec resolve
        let _ = s.fd().thumbnail(source.to_str().unwrap(), 128);
        assert!(!s.root.join("path").exists());
        // in the injected dir: it runs, with that dir as PATH
        let _ = s
            .fd_with(vec![bin.clone()])
            .thumbnail(source.to_str().unwrap(), 128);
        assert_eq!(
            std::fs::read_to_string(s.root.join("path")).unwrap().trim(),
            bin.to_str().unwrap()
        );
    }

    #[test]
    fn only_absolute_executables_are_resolved() {
        let s = Setup::new();
        // an empty or relative PATH entry would mean the current directory
        assert_eq!(resolve_program("sh", &[PathBuf::new(), "bin".into()]), None);
        assert_eq!(
            resolve_program("sh", &["/bin".into()]).as_deref(),
            Some("/bin/sh")
        );
        assert_eq!(resolve_program("./x", &["/bin".into()]), None);
        assert_eq!(resolve_program("bin/sh", &["/".into()]), None);
        assert_eq!(resolve_program("/bin/sh", &[]).as_deref(), Some("/bin/sh"));
        assert_eq!(resolve_program("/no/such", &[]), None);
        // a plain file without the exec bit
        let f = s.root.join("plain");
        std::fs::write(&f, "x").unwrap();
        assert_eq!(resolve_program(f.to_str().unwrap(), &[]), None);
    }

    #[test]
    fn thumbnailer_for_another_type_or_missing_tryexec_or_failure_gives_none() {
        let s = Setup::new();
        let source = s.root.join("clip.mp4");
        std::fs::write(&source, b"data").unwrap();
        let path = source.to_str().unwrap();
        add_thumbnailer(&s, "pdf-only", "application/pdf", "cp /dev/null \"$2\"\n");
        assert!(s.fd().thumbnail(path, 128).is_none());
        add_thumbnailer(&s, "failing", "video/mp4", "exit 3\n");
        assert!(s.fd().thumbnail(path, 128).is_none());
        // exits 0 but writes something that is not a PNG
        add_thumbnailer(&s, "junk", "video/mp4", "echo hi > \"$2\"\n");
        assert!(s.fd().thumbnail(path, 128).is_none());
        // a PNG signature on garbage does not decode
        add_thumbnailer(
            &s,
            "junk",
            "video/mp4",
            "printf '\\211PNG\\r\\n\\032\\nxxxx' > \"$2\"\n",
        );
        assert!(s.fd().thumbnail(path, 128).is_none());
        std::fs::write(
            s.root.join("thumbnailers/junk.thumbnailer"),
            "[Thumbnailer Entry]\nTryExec=/no/such/prog\nExec=/bin/sh -c true\nMimeType=video/mp4;\n",
        )
        .unwrap();
        assert!(s.fd().thumbnail(path, 128).is_none());
    }

    #[test]
    fn a_fail_marker_for_the_current_file_skips_the_thumbnailer() {
        let s = Setup::new();
        let fixture = png_fixture(&s);
        let source = s.root.join("v.mp4");
        std::fs::write(&source, b"data").unwrap();
        let path = source.to_str().unwrap();
        let uri = file_uri(path).unwrap();
        let mtime = mtime_of(&source).to_string();
        add_thumbnailer(
            &s,
            "ok",
            "video/mp4",
            &format!("cp {} \"$2\"\n", fixture.display()),
        );
        // a marker for an older version of the file does not count
        s.put_cached(
            "fail/gnome-thumbnail-factory",
            path,
            &thumb_png(1, &uri, "1"),
        );
        assert!(s.fd().thumbnail(path, 128).is_some());
        s.put_cached(
            "fail/gnome-thumbnail-factory",
            path,
            &thumb_png(1, &uri, &mtime),
        );
        assert!(s.fd().thumbnail(path, 128).is_none());
    }

    #[test]
    fn hanging_thumbnailer_is_killed_with_its_children_at_the_timeout() {
        let s = Setup::new();
        let source = s.root.join("slow.jpg");
        std::fs::write(&source, b"\xff\xd8\xff").unwrap();
        let pidfile = s.root.join("child.pid");
        add_thumbnailer(
            &s,
            "hang",
            "image/jpeg",
            &format!("sleep 60 &\necho $! > {}\nwait\n", pidfile.display()),
        );
        let mut fd = s.fd();
        fd.timeout = Duration::from_millis(300);
        let started = Instant::now();
        assert!(fd.thumbnail(source.to_str().unwrap(), 128).is_none());
        assert!(started.elapsed() < Duration::from_secs(5));
        let pid: libc::pid_t = std::fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // the grandchild dies with the group (init reaps it a moment later)
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            // SAFETY: signal 0 only probes for existence.
            let alive = unsafe { libc::kill(pid, 0) } == 0
                && !std::fs::read_to_string(format!("/proc/{pid}/stat"))
                    .is_ok_and(|t| t.contains(") Z"));
            if !alive {
                break;
            }
            assert!(Instant::now() < deadline, "child {pid} survived the kill");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn entries_are_found_in_every_dir_and_the_first_name_wins() {
        let s = Setup::new();
        let second = s.root.join("second");
        std::fs::create_dir_all(&second).unwrap();
        let entry = |exec: &str| format!("[Thumbnailer Entry]\nExec={exec}\nMimeType=image/png;\n");
        std::fs::write(s.root.join("thumbnailers/a.thumbnailer"), entry("first")).unwrap();
        std::fs::write(second.join("a.thumbnailer"), entry("hidden")).unwrap();
        std::fs::write(second.join("b.thumbnailer"), entry("second")).unwrap();
        std::fs::write(second.join("c.txt"), entry("ignored")).unwrap();
        let fd = Freedesktop::new(
            s.root.join("cache"),
            &[s.root.join("thumbnailers"), second],
            vec![],
            DEFAULT_TIMEOUT,
        );
        let execs: Vec<_> = fd.entries.iter().map(|e| e.exec.as_str()).collect();
        assert_eq!(execs, ["first", "second"]);
        assert!(fd.is_available());
    }

    #[test]
    fn entries_are_read_once() {
        let s = Setup::new();
        let fd = s.fd();
        assert!(!fd.is_available());
        add_thumbnailer(&s, "late", "image/png", "true\n");
        assert!(!fd.is_available());
        assert!(s.fd().is_available());
    }

    #[test]
    fn from_env_builds_dirs_from_the_xdg_variables() {
        // reads only; the variables themselves are not changed
        let fd = Freedesktop::from_env();
        assert_eq!(fd.timeout, DEFAULT_TIMEOUT);
    }
}
