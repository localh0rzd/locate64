//! One GUI per user (Unix): the first launch takes a per-user lock and listens
//! on a Unix domain socket in the runtime directory; a later launch hands its
//! message (a `locate64://` link, or nothing) to the first and exits.
//! Windows will use a named pipe (not written yet). macOS runs this same
//! guard, but a link clicked there arrives as an Apple Event (`kAEGetURL`),
//! which is not handled yet.

use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const LOCK_NAME: &str = "locate64-gui.lock";
const SOCKET_NAME: &str = "locate64-gui.sock";
/// Longest message accepted; a link is far shorter. Longer ones are dropped.
const MAX_MESSAGE: usize = 16 * 1024;

/// The waits of the handshake. The shipped values are [`Timing::default`];
/// a test passes short ones.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// How long one connection may take in all to send its message.
    pub peer_timeout: Duration,
    /// How long a later launch waits for the first to start listening.
    pub connect_wait: Duration,
    /// How long a later launch waits for the first to take the message (the
    /// first may still be starting up).
    pub ack_wait: Duration,
    /// How long a later launch pauses before it looks at the lock again.
    pub retry: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            peer_timeout: Duration::from_secs(2),
            connect_wait: Duration::from_secs(5),
            ack_wait: Duration::from_secs(10),
            retry: Duration::from_millis(25),
        }
    }
}

/// What a launch turned out to be.
pub enum Launch {
    /// The first launch: this process is the instance.
    Primary(Primary),
    /// Another instance exists and has the message; exit.
    Forwarded,
}

/// The running instance: holds the lock and the socket.
pub struct Primary {
    lock: std::fs::File,
    listener: UnixListener,
    peer_timeout: Duration,
}

/// Why a launch could not tell whether it is the first.
#[derive(Debug)]
pub enum AcquireError {
    /// No lock or socket could be made: nothing guards the launch, which may
    /// run on its own.
    Setup(io::Error),
    /// Another instance holds the lock but did not take the message: this
    /// launch must not start a second GUI.
    Forward(io::Error),
}

impl std::fmt::Display for AcquireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AcquireError::Setup(e) => write!(f, "no single-instance guard: {e}"),
            AcquireError::Forward(e) => {
                write!(f, "the running locate64-gui did not take the link: {e}")
            }
        }
    }
}

impl std::error::Error for AcquireError {}

/// The per-user directory for the lock and the socket: `$XDG_RUNTIME_DIR`,
/// or a private directory in the temp directory.
pub fn runtime_dir() -> io::Result<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    // SAFETY: geteuid has no preconditions.
    let uid = unsafe { libc::geteuid() };
    let dir = std::env::temp_dir().join(format!("locate64-{uid}"));
    match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let meta = std::fs::symlink_metadata(&dir)?;
    // Someone else's (or a link): do not put a socket there.
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the runtime directory is not private to this user",
        ));
    }
    Ok(dir)
}

/// Becomes the instance, or hands `message` to the one that exists.
/// `dir` is where the lock and socket live (see [`runtime_dir`]). While
/// another instance holds the lock this never becomes the instance: it
/// retries (the instance may be starting, or exiting) and then fails.
pub fn acquire(dir: &Path, message: &str) -> Result<Launch, AcquireError> {
    acquire_with(dir, message, Timing::default())
}

/// [`acquire`] with the given waits.
pub fn acquire_with(dir: &Path, message: &str, timing: Timing) -> Result<Launch, AcquireError> {
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(LOCK_NAME))
        .map_err(AcquireError::Setup)?;
    let socket = dir.join(SOCKET_NAME);
    let start = Instant::now();
    loop {
        // SAFETY: the descriptor is open for the duration of the call.
        let locked = unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
        if locked {
            // What is left by an instance that died.
            crate::protocol::remove_if_exists(&socket).map_err(AcquireError::Setup)?;
            let listener = UnixListener::bind(&socket).map_err(AcquireError::Setup)?;
            return Ok(Launch::Primary(Primary {
                lock,
                listener,
                peer_timeout: timing.peer_timeout,
            }));
        }
        match forward(&socket, message, timing) {
            Ok(()) => return Ok(Launch::Forwarded),
            // Not listening (yet, or any more): look at the lock again.
            Err(Forward::NotListening(_)) if start.elapsed() < timing.connect_wait => {
                std::thread::sleep(timing.retry);
            }
            // The instance went away mid-handshake: the same, while waiting.
            Err(Forward::Failed(e))
                if matches!(
                    e.kind(),
                    io::ErrorKind::ConnectionReset | io::ErrorKind::BrokenPipe
                ) && start.elapsed() < timing.connect_wait =>
            {
                std::thread::sleep(timing.retry);
            }
            Err(Forward::NotListening(e) | Forward::Failed(e)) => {
                return Err(AcquireError::Forward(e));
            }
        }
    }
}

enum Forward {
    /// Nothing accepted the connection.
    NotListening(io::Error),
    /// Connected, but the message was not taken.
    Failed(io::Error),
}

/// Sends `message` and waits for the instance to take it.
fn forward(socket: &Path, message: &str, timing: Timing) -> Result<(), Forward> {
    let mut stream = UnixStream::connect(socket).map_err(Forward::NotListening)?;
    let io = |e| Forward::Failed(e);
    stream
        .set_write_timeout(Some(timing.peer_timeout))
        .map_err(io)?;
    stream.set_read_timeout(Some(timing.ack_wait)).map_err(io)?;
    stream.write_all(message.as_bytes()).map_err(io)?;
    stream.shutdown(std::net::Shutdown::Write).map_err(io)?;
    // The instance closes the connection once it has the message.
    let mut ack = Vec::new();
    stream.read_to_end(&mut ack).map_err(io)?;
    Ok(())
}

/// The message of one connection, if it arrives whole, in time and not too long.
fn read_message(stream: &mut UnixStream, peer_timeout: Duration) -> Option<String> {
    let deadline = Instant::now() + peer_timeout;
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        stream.set_read_timeout(Some(left)).ok()?;
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                bytes.extend_from_slice(&chunk[..n]);
                if bytes.len() > MAX_MESSAGE {
                    return None;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
    String::from_utf8(bytes).ok()
}

impl Primary {
    /// Calls `on_message` (on another thread) with each message a later
    /// launch forwards, in order, for the rest of the process. Call it as
    /// soon as the instance exists: later launches wait for it.
    pub fn listen(self, on_message: impl Fn(String) + Send + 'static) {
        std::thread::spawn(move || {
            // Keeps the lock for as long as it listens.
            let _lock = self.lock;
            let peer_timeout = self.peer_timeout;
            for stream in self.listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let message = read_message(&mut stream, peer_timeout);
                // Taken (or refused): let the sender go before handling it.
                drop(stream);
                if let Some(text) = message {
                    on_message(text.trim().to_string());
                }
            }
        });
    }
}
