//! The Windows backend of `locate64 service` and the Service runtime of
//! `serve --windows-service`, both on the Service Control Manager (SCM) API
//! through `windows-sys` (no extra crate: the surface is a dozen calls).
//!
//! The Service runs as the virtual account `NT SERVICE\<name>`, starts
//! automatically and is restarted by the SCM after a failure.
//!
//! `install` also creates the starter seed file and restricts the access to the
//! data directory and the seed file (server-service/06 took that over from 07);
//! it refuses a binary the Service account cannot run, and reads `serve.log` for the first-run output.
use crate::cli::ServeArgs;
use crate::serve_cmd::{StopSource, serve};
use crate::service_cmd::{InstallPlan, Kept, Rendered, ServiceManager, ServiceStatus, below};
use crate::{Cli, Failure};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_CALL_NOT_IMPLEMENTED, ERROR_FAILED_SERVICE_CONTROLLER_CONNECT,
    ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_CANNOT_ACCEPT_CTRL, ERROR_SERVICE_DOES_NOT_EXIST,
    ERROR_SERVICE_MARKED_FOR_DELETE, ERROR_SERVICE_NOT_ACTIVE, ERROR_SERVICE_SPECIFIC_ERROR,
    GENERIC_ALL, GENERIC_EXECUTE, GENERIC_READ, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
    LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
    GetNamedSecurityInfoW, GetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT, SetSecurityInfo,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation,
    DACL_SECURITY_INFORMATION, GetAce, GetAclInformation, GetSecurityDescriptorDacl,
    GetSecurityDescriptorOwner, GetTokenInformation, INHERIT_ONLY_ACE, LookupAccountNameW,
    OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_ALL_ACCESS, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_EXECUTE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_EXECUTE,
    FILE_GENERIC_READ, FILE_READ_DATA, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    GetFileInformationByHandle, OPEN_EXISTING, READ_CONTROL, SYNCHRONIZE, WRITE_DAC, WRITE_OWNER,
};
use windows_sys::Win32::System::EventLog::{
    DeregisterEventSource, EVENTLOG_ERROR_TYPE, EVENTLOG_INFORMATION_TYPE, RegisterEventSourceW,
    ReportEventW,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_WRITE, REG_DWORD, REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE,
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegSetValueExW,
};
use windows_sys::Win32::System::Services::*;
use windows_sys::Win32::System::SystemServices::{
    ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE, ACCESS_DENIED_CALLBACK_ACE_TYPE,
    ACCESS_DENIED_CALLBACK_OBJECT_ACE_TYPE, ACCESS_DENIED_OBJECT_ACE_TYPE,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// The service name the dispatcher table needs; with one service per process
/// the SCM ignores it, and `service_main` reads the real name from its argv.
const DEFAULT_NAME: &str = "locate64-server";
/// How long the SCM waits for a start or a stop to report progress.
const WAIT_HINT_MS: u32 = 30_000;
/// The Windows service-specific exit code of a Server that stopped on an error.
const EXIT_SERVER_FAILED: u32 = 1;
/// `EventCreate.exe` carries a generic "%1" message for event ids 1-1000, so a
/// source that points at it shows the text it reports without a message DLL.
const EVENT_MESSAGE_FILE: &str = r"%SystemRoot%\System32\EventCreate.exe";
const EVENT_ID: u32 = 1;
/// The standard `DELETE` access right (not in the Services module).
const DELETE: u32 = 0x0001_0000;

// ---- image path -----------------------------------------------------------

/// One argument as `CommandLineToArgvW` reads it back.
fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '"']) {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            c => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    // backslashes before the closing quote must not escape it
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// The words of a Windows command line (the inverse of joining `quote_arg`s).
fn split_command_line(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut started = false;
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let mut n = 1;
                while chars.next_if_eq(&'\\').is_some() {
                    n += 1;
                }
                started = true;
                if chars.peek() == Some(&'"') {
                    word.extend(std::iter::repeat_n('\\', n / 2));
                    if n % 2 == 1 {
                        word.push('"');
                        chars.next();
                    }
                } else {
                    word.extend(std::iter::repeat_n('\\', n));
                }
            }
            '"' => {
                started = true;
                in_quotes = !in_quotes;
            }
            c if c.is_whitespace() && !in_quotes => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            c => {
                started = true;
                word.push(c);
            }
        }
    }
    if started {
        words.push(word);
    }
    words
}

/// The image path the Service is registered with.
fn render_image_path(exe: &str, seed: &Path, data_dir: &Path) -> String {
    format!(
        "{} serve --windows-service --config {} --data-dir {}",
        quote_arg(exe),
        quote_arg(&seed.to_string_lossy()),
        quote_arg(&data_dir.to_string_lossy())
    )
}

/// What an image path written by `render_image_path` says about the Service.
#[derive(Debug, PartialEq)]
struct ImageFacts {
    binary: Option<String>,
    seed: Option<PathBuf>,
    data_dir: Option<PathBuf>,
}

fn parse_image_path(image: &str) -> ImageFacts {
    let words = split_command_line(image);
    let after = |flag: &str| {
        words
            .iter()
            .position(|w| w == flag)
            .and_then(|i| words.get(i + 1))
            .map(PathBuf::from)
    };
    ImageFacts {
        binary: words.first().cloned(),
        seed: after("--config"),
        data_dir: after("--data-dir"),
    }
}

// ---- Win32 helpers --------------------------------------------------------

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: the SCM returns NUL-terminated strings inside its own buffer.
    unsafe {
        let mut len = 0;
        while *p.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
    }
}

fn os_failure(what: &str, code: u32) -> Failure {
    Failure(format!(
        "{what}: {} (Windows error {code})",
        std::io::Error::from_raw_os_error(code as i32)
            .to_string()
            .trim_end()
    ))
}

fn last_failure(what: &str) -> Failure {
    // SAFETY: GetLastError has no preconditions.
    os_failure(what, unsafe { GetLastError() })
}

/// An open SCM or service handle, closed on drop.
struct Sc(SC_HANDLE);

impl Drop for Sc {
    fn drop(&mut self) {
        // SAFETY: the handle came from OpenSCManagerW/OpenServiceW/CreateServiceW.
        unsafe { CloseServiceHandle(self.0) };
    }
}

fn open_manager(access: u32) -> Result<Sc, Failure> {
    // SAFETY: null machine and database names mean the local active database.
    let h = unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), access) };
    if h.is_null() {
        Err(last_failure("cannot open the Service Control Manager"))
    } else {
        Ok(Sc(h))
    }
}

/// `None` when the service does not exist.
fn open_service(manager: &Sc, name: &str, access: u32) -> Result<Option<Sc>, Failure> {
    let name_w = wide(name);
    // SAFETY: `name_w` is NUL-terminated and outlives the call.
    let h = unsafe { OpenServiceW(manager.0, name_w.as_ptr(), access) };
    if !h.is_null() {
        return Ok(Some(Sc(h)));
    }
    // SAFETY: GetLastError has no preconditions.
    match unsafe { GetLastError() } {
        ERROR_SERVICE_DOES_NOT_EXIST => Ok(None),
        code => Err(os_failure(&format!("cannot open service {name}"), code)),
    }
}

fn query_status(service: &Sc) -> Result<SERVICE_STATUS_PROCESS, Failure> {
    // SAFETY: an all-zero SERVICE_STATUS_PROCESS is a valid plain-data value.
    let mut status: SERVICE_STATUS_PROCESS = unsafe { std::mem::zeroed() };
    let mut needed = 0;
    // SAFETY: the buffer is a SERVICE_STATUS_PROCESS of the stated size.
    let ok = unsafe {
        QueryServiceStatusEx(
            service.0,
            SC_STATUS_PROCESS_INFO,
            (&raw mut status).cast(),
            size_of::<SERVICE_STATUS_PROCESS>() as u32,
            &mut needed,
        )
    };
    if ok == 0 {
        Err(last_failure("cannot query the service status"))
    } else {
        Ok(status)
    }
}

/// The start type, the image path and the account.
fn query_config(service: &Sc) -> Result<(u32, String, String), Failure> {
    let mut needed = 0;
    // SAFETY: the first call only asks for the size.
    unsafe { QueryServiceConfigW(service.0, std::ptr::null_mut(), 0, &mut needed) };
    // u64 elements keep the buffer aligned for QUERY_SERVICE_CONFIGW
    let mut buf = vec![0u64; (needed as usize).div_ceil(8).max(1)];
    let config = buf.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
    // SAFETY: `buf` holds at least `needed` bytes.
    let ok = unsafe { QueryServiceConfigW(service.0, config, (buf.len() * 8) as u32, &mut needed) };
    if ok == 0 {
        return Err(last_failure("cannot read the service configuration"));
    }
    // SAFETY: the call filled the structure; its strings point into `buf`.
    let (start, image, account) = unsafe {
        (
            (*config).dwStartType,
            from_wide((*config).lpBinaryPathName),
            from_wide((*config).lpServiceStartName),
        )
    };
    Ok((start, image, account))
}

/// The pre-shutdown timeout in ms, `None` when the SCM cannot say.
fn query_preshutdown(service: &Sc) -> Option<u32> {
    let mut needed = 0;
    let mut info = SERVICE_PRESHUTDOWN_INFO {
        dwPreshutdownTimeout: 0,
    };
    // SAFETY: the buffer is a SERVICE_PRESHUTDOWN_INFO of the stated size.
    let ok = unsafe {
        QueryServiceConfig2W(
            service.0,
            SERVICE_CONFIG_PRESHUTDOWN_INFO,
            (&raw mut info).cast(),
            size_of::<SERVICE_PRESHUTDOWN_INFO>() as u32,
            &mut needed,
        )
    };
    (ok != 0).then_some(info.dwPreshutdownTimeout)
}

/// The reset period and the failure actions (type, delay in ms), `None` when
/// the SCM cannot say.
fn query_failure_actions(service: &Sc) -> Option<FailureActions> {
    let mut needed = 0;
    // SAFETY: the first call only asks for the size.
    unsafe {
        QueryServiceConfig2W(
            service.0,
            SERVICE_CONFIG_FAILURE_ACTIONS,
            std::ptr::null_mut(),
            0,
            &mut needed,
        )
    };
    // u64 elements keep the buffer aligned for SERVICE_FAILURE_ACTIONSW
    let mut buf = vec![0u64; (needed as usize).div_ceil(8).max(1)];
    // SAFETY: `buf` holds at least `needed` bytes.
    let ok = unsafe {
        QueryServiceConfig2W(
            service.0,
            SERVICE_CONFIG_FAILURE_ACTIONS,
            buf.as_mut_ptr().cast(),
            (buf.len() * 8) as u32,
            &mut needed,
        )
    };
    if ok == 0 {
        return None;
    }
    let config = buf.as_ptr().cast::<SERVICE_FAILURE_ACTIONSW>();
    // SAFETY: the call filled the structure; the actions point into `buf`.
    unsafe {
        let count = (*config).cActions as usize;
        let actions = if count == 0 || (*config).lpsaActions.is_null() {
            &[][..]
        } else {
            std::slice::from_raw_parts((*config).lpsaActions, count)
        };
        Some(FailureActions {
            reset_secs: (*config).dwResetPeriod,
            actions: actions.iter().map(|a| (a.Type, a.Delay)).collect(),
        })
    }
}

/// The most a stop may take overall: the pre-shutdown timeout set at install (the
/// shutdown grace plus a margin), or the default grace's budget, plus a margin.
fn stop_limit(service: &Sc) -> Duration {
    let budget = query_preshutdown(service).map_or_else(
        || shutdown_budget(Duration::from_secs(10)),
        |ms| Duration::from_millis(ms.into()),
    );
    budget + STOP_PATIENCE
}

/// How long a stop may go without any sign of progress (a new checkpoint or
/// state), at least; the service's own wait hint counts when it is longer.
const STOP_PATIENCE: Duration = Duration::from_secs(15);

/// Whether `state` is one that cannot take a stop request yet.
fn is_pending(state: u32) -> bool {
    state == SERVICE_START_PENDING || state == SERVICE_STOP_PENDING
}

/// Asks the service to stop and waits until it has. A service that is starting or
/// stopping (as during the SCM's restart after a failure) cannot take the request
/// yet (`ERROR_SERVICE_CANNOT_ACCEPT_CTRL`), so this waits for it and asks again.
/// It gives up when the service shows no progress for `STOP_PATIENCE` (or its wait
/// hint): a stop that is still advancing, as a long shutdown grace is, is waited for.
fn stop_service(service: &Sc, name: &str, limit: Duration) -> Result<(), Failure> {
    let mut last = (0, 0);
    let started = Instant::now();
    let mut progressed = started;
    loop {
        if started.elapsed() > limit {
            return Err(Failure(format!(
                "service {name} did not stop within {} s",
                limit.as_secs()
            )));
        }
        let status = query_status(service)?;
        if status.dwCurrentState == SERVICE_STOPPED {
            return Ok(());
        }
        if !is_pending(status.dwCurrentState) {
            // SAFETY: an all-zero SERVICE_STATUS is a valid out-parameter.
            let mut out: SERVICE_STATUS = unsafe { std::mem::zeroed() };
            // SAFETY: `out` is a valid out-parameter.
            if unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut out) } == 0 {
                // SAFETY: GetLastError has no preconditions.
                match unsafe { GetLastError() } {
                    ERROR_SERVICE_NOT_ACTIVE => return Ok(()),
                    // it changed state meanwhile: look again
                    ERROR_SERVICE_CANNOT_ACCEPT_CTRL => {}
                    code => return Err(os_failure(&format!("cannot stop service {name}"), code)),
                }
            }
        }
        let now = (status.dwCurrentState, status.dwCheckPoint);
        if now != last {
            last = now;
            progressed = Instant::now();
        }
        let patience = STOP_PATIENCE.max(Duration::from_millis(status.dwWaitHint.into()));
        if progressed.elapsed() > patience {
            return Err(Failure(format!(
                "service {name} did not stop: no progress for {} s",
                patience.as_secs()
            )));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn is_elevated_process() -> bool {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: the pseudo-handle of this process is always valid.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return false;
    }
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut returned = 0;
    // SAFETY: the buffer is a TOKEN_ELEVATION of the stated size.
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            (&raw mut elevation).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    };
    // SAFETY: `token` was opened above.
    unsafe { CloseHandle(token) };
    ok != 0 && elevation.TokenIsElevated != 0
}

// ---- Event Log source -----------------------------------------------------

fn event_source_key(name: &str) -> String {
    format!(r"SYSTEM\CurrentControlSet\Services\EventLog\Application\{name}")
}

/// Registers `name` as an Application event source whose messages show the
/// text reported (see `EVENT_MESSAGE_FILE`).
fn register_event_source(name: &str) -> Result<(), Failure> {
    let key_name = wide(&event_source_key(name));
    let mut key: HKEY = std::ptr::null_mut();
    // SAFETY: the key name is NUL-terminated; `key` is an out-parameter.
    let code = unsafe {
        RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            key_name.as_ptr(),
            0,
            std::ptr::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            std::ptr::null(),
            &mut key,
            std::ptr::null_mut(),
        )
    };
    if code != 0 {
        return Err(os_failure("cannot register the Event Log source", code));
    }
    let file = wide(EVENT_MESSAGE_FILE);
    let types: u32 = 7; // error, warning, information
    let value = |name: &str, kind, data: *const u8, len: usize| {
        let name = wide(name);
        // SAFETY: `key` is open; the data pointer and length describe a live buffer.
        unsafe { RegSetValueExW(key, name.as_ptr(), 0, kind, data, len as u32) }
    };
    let file_code = value(
        "EventMessageFile",
        REG_EXPAND_SZ,
        file.as_ptr().cast(),
        file.len() * 2,
    );
    let types_code = value("TypesSupported", REG_DWORD, (&raw const types).cast(), 4);
    // SAFETY: `key` was opened above.
    unsafe { RegCloseKey(key) };
    // the first failure, not the larger code
    match [file_code, types_code].into_iter().find(|&code| code != 0) {
        None => Ok(()),
        Some(code) => Err(os_failure("cannot register the Event Log source", code)),
    }
}

fn remove_event_source(name: &str) {
    let key_name = wide(&event_source_key(name));
    // SAFETY: the key name is NUL-terminated. A source that is already gone is
    // fine, and nothing can be done about another failure while removing.
    let _ = unsafe { RegDeleteKeyW(HKEY_LOCAL_MACHINE, key_name.as_ptr()) };
}

/// Writes one event to the Application log under source `name`; best effort.
fn report_event(name: &str, error: bool, text: &str) {
    let source = wide(name);
    // SAFETY: the source name is NUL-terminated.
    let log = unsafe { RegisterEventSourceW(std::ptr::null(), source.as_ptr()) };
    if log.is_null() {
        return;
    }
    let text = wide(text);
    let strings = [text.as_ptr()];
    let kind = if error {
        EVENTLOG_ERROR_TYPE
    } else {
        EVENTLOG_INFORMATION_TYPE
    };
    // SAFETY: one NUL-terminated string, as the count says.
    unsafe {
        ReportEventW(
            log,
            kind,
            0,
            EVENT_ID,
            std::ptr::null_mut(),
            1,
            0,
            strings.as_ptr(),
            std::ptr::null(),
        );
        DeregisterEventSource(log);
    }
}

// ---- the Service definition -----------------------------------------------

/// Restart after these delays (the first, second and every later failure).
const RESTART_DELAYS_MS: [u32; 3] = [5_000, 5_000, 30_000];
/// The failure count resets after a day without a failure.
const RESET_PERIOD_SECS: u32 = 24 * 60 * 60;
/// Added to the Server's shutdown grace for everything the Service has to finish
/// after the grace (closing the database, reporting the state).
const SHUTDOWN_MARGIN: Duration = Duration::from_secs(20);

/// How long a stop may take: the Server's shutdown grace plus a margin. It is the
/// stop-pending wait hint and the system's pre-shutdown timeout.
fn shutdown_budget(grace: Duration) -> Duration {
    grace + SHUTDOWN_MARGIN
}

/// The start type a new Service gets until install has finished.
const INITIAL_START_TYPE: u32 = SERVICE_DEMAND_START;

fn start_name(start_type: u32) -> &'static str {
    match start_type {
        SERVICE_AUTO_START => "automatic",
        SERVICE_DEMAND_START => "manual",
        SERVICE_DISABLED => "disabled",
        _ => "other",
    }
}

/// Everything `install` registers for the Service, so that `render` (what
/// `--dry-run` prints) and `install` read the same values.
struct ServiceDefinition {
    name: String,
    display_name: &'static str,
    description: &'static str,
    /// The virtual account the Service runs as (no password).
    account: String,
    image_path: String,
    /// The start type the Service ends up with (it is created demand-start and
    /// switched once everything else has worked).
    start_type: u32,
    restart_delays_ms: [u32; 3],
    reset_period_secs: u32,
    /// How long the system waits for the Service at shutdown.
    preshutdown_ms: u32,
    /// Why the shutdown grace is the default, when it is.
    grace_note: Option<&'static str>,
}

impl ServiceDefinition {
    fn new(name: &str, plan: &InstallPlan, grace: Duration) -> ServiceDefinition {
        ServiceDefinition {
            name: name.to_string(),
            display_name: "locate64 Server",
            description: "Serves locate64 Databases over HTTP",
            account: format!(r"NT SERVICE\{name}"),
            image_path: render_image_path(&plan.exe, &plan.seed, &plan.data_dir),
            start_type: SERVICE_AUTO_START,
            grace_note: None,
            restart_delays_ms: RESTART_DELAYS_MS,
            reset_period_secs: RESET_PERIOD_SECS,
            preshutdown_ms: shutdown_budget(grace).as_millis().min(u32::MAX.into()) as u32,
        }
    }

    /// What `install` registers, as `registered` reads it back.
    fn registration(&self) -> Registration {
        Registration {
            account: self.account.clone(),
            start_type: self.start_type,
            image_path: self.image_path.clone(),
            preshutdown_ms: Some(self.preshutdown_ms),
            failure: Some(FailureActions {
                reset_secs: self.reset_period_secs,
                actions: self
                    .restart_delays_ms
                    .iter()
                    .map(|ms| (SC_ACTION_RESTART, *ms))
                    .collect(),
            }),
        }
    }

    /// What `--dry-run` prints for the registration.
    fn describe(&self) -> String {
        format!(
            "name: {name}\n\
             display name: {display}\n\
             account: {account} (virtual account, no password)\n\
             start: {start}\n\
             on failure: restart after {delays} (also after an exit with an error; \
             the count resets after {reset} h)\n\
             system shutdown: the Service gets {pre} s to stop{note}\n\
             image path: {image}\n\
             event log source: {name} (Application log)",
            name = self.name,
            display = self.display_name,
            account = self.account,
            delays = delays_text(&self.restart_delays_ms),
            reset = self.reset_period_secs / 3600,
            pre = self.preshutdown_ms / 1000,
            note = self.grace_note.unwrap_or(""),
            start = start_name(self.start_type),
            image = self.image_path,
        )
    }
}

/// What the SCM keeps of the registration that `install` sets from the plan, as
/// a reinstall compares it before and after.
struct Registration {
    account: String,
    start_type: u32,
    image_path: String,
    /// `None` when the SCM could not be asked.
    preshutdown_ms: Option<u32>,
    /// `None` when the SCM could not be asked.
    failure: Option<FailureActions>,
}

/// The failure actions of a Service: what the SCM does after each failure.
#[derive(Debug, Clone, PartialEq)]
struct FailureActions {
    /// After this long without a failure the failure count starts again.
    reset_secs: u32,
    /// Each action's type (`SC_ACTION_*`) and its delay in ms.
    actions: Vec<(i32, u32)>,
}

/// An action type by name.
fn action_name(kind: i32) -> String {
    match kind {
        SC_ACTION_NONE => "none".into(),
        SC_ACTION_RESTART => "restart".into(),
        SC_ACTION_REBOOT => "reboot".into(),
        SC_ACTION_RUN_COMMAND => "run command".into(),
        other => format!("action type {other}"),
    }
}

impl FailureActions {
    /// `restart after 5 s, 5 s, 30 s (the count resets after 24 h)`; actions that
    /// are not all restarts are listed one by one with their names.
    fn text(&self) -> String {
        let what = if self.actions.is_empty() {
            "nothing".to_string()
        } else if self
            .actions
            .iter()
            .all(|(kind, _)| *kind == SC_ACTION_RESTART)
        {
            let delays: Vec<u32> = self.actions.iter().map(|(_, ms)| *ms).collect();
            format!("restart after {}", delays_text(&delays))
        } else {
            let each: Vec<String> = self
                .actions
                .iter()
                .map(|(kind, ms)| format!("{} after {} s", action_name(*kind), ms / 1000))
                .collect();
            each.join(", ")
        };
        format!(
            "{what} (the count resets after {} h)",
            self.reset_secs / 3600
        )
    }
}

/// `5 s, 5 s, 30 s`, how `describe` lists the delays.
fn delays_text(delays_ms: &[u32]) -> String {
    let delays: Vec<String> = delays_ms
        .iter()
        .map(|ms| format!("{} s", ms / 1000))
        .collect();
    delays.join(", ")
}

impl Registration {
    /// One setting per line, worded as `describe` words them.
    fn text(&self) -> String {
        let failure = self
            .failure
            .as_ref()
            .map_or_else(|| "unknown".to_string(), FailureActions::text);
        let shutdown = self.preshutdown_ms.map_or("unknown".to_string(), |ms| {
            format!("the Service gets {} s to stop", ms / 1000)
        });
        format!(
            "account: {}\nstart: {}\non failure: {failure}\nsystem shutdown: {shutdown}\nimage path: {}",
            self.account,
            start_name(self.start_type),
            self.image_path
        )
    }
}

/// The Server's shutdown grace as the seed file sets it (the Service sets no
/// environment), the default when it cannot be read.
fn shutdown_grace(seed_text: Option<&str>, data_dir: &Path) -> Duration {
    locate64_server::ServerOptions::resolve_from(
        seed_text.map(|text| (Path::new("seed.toml"), text)),
        &|_| None,
        Some((
            data_dir.to_path_buf(),
            locate64_server::SettingSource::Flag("--data-dir".to_string()),
        )),
    )
    .map_or(Duration::from_secs(10), |o| o.shutdown_grace)
}

// ---- access rights ---------------------------------------------------------

/// The well-known owners an existing data directory or seed file may have: an
/// account that is not one of them could have created the path to tamper with it.
const SID_SYSTEM: &str = "S-1-5-18";
const SID_ADMINISTRATORS: &str = "S-1-5-32-544";

/// `extra` are the other accounts trusted here: the installing user and the Service's own account.
fn is_trusted_owner(sid: &str, extra: &[String]) -> bool {
    sid == SID_SYSTEM || sid == SID_ADMINISTRATORS || extra.iter().any(|e| e == sid)
}

/// What a path of the Service is protected as.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Protect {
    /// The data directory: the Service may read and write below it.
    DataDir,
    /// A directory made for the seed file: the Service may read below it.
    SeedDir,
    /// The seed file: the Service may read it.
    SeedFile,
}

#[derive(Clone, Copy, PartialEq)]
enum Trustee {
    Service,
    System,
    Administrators,
}

#[derive(Clone, Copy, PartialEq)]
enum Rights {
    Full,
    Modify,
    Read,
}

impl Protect {
    fn is_dir(self) -> bool {
        self != Protect::SeedFile
    }

    /// The one access rule per account; nothing else, and no inheritance from
    /// `%ProgramData%`.
    fn entries(self) -> [(Trustee, Rights); 3] {
        let service = match self {
            Protect::DataDir => Rights::Modify,
            Protect::SeedDir | Protect::SeedFile => Rights::Read,
        };
        [
            (Trustee::Service, service),
            (Trustee::System, Rights::Full),
            (Trustee::Administrators, Rights::Full),
        ]
    }
}

/// The SDDL of the protected DACL for `protect`, owned by Administrators.
/// `service_sid` is the SID of `NT SERVICE\<name>`.
fn dacl_sddl(service_sid: &str, protect: Protect) -> String {
    // directories pass their rules on to what is created below them
    let flags = if protect.is_dir() { "OICI" } else { "" };
    let mut sddl = String::from("O:BAD:P");
    for (who, rights) in protect.entries() {
        let who = match who {
            Trustee::Service => service_sid,
            Trustee::System => "SY",
            Trustee::Administrators => "BA",
        };
        let rights = match rights {
            Rights::Full => "FA",
            Rights::Modify => "0x1301bf",
            Rights::Read => "FR",
        };
        sddl.push_str(&format!("(A;{flags};{rights};;;{who})"));
    }
    sddl
}

/// What `--dry-run` prints for the access rights of one path.
fn describe_access(account: &str, protect: Protect) -> String {
    let mut text =
        String::from("owner: Administrators\ninherited access from the parent folder: removed");
    for (who, rights) in protect.entries() {
        let who = match who {
            Trustee::Service => account,
            Trustee::System => "SYSTEM",
            Trustee::Administrators => "Administrators",
        };
        let rights = match rights {
            Rights::Full => "full control",
            Rights::Modify => "modify",
            Rights::Read => "read",
        };
        text.push_str(&format!("\n{who}: {rights}"));
    }
    text
}

/// A string the system allocated with `LocalAlloc`, freed on drop.
struct LocalMem(*mut core::ffi::c_void);

impl Drop for LocalMem {
    fn drop(&mut self) {
        // SAFETY: the pointer came from a call documented to need `LocalFree`.
        unsafe { LocalFree(self.0) };
    }
}

fn sid_to_string(sid: PSID) -> Result<String, Failure> {
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: `sid` is a valid SID; `text` receives a LocalAlloc'd string.
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return Err(last_failure("cannot read a SID"));
    }
    let _free = LocalMem(text.cast());
    Ok(from_wide(text))
}

/// A file or directory opened without following a reparse point.
struct Opened(HANDLE);

impl Drop for Opened {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateFileW.
        unsafe { CloseHandle(self.0) };
    }
}

/// Opens `path` itself (a junction or symbolic link is opened as such, not followed).
fn open_no_follow(path: &Path, access: u32) -> Result<Opened, Failure> {
    let path_w = wide(&path.to_string_lossy());
    // SAFETY: the path is NUL-terminated; no security attributes or template.
    let h = unsafe {
        CreateFileW(
            path_w.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
            std::ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        Err(last_failure(&format!("cannot open {}", path.display())))
    } else {
        Ok(Opened(h))
    }
}

fn refuse_redirection(path: &Path) -> Failure {
    Failure(format!(
        "{} is a junction or symbolic link, which could send the access rights to another \
         folder; replace it with a real folder, then run install again",
        path.display()
    ))
}

/// Refuses `path` and every ancestor below the boundary (`%ProgramData%` when the
/// path is below it, else the volume root) that is a reparse point. A path that
/// does not exist yet is skipped.
fn check_no_redirection(path: &Path) -> Result<(), Failure> {
    let program_data = Scm::program_data();
    let boundary = if path.starts_with(&program_data) {
        Some(program_data.as_path())
    } else {
        None
    };
    for ancestor in path.ancestors() {
        if Some(ancestor) == boundary || ancestor.parent().is_none() {
            break;
        }
        match std::fs::symlink_metadata(ancestor) {
            Ok(meta) if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 => {
                return Err(refuse_redirection(ancestor));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

/// The owner (as a SID string) and link count of an opened file or directory.
fn owner_and_links(opened: &Opened, path: &Path) -> Result<(String, u32), Failure> {
    // SAFETY: an all-zero BY_HANDLE_FILE_INFORMATION is a valid out-parameter.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: the handle is open and `info` is a valid out-parameter.
    if unsafe { GetFileInformationByHandle(opened.0, &mut info) } == 0 {
        return Err(last_failure(&format!("cannot inspect {}", path.display())));
    }
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(refuse_redirection(path));
    }
    let mut owner: PSID = std::ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: the handle is open; the out-pointers are valid.
    let code = unsafe {
        GetSecurityInfo(
            opened.0,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    if code != 0 {
        return Err(os_failure(
            &format!("cannot read the owner of {}", path.display()),
            code,
        ));
    }
    let _free = LocalMem(descriptor);
    Ok((sid_to_string(owner)?, info.nNumberOfLinks))
}

/// The SID string of the user running this process (the installer).
fn installer_sid() -> Option<String> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: the pseudo-handle of this process is always valid.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return None;
    }
    let mut needed = 0;
    // SAFETY: the first call only asks for the size.
    unsafe { GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed) };
    // u64 elements keep the buffer aligned for TOKEN_USER
    let mut buf = vec![0u64; (needed as usize).div_ceil(8).max(1)];
    // SAFETY: the buffer holds at least `needed` bytes.
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr().cast(),
            (buf.len() * 8) as u32,
            &mut needed,
        )
    };
    // SAFETY: `token` was opened above.
    unsafe { CloseHandle(token) };
    if ok == 0 {
        return None;
    }
    // SAFETY: the call filled a TOKEN_USER whose SID points into `buf`.
    let sid = unsafe { (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    sid_to_string(sid).ok()
}

/// Refuses an existing data directory, seed file or the like that is reached
/// through a junction or symbolic link, is owned by an account that is not trusted
/// (a non-admin could have created it beforehand and keep control of it), or, for a
/// file, has more than one hard link (another name could keep reading it).
fn check_existing(path: &Path, trusted: &[String], is_file: bool) -> Result<(), Failure> {
    check_no_redirection(path)?;
    let opened = open_no_follow(path, READ_CONTROL)?;
    check_opened(&opened, path, trusted, is_file)
}

fn check_opened(
    opened: &Opened,
    path: &Path,
    trusted: &[String],
    is_file: bool,
) -> Result<(), Failure> {
    let (owner, links) = owner_and_links(opened, path)?;
    if !is_trusted_owner(&owner, trusted) {
        return Err(Failure(format!(
            "{} is owned by {owner}, not by Administrators, SYSTEM or the installing user, so \
             another account could have created it to read or change what the Service keeps \
             there. Delete it or take ownership as an Administrator, then run install again",
            path.display()
        )));
    }
    if is_file && links > 1 {
        return Err(Failure(format!(
            "{} has {links} hard links, so another name could keep reading it; delete the \
             other names or the file, then run install again",
            path.display()
        )));
    }
    Ok(())
}

/// Checks everything below an existing data directory without following reparse
/// points: no junction or link, and only trusted owners (the Service's own files
/// are owned by its account).
fn check_tree(dir: &Path, trusted: &[String]) -> Result<(), Failure> {
    let mut pending = vec![dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir)? {
            let path = entry?.path();
            let meta = std::fs::symlink_metadata(&path)?;
            if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                return Err(refuse_redirection(&path));
            }
            let opened = open_no_follow(&path, READ_CONTROL)?;
            check_opened(&opened, &path, trusted, !meta.is_dir())?;
            if meta.is_dir() {
                pending.push(path);
            }
        }
    }
    Ok(())
}

/// The SID string of an account name such as `NT SERVICE\locate64-server`.
fn account_sid(account: &str) -> Result<String, Failure> {
    let name = wide(account);
    let (mut sid_len, mut domain_len, mut kind) = (0u32, 0u32, 0);
    // SAFETY: the first call only asks for the buffer sizes.
    unsafe {
        LookupAccountNameW(
            std::ptr::null(),
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut sid_len,
            std::ptr::null_mut(),
            &mut domain_len,
            &mut kind,
        )
    };
    // DWORD-aligned, as a SID is
    let mut sid = vec![0u32; (sid_len as usize).div_ceil(4).max(1)];
    let mut domain = vec![0u16; domain_len.max(1) as usize];
    // SAFETY: the buffers have the sizes the first call asked for.
    let ok = unsafe {
        LookupAccountNameW(
            std::ptr::null(),
            name.as_ptr(),
            sid.as_mut_ptr().cast(),
            &mut sid_len,
            domain.as_mut_ptr(),
            &mut domain_len,
            &mut kind,
        )
    };
    if ok == 0 {
        return Err(last_failure(&format!("cannot find the account {account}")));
    }
    sid_to_string(sid.as_mut_ptr().cast())
}

/// The security descriptor an SDDL string describes.
fn security_descriptor(sddl: &str) -> Result<LocalMem, Failure> {
    let sddl = wide(sddl);
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: the SDDL is NUL-terminated; `descriptor` receives a LocalAlloc'd value.
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(last_failure("cannot build the access rights"));
    }
    Ok(LocalMem(descriptor))
}

/// Sets the owner and a protected DACL on `path` (see `dacl_sddl`). The path is
/// opened once without following a reparse point, checked again on that handle
/// (owner, links), and changed through the same handle.
fn apply_access(
    path: &Path,
    service_sid: &str,
    protect: Protect,
    trusted: &[String],
) -> Result<(), Failure> {
    check_no_redirection(path)?;
    let opened = open_no_follow(path, READ_CONTROL | WRITE_DAC | WRITE_OWNER)?;
    check_opened(&opened, path, trusted, !protect.is_dir())?;
    let built = security_descriptor(&dacl_sddl(service_sid, protect))?;
    let descriptor = built.0;
    let (mut owner, mut dacl): (PSID, *mut ACL) = (std::ptr::null_mut(), std::ptr::null_mut());
    let (mut present, mut defaulted) = (0, 0);
    // SAFETY: `descriptor` is a valid self-relative descriptor; the out-pointers are valid.
    let read = unsafe {
        GetSecurityDescriptorOwner(descriptor, &mut owner, &mut defaulted) != 0
            && GetSecurityDescriptorDacl(descriptor, &mut present, &mut dacl, &mut defaulted) != 0
    };
    if !read || present == 0 {
        return Err(last_failure("cannot read the access rights built"));
    }
    // SAFETY: owner and DACL point into `descriptor`, which is alive; the handle is open.
    let code = unsafe {
        SetSecurityInfo(
            opened.0,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION
                | DACL_SECURITY_INFORMATION
                | PROTECTED_DACL_SECURITY_INFORMATION,
            owner,
            std::ptr::null_mut(),
            dacl,
            std::ptr::null(),
        )
    };
    if code != 0 {
        return Err(os_failure(
            &format!("cannot restrict the access rights of {}", path.display()),
            code,
        ));
    }
    Ok(())
}

/// The groups the token of a Service holds besides its own account: its rights
/// are those of all of these together.
const SERVICE_TOKEN_GROUPS: [&str; 7] = [
    "S-1-1-0",      // Everyone
    "S-1-5-32-545", // Users
    "S-1-5-11",     // Authenticated Users
    "S-1-5-6",      // SERVICE
    "S-1-5-80-0",   // ALL SERVICES
    "S-1-2-0",      // LOCAL
    "S-1-5-15",     // This Organization
];

/// One access control entry that allows or denies `mask` to `sid`.
#[derive(Debug, PartialEq)]
struct Ace {
    allow: bool,
    sid: String,
    mask: u32,
}

/// How an access control entry of a given type counts for the binary check.
#[derive(Debug, PartialEq)]
enum AceKind {
    Allow,
    Deny,
    /// An object-specific deny: its effect cannot be told here.
    Unevaluable,
    /// An allow that is conditional or object-specific: counts for nothing.
    Ignored,
}

fn ace_kind(ace_type: u32) -> AceKind {
    match ace_type {
        ACCESS_ALLOWED_ACE_TYPE => AceKind::Allow,
        // a deny with a condition may apply: counted as applying
        ACCESS_DENIED_ACE_TYPE | ACCESS_DENIED_CALLBACK_ACE_TYPE => AceKind::Deny,
        ACCESS_DENIED_OBJECT_ACE_TYPE | ACCESS_DENIED_CALLBACK_OBJECT_ACE_TYPE => {
            AceKind::Unevaluable
        }
        _ => AceKind::Ignored,
    }
}

/// The file rights a generic one stands for.
fn specific_rights(mask: u32) -> u32 {
    let mut out = mask;
    if mask & GENERIC_ALL != 0 {
        out |= FILE_ALL_ACCESS;
    }
    if mask & GENERIC_READ != 0 {
        out |= FILE_GENERIC_READ;
    }
    if mask & GENERIC_EXECUTE != 0 {
        out |= FILE_GENERIC_EXECUTE;
    }
    out
}

/// Whether a token holding `token_sids` is granted all of `need` by `aces`,
/// which are taken in order as the system does: a right that an entry for the
/// token denies before any entry for the token allows it is lost.
fn access_granted(aces: &[Ace], token_sids: &[String], need: u32) -> bool {
    let mut remaining = need;
    for ace in aces.iter().filter(|a| token_sids.contains(&a.sid)) {
        let mask = specific_rights(ace.mask);
        if ace.allow {
            remaining &= !mask;
            if remaining == 0 {
                return true;
            }
        } else if mask & remaining != 0 {
            return false;
        }
    }
    false
}

/// The entries of `dacl` that apply to the file itself, in order.
fn aces_of(dacl: *mut ACL) -> Result<Vec<Ace>, Failure> {
    let mut info = ACL_SIZE_INFORMATION {
        AceCount: 0,
        AclBytesInUse: 0,
        AclBytesFree: 0,
    };
    // SAFETY: `dacl` is a valid ACL; `info` has the size the class needs.
    let ok = unsafe {
        GetAclInformation(
            dacl,
            (&raw mut info).cast(),
            size_of::<ACL_SIZE_INFORMATION>() as u32,
            AclSizeInformation,
        )
    };
    if ok == 0 {
        return Err(last_failure("cannot read the access rights of the binary"));
    }
    let mut aces = Vec::new();
    for index in 0..info.AceCount {
        let mut ace: *mut core::ffi::c_void = std::ptr::null_mut();
        // SAFETY: `index` is below the ACE count.
        if unsafe { GetAce(dacl, index, &mut ace) } == 0 {
            return Err(last_failure("cannot read the access rights of the binary"));
        }
        // SAFETY: every ACE starts with an ACE_HEADER.
        let header = unsafe { *ace.cast::<ACE_HEADER>() };
        // an entry only for what is created below the path does not apply to it
        if u32::from(header.AceFlags) & INHERIT_ONLY_ACE != 0 {
            continue;
        }
        let allow = match ace_kind(u32::from(header.AceType)) {
            AceKind::Allow => true,
            AceKind::Deny => false,
            AceKind::Unevaluable => {
                return Err(Failure(
                    "the access rights of the binary could not be evaluated: its ACL holds an \
                     object-specific deny entry"
                        .into(),
                ));
            }
            AceKind::Ignored => continue,
        };
        // SAFETY: allow and deny entries have the same layout; the SID follows the mask.
        let (mask, sid) = unsafe {
            let a = ace.cast::<ACCESS_ALLOWED_ACE>();
            (
                (*a).Mask,
                (&raw mut (*a).SidStart).cast::<core::ffi::c_void>(),
            )
        };
        aces.push(Ace {
            allow,
            sid: sid_to_string(sid)?,
            mask,
        });
    }
    Ok(aces)
}

/// Whether `NT SERVICE\<name>`, with the groups of a Service's token, can read
/// and execute `binary` (process creation also opens it with SYNCHRONIZE). (Directories above it need no check: services hold the
/// bypass-traverse privilege.)
fn service_can_run(binary: &Path, account: &str) -> Result<bool, Failure> {
    let path = wide(&binary.display().to_string());
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: the path is NUL-terminated; the out-pointers are valid.
    let code = unsafe {
        GetNamedSecurityInfoW(
            path.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut dacl,
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    if code != 0 {
        return Err(os_failure(
            &format!("cannot read the access rights of {}", binary.display()),
            code,
        ));
    }
    let _free = LocalMem(descriptor);
    if dacl.is_null() {
        // no DACL: everyone has full access
        return Ok(true);
    }
    let mut sids: Vec<String> = SERVICE_TOKEN_GROUPS.iter().map(|s| s.to_string()).collect();
    // before the first install the SID does not exist, so no entry can name it:
    // leaving it out then loses nothing
    sids.extend(account_sid(account).ok());
    Ok(access_granted(
        &aces_of(dacl)?,
        &sids,
        FILE_READ_DATA | FILE_EXECUTE | SYNCHRONIZE,
    ))
}

// ---- the backend ----------------------------------------------------------

pub struct Scm {
    root: Option<PathBuf>,
    name: String,
}

impl Scm {
    pub fn new(root: Option<&Path>, name: &str) -> Scm {
        Scm {
            root: root.map(Path::to_path_buf),
            name: name.to_string(),
        }
    }

    fn program_data() -> PathBuf {
        std::env::var_os("ProgramData")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
    }

    /// The seed file's directory when `install` protects it by itself: when it is
    /// not the data directory (or below it) and does not exist yet. A directory
    /// that exists elsewhere is the Administrator's own and is left alone.
    fn new_seed_dir(&self, plan: &InstallPlan) -> Option<PathBuf> {
        let dir = plan.seed.parent()?;
        (!dir.starts_with(&plan.data_dir) && !self.on_disk(dir).exists()).then(|| dir.to_path_buf())
    }

    /// What the installed Service is registered with, `None` when it is not
    /// installed.
    fn registered(&self) -> Result<Option<Registration>, Failure> {
        let manager = open_manager(SC_MANAGER_CONNECT)?;
        let access = SERVICE_QUERY_CONFIG;
        let Some(service) = open_service(&manager, &self.name, access)? else {
            return Ok(None);
        };
        let (start_type, image_path, account) = query_config(&service)?;
        Ok(Some(Registration {
            account,
            start_type,
            image_path,
            preshutdown_ms: query_preshutdown(&service),
            failure: query_failure_actions(&service),
        }))
    }

    fn definition(&self, plan: &InstallPlan) -> ServiceDefinition {
        let seed_text = plan
            .starter_seed
            .clone()
            .or_else(|| std::fs::read_to_string(self.on_disk(&plan.seed)).ok());
        let grace = shutdown_grace(seed_text.as_deref(), &plan.data_dir);
        let mut def = ServiceDefinition::new(&self.name, plan, grace);
        if seed_text.is_none() {
            def.grace_note = Some(
                " (the default: the seed file cannot be read here, so its shutdown_grace_seconds is unknown)",
            );
        }
        def
    }
}

impl ServiceManager for Scm {
    fn default_seed_path(&self) -> PathBuf {
        Self::program_data().join("locate64").join("seed.toml")
    }

    fn default_data_dir(&self) -> PathBuf {
        Self::program_data().join("locate64")
    }

    fn on_disk(&self, service_path: &Path) -> PathBuf {
        below(self.root.as_deref(), service_path)
    }

    fn is_elevated(&self) -> bool {
        is_elevated_process()
    }

    fn elevation_hint(&self, action: &str) -> String {
        format!(
            "the Service can only be changed with Administrator rights: run \
             `locate64 service {action}` from an elevated prompt (Run as administrator)"
        )
    }

    fn restart_hint(&self) -> String {
        format!("net stop {0} && net start {0}", self.name)
    }

    fn seed_reader(&self) -> &'static str {
        "Administrators"
    }

    fn seed_notes(&self) -> &'static str {
        "# A change to `shutdown_grace_seconds` reaches the system's shutdown timeout for\n\
         # the Service only after `locate64 service install` is run again.\n"
    }

    fn check_binary(&self, binary: &Path, _group: Option<&str>) -> Result<(), Failure> {
        let absolute = std::path::absolute(binary)?;
        if !absolute.is_file() {
            return Err(Failure(format!(
                "the binary {} is not a file the Service could run",
                binary.display()
            )));
        }
        let account = format!(r"NT SERVICE\{}", self.name);
        if service_can_run(&absolute, &account)? {
            return Ok(());
        }
        Err(Failure(format!(
            "the Service runs as {account}, which cannot read and execute {}: its access rights \
             do not give Users (or the Service) read and execute; install the binary in a \
             machine-wide location such as C:\\Program Files\\locate64 and run `service install` \
             from there (a per-user install, such as Scoop's, is not readable by the Service)",
            binary.display()
        )))
    }

    fn installed_definition(&self) -> Result<Option<String>, Failure> {
        Ok(self.registered()?.map(|r| r.text()))
    }

    fn definition_text(&self, plan: &InstallPlan) -> Option<String> {
        Some(self.definition(plan).registration().text())
    }

    fn service_log(
        &self,
        plan: &InstallPlan,
    ) -> Option<Box<dyn crate::service_first_run::ServiceLog + '_>> {
        Some(Box::new(ServeLog::open(log_path(
            &self.on_disk(&plan.data_dir),
        ))))
    }

    fn render(&self, plan: &InstallPlan) -> Vec<Rendered> {
        let def = self.definition(plan);
        let item = |header: String, text: String| Rendered {
            header,
            path: None,
            text,
            private: false,
        };
        let mut items = vec![item(
            format!("Windows service {}", self.name),
            def.describe(),
        )];
        let access = |path: &Path, protect| {
            item(
                format!("access rights of {}", self.on_disk(path).display()),
                describe_access(&def.account, protect),
            )
        };
        items.push(access(&plan.data_dir, Protect::DataDir));
        if let Some(dir) = self.new_seed_dir(plan) {
            items.push(access(&dir, Protect::SeedDir));
        }
        items.push(access(&plan.seed, Protect::SeedFile));
        if let Some(seed) = &plan.starter_seed {
            let path = self.on_disk(&plan.seed);
            items.push(Rendered {
                header: path.display().to_string(),
                path: Some(path),
                text: seed.clone(),
                private: true,
            });
        }
        items
    }

    fn install(&self, plan: &InstallPlan) -> Result<(), Failure> {
        let data_dir = self.on_disk(&plan.data_dir);
        let seed = self.on_disk(&plan.seed);
        let me = installer_sid();
        let mut trusted: Vec<String> = me.into_iter().collect();
        // a path that already exists must not be a redirection or belong to someone else
        let data_existed = data_dir.exists();
        if data_existed {
            check_existing(&data_dir, &trusted, false)?;
        }
        if seed.exists() {
            check_existing(&seed, &trusted, true)?;
        }
        if let Some(dir) = seed.parent().filter(|d| d.exists()) {
            check_no_redirection(dir)?;
        }
        let def = self.definition(plan);

        let manager = open_manager(SC_MANAGER_ALL_ACCESS)?;
        let image = wide(&def.image_path);
        let account = wide(&def.account);
        let name_w = wide(&def.name);
        let display = wide(def.display_name);
        let access = SERVICE_CHANGE_CONFIG
            | SERVICE_START
            | SERVICE_STOP
            | SERVICE_QUERY_STATUS
            | SERVICE_QUERY_CONFIG
            | DELETE;
        let existing = open_service(&manager, &self.name, access)?;
        let installed = existing.is_some();
        let service = match existing {
            Some(service) => {
                // the new image path must not start at boot before everything below has
                // worked, so the start type drops to demand-start until then
                // SAFETY: all strings are NUL-terminated and outlive the call.
                let ok = unsafe {
                    ChangeServiceConfigW(
                        service.0,
                        SERVICE_NO_CHANGE,
                        INITIAL_START_TYPE,
                        SERVICE_ERROR_NORMAL,
                        image.as_ptr(),
                        std::ptr::null(),
                        std::ptr::null_mut(),
                        std::ptr::null(),
                        account.as_ptr(),
                        std::ptr::null(),
                        display.as_ptr(),
                    )
                };
                if ok == 0 {
                    return Err(install_failure("cannot update the service", &self.name));
                }
                service
            }
            None => {
                // SAFETY: all strings are NUL-terminated and outlive the call.
                let h = unsafe {
                    CreateServiceW(
                        manager.0,
                        name_w.as_ptr(),
                        display.as_ptr(),
                        access,
                        SERVICE_WIN32_OWN_PROCESS,
                        INITIAL_START_TYPE,
                        SERVICE_ERROR_NORMAL,
                        image.as_ptr(),
                        std::ptr::null(),
                        std::ptr::null_mut(),
                        std::ptr::null(),
                        account.as_ptr(),
                        std::ptr::null(),
                    )
                };
                if h.is_null() {
                    return Err(install_failure("cannot create the service", &self.name));
                }
                Sc(h)
            }
        };
        let configured = self.configure(&service, &def, plan, data_existed, &mut trusted);
        match configured {
            Ok(()) => self.start(&service, installed, &data_dir),
            Err(e) => {
                if !installed {
                    // a half-installed Service must not start at boot
                    // SAFETY: the handle has DELETE access.
                    unsafe { DeleteService(service.0) };
                    remove_event_source(&self.name);
                }
                Err(e)
            }
        }
    }

    fn remove(&self) -> Result<Option<Kept>, Failure> {
        let manager = open_manager(SC_MANAGER_CONNECT)?;
        let access = DELETE | SERVICE_STOP | SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG;
        let Some(service) = open_service(&manager, &self.name, access)? else {
            return Ok(None);
        };
        let facts = query_config(&service)
            .map(|(_, image, _)| parse_image_path(&image))
            .ok();
        // a Service that will not stop is still deleted: it goes away once it stops
        if let Err(Failure(why)) = stop_service(&service, &self.name, stop_limit(&service)) {
            eprintln!("warning: {why}; deleting it anyway, so it is removed once it has stopped");
        }
        // SAFETY: the handle has DELETE access.
        if unsafe { DeleteService(service.0) } == 0 {
            // SAFETY: GetLastError has no preconditions.
            if unsafe { GetLastError() } != ERROR_SERVICE_MARKED_FOR_DELETE {
                return Err(last_failure("cannot delete the service"));
            }
        }
        remove_event_source(&self.name);
        let (seed, data_dir) = facts.map_or((None, None), |f| (f.seed, f.data_dir));
        Ok(Some(Kept {
            seed: self.on_disk(&seed.unwrap_or_else(|| self.default_seed_path())),
            data_dir: self.on_disk(&data_dir.unwrap_or_else(|| self.default_data_dir())),
        }))
    }

    fn status(&self) -> Result<Option<ServiceStatus>, Failure> {
        let manager = open_manager(SC_MANAGER_CONNECT)?;
        let access = SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG;
        let Some(service) = open_service(&manager, &self.name, access)? else {
            return Ok(None);
        };
        let state = query_status(&service)?.dwCurrentState;
        let (start, image, _) = query_config(&service)?;
        let facts = parse_image_path(&image);
        Ok(Some(ServiceStatus {
            running: Some(state == SERVICE_RUNNING),
            transition: transition_of(state),
            enabled: Some(start == SERVICE_AUTO_START),
            binary: facts.binary,
            seed: facts.seed.unwrap_or_else(|| self.default_seed_path()),
            data_dir: facts.data_dir.unwrap_or_else(|| self.default_data_dir()),
        }))
    }
}

impl Scm {
    /// Everything after the Service exists: its settings, the access rights, the
    /// starter seed, then the start type, then the start. A failure before the
    /// start type is set leaves the Service demand-start (a fresh one is deleted
    /// by the caller).
    fn configure(
        &self,
        service: &Sc,
        def: &ServiceDefinition,
        plan: &InstallPlan,
        data_existed: bool,
        trusted: &mut Vec<String>,
    ) -> Result<(), Failure> {
        let data_dir = self.on_disk(&plan.data_dir);
        let seed = self.on_disk(&plan.seed);
        set_description(service, def.description)?;
        set_restart_on_failure(service, def)?;
        set_preshutdown_timeout(service, def)?;
        register_event_source(&self.name)?;

        // the account exists now, so the access rights can name it
        let sid = account_sid(&def.account)?;
        trusted.push(sid.clone());
        if let Some(dir) = self.new_seed_dir(plan) {
            std::fs::create_dir_all(self.on_disk(&dir))?;
            apply_access(&self.on_disk(&dir), &sid, Protect::SeedDir, trusted)?;
        }
        std::fs::create_dir_all(&data_dir)?;
        if data_existed {
            // what is already inside was made by someone: nothing may redirect or belong to others
            check_tree(&data_dir, trusted)?;
        }
        apply_access(&data_dir, &sid, Protect::DataDir, trusted)?;
        // non-admins can no longer add entries, so what turns up now got in during install
        check_tree(&data_dir, trusted)?;
        if let Some(text) = &plan.starter_seed {
            if let Some(dir) = seed.parent() {
                std::fs::create_dir_all(dir)?;
            }
            // the directory above passes its rules on, so the file is never open to others
            use std::io::Write;
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&seed)?
                .write_all(text.as_bytes())?;
        }
        apply_access(&seed, &sid, Protect::SeedFile, trusted)?;

        // only now may the Service start at boot
        // SAFETY: the handle has SERVICE_CHANGE_CONFIG access; null leaves the rest as it is.
        let ok = unsafe {
            ChangeServiceConfigW(
                service.0,
                SERVICE_NO_CHANGE,
                def.start_type,
                SERVICE_NO_CHANGE,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        if ok == 0 {
            return Err(last_failure("cannot set the start type"));
        }
        Ok(())
    }

    /// Starts the Service (a reinstalled one is stopped first). A failure here keeps
    /// the Service and its event source: it is installed, it only did not start.
    fn start(&self, service: &Sc, installed: bool, data_dir: &Path) -> Result<(), Failure> {
        if installed {
            stop_service(service, &self.name, stop_limit(service))?;
        }
        // SAFETY: no arguments are passed.
        if unsafe { StartServiceW(service.0, 0, std::ptr::null()) } == 0 {
            // SAFETY: GetLastError has no preconditions.
            let code = unsafe { GetLastError() };
            if code != ERROR_SERVICE_ALREADY_RUNNING {
                let log = log_path(data_dir);
                return Err(os_failure(
                    &format!(
                        "the service is installed but did not start (see the Application \
                         Event Log, source {}, and {})",
                        self.name,
                        log.display()
                    ),
                    code,
                ));
            }
        }
        Ok(())
    }
}

/// What `status` says instead of yes or no while the Service changes state.
fn transition_of(state: u32) -> Option<&'static str> {
    match state {
        SERVICE_START_PENDING => Some("starting"),
        SERVICE_STOP_PENDING => Some("stopping"),
        SERVICE_CONTINUE_PENDING | SERVICE_PAUSE_PENDING => Some("changing"),
        _ => None,
    }
}

/// A failed create or update; a Service that is marked for deletion (it was
/// removed while something still held it open) needs its own advice.
fn install_failure(what: &str, name: &str) -> Failure {
    // SAFETY: GetLastError has no preconditions.
    let code = unsafe { GetLastError() };
    if code == ERROR_SERVICE_MARKED_FOR_DELETE {
        Failure(format!(
            "{what}: service {name} is marked for deletion; it goes away once it has stopped \
             and no program (such as the Services window) keeps it open, then run install again"
        ))
    } else {
        os_failure(what, code)
    }
}

fn set_description(service: &Sc, text: &str) -> Result<(), Failure> {
    let mut text = wide(text);
    let description = SERVICE_DESCRIPTIONW {
        lpDescription: text.as_mut_ptr(),
    };
    // SAFETY: the structure matches SERVICE_CONFIG_DESCRIPTION.
    let ok = unsafe {
        ChangeServiceConfig2W(
            service.0,
            SERVICE_CONFIG_DESCRIPTION,
            (&raw const description).cast(),
        )
    };
    if ok == 0 {
        Err(last_failure("cannot set the service description"))
    } else {
        Ok(())
    }
}

/// The SCM's `Restart=on-failure`: restart after the definition's delays, also
/// after an exit with an error code.
fn set_restart_on_failure(service: &Sc, def: &ServiceDefinition) -> Result<(), Failure> {
    let mut actions = def.restart_delays_ms.map(|delay_ms| SC_ACTION {
        Type: SC_ACTION_RESTART,
        Delay: delay_ms,
    });
    let failure = SERVICE_FAILURE_ACTIONSW {
        dwResetPeriod: def.reset_period_secs,
        lpRebootMsg: std::ptr::null_mut(),
        lpCommand: std::ptr::null_mut(),
        cActions: actions.len() as u32,
        lpsaActions: actions.as_mut_ptr(),
    };
    // SAFETY: the structure matches SERVICE_CONFIG_FAILURE_ACTIONS.
    let ok = unsafe {
        ChangeServiceConfig2W(
            service.0,
            SERVICE_CONFIG_FAILURE_ACTIONS,
            (&raw const failure).cast(),
        )
    };
    if ok == 0 {
        return Err(last_failure("cannot set the failure actions"));
    }
    let flag = SERVICE_FAILURE_ACTIONS_FLAG {
        fFailureActionsOnNonCrashFailures: 1,
    };
    // SAFETY: the structure matches SERVICE_CONFIG_FAILURE_ACTIONS_FLAG.
    let ok = unsafe {
        ChangeServiceConfig2W(
            service.0,
            SERVICE_CONFIG_FAILURE_ACTIONS_FLAG,
            (&raw const flag).cast(),
        )
    };
    if ok == 0 {
        Err(last_failure("cannot set the failure actions"))
    } else {
        Ok(())
    }
}

/// How long the system waits for the Service at shutdown.
fn set_preshutdown_timeout(service: &Sc, def: &ServiceDefinition) -> Result<(), Failure> {
    let info = SERVICE_PRESHUTDOWN_INFO {
        dwPreshutdownTimeout: def.preshutdown_ms,
    };
    // SAFETY: the structure matches SERVICE_CONFIG_PRESHUTDOWN_INFO.
    let ok = unsafe {
        ChangeServiceConfig2W(
            service.0,
            SERVICE_CONFIG_PRESHUTDOWN_INFO,
            (&raw const info).cast(),
        )
    };
    if ok == 0 {
        Err(last_failure("cannot set the shutdown timeout"))
    } else {
        Ok(())
    }
}

// ---- the runtime of `serve --windows-service` -----------------------------

/// What the SCM asked for, as far as the Server cares.
#[derive(Debug, PartialEq, Clone, Copy)]
enum Control {
    /// A stop request or a system shutdown: both end in the graceful shutdown.
    Stop,
    Interrogate,
    Unsupported,
}

fn classify(code: u32) -> Control {
    match code {
        SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN | SERVICE_CONTROL_PRESHUTDOWN => {
            Control::Stop
        }
        SERVICE_CONTROL_INTERROGATE => Control::Interrogate,
        _ => Control::Unsupported,
    }
}

/// Turns the SCM's stop, pre-shutdown and shutdown requests into a stop source of `serve`.
#[derive(Default)]
struct StopSignal(tokio::sync::Notify);

impl StopSignal {
    /// Handles one control code; true when it asked to stop.
    fn on_control(&self, code: u32) -> bool {
        let stop = classify(code) == Control::Stop;
        if stop {
            // a permit is kept, so a request before `source` is polled is not lost
            self.0.notify_one();
        }
        stop
    }

    fn source(self: &Arc<Self>) -> StopSource {
        let signal = self.clone();
        Box::pin(async move { signal.0.notified().await })
    }
}

/// The state the Service reports and what `Interrogate` repeats.
struct Reporter {
    handle: usize,
    state: u32,
    checkpoint: u32,
    /// The wait hint of the stop-pending state: the shutdown grace plus a margin.
    stop_hint_ms: u32,
}

static STOP: OnceLock<Arc<StopSignal>> = OnceLock::new();
static REPORTER: Mutex<Option<Reporter>> = Mutex::new(None);
static ARGS: OnceLock<RuntimeArgs> = OnceLock::new();
static STOP_TICKER: AtomicBool = AtomicBool::new(false);
/// How often a start or stop in progress shows progress to the SCM.
const TICK: Duration = Duration::from_secs(2);

struct RuntimeArgs {
    config: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    insecure_http: bool,
    verbosity: crate::logging::Verbosity,
}

/// Sends `state` to the SCM (with a growing checkpoint while it stays pending).
fn send(r: &mut Reporter, state: u32, exit: Option<u32>) {
    let pending = is_pending(state);
    if r.state == state && pending {
        r.checkpoint += 1;
    } else if !pending {
        r.checkpoint = 0;
    }
    r.state = state;
    let (win32, specific) = match exit {
        Some(code) => (ERROR_SERVICE_SPECIFIC_ERROR, code),
        None => (0, 0),
    };
    let status = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if state == SERVICE_RUNNING {
            SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_PRESHUTDOWN
        } else {
            0
        },
        dwWin32ExitCode: win32,
        dwServiceSpecificExitCode: specific,
        dwCheckPoint: r.checkpoint,
        dwWaitHint: match state {
            SERVICE_STOP_PENDING => r.stop_hint_ms,
            SERVICE_START_PENDING => WAIT_HINT_MS,
            _ => 0,
        },
    };
    // SAFETY: the handle came from RegisterServiceCtrlHandlerExW.
    unsafe { SetServiceStatus(r.handle as SERVICE_STATUS_HANDLE, &status) };
}

/// Reports `state`.
fn report(state: u32, exit: Option<u32>) {
    let mut guard = REPORTER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(r) = guard.as_mut() {
        send(r, state, exit);
    }
}

/// Repeats `state` with a new checkpoint while the Service is still in it.
fn tick_pending(state: u32, started: Instant) -> bool {
    let mut guard = REPORTER.lock().unwrap_or_else(|e| e.into_inner());
    match guard.as_mut() {
        Some(r) if r.state == state => {
            // past its budget a start or stop is really hung: stop showing progress
            let budget = match state {
                SERVICE_STOP_PENDING => r.stop_hint_ms,
                _ => WAIT_HINT_MS,
            };
            if started.elapsed() > Duration::from_millis(budget.into()) {
                return false;
            }
            send(r, state, None);
            true
        }
        _ => false,
    }
}

/// Sets the wait hint of a stop from the Server's shutdown grace.
fn set_stop_hint(grace: Duration) {
    let hint = shutdown_budget(grace).as_millis().min(u32::MAX.into()) as u32;
    if let Some(r) = REPORTER.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        r.stop_hint_ms = hint;
    }
}

/// While the Service stays in the pending `state` (a start or a stop), shows the
/// SCM a new checkpoint every `TICK`, so a slow start or a long shutdown grace is
/// not taken for a hang. It stops once the state's budget (`WAIT_HINT_MS` for a
/// start, the stop hint for a stop) is spent, so a real hang still shows.
fn keep_alive(state: u32) {
    let started = Instant::now();
    std::thread::spawn(move || {
        while {
            std::thread::sleep(TICK);
            tick_pending(state, started)
        } {}
    });
}

/// Starts the stop ticker once, however many stop requests come.
fn keep_stop_alive() {
    if !STOP_TICKER.swap(true, Ordering::SeqCst) {
        keep_alive(SERVICE_STOP_PENDING);
    }
}

fn current_state() -> u32 {
    REPORTER
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map_or(SERVICE_STOPPED, |r| r.state)
}

unsafe extern "system" fn control_handler(
    code: u32,
    _event_type: u32,
    _event_data: *mut core::ffi::c_void,
    _context: *mut core::ffi::c_void,
) -> u32 {
    match classify(code) {
        Control::Stop => {
            report(SERVICE_STOP_PENDING, None);
            keep_stop_alive();
            if let Some(stop) = STOP.get() {
                stop.on_control(code);
            }
            0
        }
        Control::Interrogate => {
            report(current_state(), None);
            0
        }
        Control::Unsupported => ERROR_CALL_NOT_IMPLEMENTED,
    }
}

/// Hands the process to the SCM dispatcher; returns when the Service has stopped.
pub fn run_as_service(cli: &Cli, args: &ServeArgs) -> Result<u8, Failure> {
    let _ = ARGS.set(RuntimeArgs {
        config: cli.config.clone(),
        data_dir: cli.data_dir.clone(),
        insecure_http: args.insecure_http,
        verbosity: cli.verbosity(),
    });
    let mut name = wide(DEFAULT_NAME);
    let table = [
        SERVICE_TABLE_ENTRYW {
            lpServiceName: name.as_mut_ptr(),
            lpServiceProc: Some(service_main),
        },
        SERVICE_TABLE_ENTRYW {
            lpServiceName: std::ptr::null_mut(),
            lpServiceProc: None,
        },
    ];
    // SAFETY: the table ends with a null entry and outlives the call.
    if unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) } == 0 {
        // SAFETY: GetLastError has no preconditions.
        return Err(match unsafe { GetLastError() } {
            ERROR_FAILED_SERVICE_CONTROLLER_CONNECT => Failure(
                "`serve --windows-service` runs only under the Service Control Manager; \
                 use `locate64 serve` in a console, or `locate64 service install`"
                    .into(),
            ),
            code => os_failure("cannot connect to the Service Control Manager", code),
        });
    }
    Ok(0)
}

unsafe extern "system" fn service_main(argc: u32, argv: *mut *mut u16) {
    let name = if argc > 0 && !argv.is_null() {
        // SAFETY: the SCM passes `argc` NUL-terminated strings; the first is the name.
        from_wide(unsafe { *argv })
    } else {
        DEFAULT_NAME.to_string()
    };
    let stop = STOP.get_or_init(|| Arc::new(StopSignal::default())).clone();
    let name_w = wide(&name);
    // SAFETY: `control_handler` has the HANDLER_FUNCTION_EX signature.
    let handle = unsafe {
        RegisterServiceCtrlHandlerExW(name_w.as_ptr(), Some(control_handler), std::ptr::null())
    };
    if handle.is_null() {
        return;
    }
    *REPORTER.lock().unwrap_or_else(|e| e.into_inner()) = Some(Reporter {
        handle: handle as usize,
        state: SERVICE_STOPPED,
        checkpoint: 0,
        stop_hint_ms: WAIT_HINT_MS,
    });
    report(SERVICE_START_PENDING, None);
    keep_alive(SERVICE_START_PENDING);
    let args = ARGS.get().expect("set before the dispatcher starts");
    match run_server(&name, args, &stop) {
        Ok(()) => report(SERVICE_STOPPED, None),
        Err(Failure(message)) => {
            report_event(&name, true, &format!("locate64 server failed: {message}"));
            report(SERVICE_STOPPED, Some(EXIT_SERVER_FAILED));
        }
    }
}

/// Where this mode's operational log goes: `serve.log` in the data directory.
fn log_path(data_dir: &Path) -> PathBuf {
    data_dir.join("serve.log")
}

/// The Service's `serve.log`, for the first-run step of `install`. Its lines
/// start with a UTC stamp of whole seconds, which sorts as text.
struct ServeLog {
    path: PathBuf,
    /// How long the file was before `install` started the Service: what is
    /// before it is not read again.
    offset: u64,
}

/// How much of the end of the log `tail` reads at most.
const TAIL_BYTES: u64 = 16 * 1024;

impl ServeLog {
    /// The log as it is now (empty or absent: from the start).
    fn open(path: PathBuf) -> ServeLog {
        let offset = std::fs::metadata(&path).map_or(0, |m| m.len());
        ServeLog { path, offset }
    }

    /// The bytes from `from` to the end, as text.
    fn read_from(&self, from: u64) -> Result<String, String> {
        use std::io::{Read, Seek, SeekFrom};
        let fail = |e: std::io::Error| format!("cannot read {}: {e}", self.path.display());
        let mut file = std::fs::File::open(&self.path).map_err(fail)?;
        let len = file.metadata().map_err(fail)?.len();
        // a log that shrank was replaced: read it all
        let from = if from > len { 0 } else { from };
        file.seek(SeekFrom::Start(from)).map_err(fail)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(fail)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

impl crate::service_first_run::ServiceLog for ServeLog {
    fn since(&self, started: std::time::SystemTime) -> Result<String, String> {
        let secs = started
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let from = crate::update_cmd::utc_stamp(secs);
        let text = self.read_from(self.offset)?;
        Ok(text
            .split_inclusive('\n')
            .filter(|line| {
                line.get(..from.len())
                    .is_some_and(|stamp| stamp >= from.as_str())
            })
            .collect())
    }

    fn tail(&self, lines: usize) -> Result<String, String> {
        let len = std::fs::metadata(&self.path)
            .map_err(|e| format!("cannot read {}: {e}", self.path.display()))?
            .len();
        let from = len.saturating_sub(TAIL_BYTES);
        let text = self.read_from(from)?;
        // a cut in the middle of a line leaves a partial first line
        let text = match from {
            0 => text.as_str(),
            _ => text.split_once('\n').map_or("", |(_, rest)| rest),
        };
        let all: Vec<&str> = text.split_inclusive('\n').collect();
        Ok(all[all.len().saturating_sub(lines)..].concat())
    }

    fn show_hint(&self) -> String {
        self.path.display().to_string()
    }
}

fn run_server(name: &str, args: &RuntimeArgs, stop: &Arc<StopSignal>) -> Result<(), Failure> {
    let mut options = crate::serve_cmd::options_for_serving(
        args.config.as_deref(),
        args.data_dir.clone(),
        args.insecure_http,
    )?;
    set_stop_hint(options.shutdown_grace);
    let log_file = log_path(&options.data_dir);
    crate::logging::note_flags(&mut options.sources, args.verbosity);
    crate::logging::init_file(args.verbosity, options.log_level.as_deref(), &log_file)?;
    // a Service has no stderr: audit records go to serve.log with the rest
    options.audit = Some(Arc::new(move |r| {
        let _ = crate::update_cmd::append_log_line(&log_file, &r.to_json_line());
    }));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let started_name = name.to_string();
    let result = runtime.block_on(async {
        serve(options, vec![stop.source()], |addr| {
            report(SERVICE_RUNNING, None);
            report_event(
                &started_name,
                false,
                &format!("locate64 server started, listening on {addr}"),
            );
        })
        .await
    });
    if let Err(Failure(message)) = &result {
        tracing::error!("error: {message}");
    }
    // an Update that outlived the grace is left behind: Indexes are replaced atomically
    runtime.shutdown_timeout(Duration::ZERO);
    result.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_path_is_the_binary_and_serve_flags_and_reads_back() {
        let image = render_image_path(
            r"C:\Program Files\locate64\locate64.exe",
            Path::new(r"C:\ProgramData\locate64\seed.toml"),
            Path::new(r"C:\ProgramData\locate64"),
        );
        assert_eq!(
            image,
            r#""C:\Program Files\locate64\locate64.exe" serve --windows-service --config C:\ProgramData\locate64\seed.toml --data-dir C:\ProgramData\locate64"#
        );
        assert_eq!(
            parse_image_path(&image),
            ImageFacts {
                binary: Some(r"C:\Program Files\locate64\locate64.exe".into()),
                seed: Some(r"C:\ProgramData\locate64\seed.toml".into()),
                data_dir: Some(r"C:\ProgramData\locate64".into()),
            }
        );
    }

    #[test]
    fn paths_with_spaces_and_trailing_backslashes_round_trip() {
        let image = render_image_path(
            r"C:\a b\locate64.exe",
            Path::new(r"D:\my config\seed.toml"),
            Path::new(r"D:\my data\"),
        );
        assert!(image.contains(r#"--data-dir "D:\my data\\""#), "{image}");
        let facts = parse_image_path(&image);
        assert_eq!(facts.seed, Some(r"D:\my config\seed.toml".into()));
        assert_eq!(facts.data_dir, Some(r"D:\my data\".into()));
    }

    #[test]
    fn a_quote_inside_an_argument_is_escaped() {
        assert_eq!(quote_arg(r#"a"b"#), r#""a\"b""#);
        assert_eq!(split_command_line(r#""a\"b" c"#), [r#"a"b"#, "c"]);
        assert_eq!(quote_arg(""), r#""""#);
        assert_eq!(split_command_line(r#"a "" b"#), ["a", "", "b"]);
    }

    #[test]
    fn stop_and_system_shutdown_are_stop_requests() {
        assert_eq!(classify(SERVICE_CONTROL_STOP), Control::Stop);
        assert_eq!(classify(SERVICE_CONTROL_SHUTDOWN), Control::Stop);
        assert_eq!(classify(SERVICE_CONTROL_INTERROGATE), Control::Interrogate);
        assert_eq!(classify(SERVICE_CONTROL_PAUSE), Control::Unsupported);
    }

    #[test]
    fn a_stop_request_resolves_the_stop_source_even_before_it_is_polled() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        for code in [SERVICE_CONTROL_STOP, SERVICE_CONTROL_SHUTDOWN] {
            let signal = Arc::new(StopSignal::default());
            let source = signal.source();
            assert!(signal.on_control(code));
            runtime
                .block_on(async { tokio::time::timeout(Duration::from_secs(5), source).await })
                .expect("the stop source resolves");
        }
    }

    #[test]
    fn other_controls_do_not_stop_the_server() {
        let signal = Arc::new(StopSignal::default());
        assert!(!signal.on_control(SERVICE_CONTROL_INTERROGATE));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let waited = runtime.block_on(async {
            tokio::time::timeout(Duration::from_millis(50), signal.source()).await
        });
        assert!(waited.is_err(), "no stop was requested");
    }

    #[test]
    fn the_log_is_serve_log_in_the_data_directory() {
        assert_eq!(
            log_path(Path::new(r"C:\ProgramData\locate64")),
            Path::new(r"C:\ProgramData\locate64\serve.log")
        );
    }

    const SID: &str = "S-1-5-80-1-2-3-4-5";

    #[test]
    fn the_data_directory_dacl_is_protected_and_gives_the_service_modify_only() {
        assert_eq!(
            dacl_sddl(SID, Protect::DataDir),
            "O:BAD:P(A;OICI;0x1301bf;;;S-1-5-80-1-2-3-4-5)(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"
        );
    }

    #[test]
    fn the_seed_file_dacl_gives_the_service_read_and_does_not_inherit() {
        assert_eq!(
            dacl_sddl(SID, Protect::SeedFile),
            "O:BAD:P(A;;FR;;;S-1-5-80-1-2-3-4-5)(A;;FA;;;SY)(A;;FA;;;BA)"
        );
        assert_eq!(
            dacl_sddl(SID, Protect::SeedDir),
            "O:BAD:P(A;OICI;FR;;;S-1-5-80-1-2-3-4-5)(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"
        );
    }

    #[test]
    fn the_dry_run_text_lists_the_same_three_accounts() {
        let text = describe_access(r"NT SERVICE\locate64-server", Protect::DataDir);
        assert_eq!(
            text,
            "owner: Administrators\n\
             inherited access from the parent folder: removed\n\
             NT SERVICE\\locate64-server: modify\n\
             SYSTEM: full control\n\
             Administrators: full control"
        );
    }

    #[test]
    fn the_system_accepts_every_dacl_built() {
        for protect in [Protect::DataDir, Protect::SeedDir, Protect::SeedFile] {
            assert!(
                security_descriptor(&dacl_sddl(SID, protect)).is_ok(),
                "{protect:?}"
            );
        }
    }

    #[test]
    fn only_administrators_system_and_the_listed_accounts_are_trusted_owners() {
        let extra = ["S-1-5-21-1-2-3-1001".to_string()];
        assert!(is_trusted_owner("S-1-5-32-544", &[]));
        assert!(is_trusted_owner("S-1-5-18", &[]));
        assert!(is_trusted_owner("S-1-5-21-1-2-3-1001", &extra));
        assert!(!is_trusted_owner("S-1-5-21-1-2-3-1001", &[]));
        assert!(!is_trusted_owner("S-1-5-32-545", &extra));
    }

    fn me() -> Vec<String> {
        vec![installer_sid().expect("the token has a user")]
    }

    /// A directory junction `link` to `target`, made the way an unprivileged user can.
    fn junction(link: &Path, target: &Path) {
        let made = std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(
            made.status.success(),
            "{}",
            String::from_utf8_lossy(&made.stdout)
        );
    }

    #[test]
    fn a_directory_owned_by_someone_else_is_refused_by_name_and_the_installing_user_is_trusted() {
        let dir = tempfile::TempDir::new().unwrap();
        // an elevated process creates directories owned by Administrators, which is trusted
        if !is_elevated_process() {
            let Failure(message) = check_existing(dir.path(), &[], false).unwrap_err();
            assert!(
                message.contains(&dir.path().display().to_string()),
                "{message}"
            );
            assert!(
                message.contains("not by Administrators, SYSTEM or the installing user"),
                "{message}"
            );
        }
        assert!(check_existing(dir.path(), &me(), false).is_ok());
    }

    #[test]
    fn a_junction_is_refused_as_the_path_and_as_an_ancestor() {
        let dir = tempfile::TempDir::new().unwrap();
        let target = dir.path().join("target");
        std::fs::create_dir_all(target.join("inner")).unwrap();
        let link = dir.path().join("link");
        junction(&link, &target);
        let Failure(message) = check_existing(&link, &me(), false).unwrap_err();
        assert!(
            message.contains(&link.display().to_string()) && message.contains("junction"),
            "{message}"
        );
        // the path itself is a real folder, but it is reached through the junction
        let Failure(message) = check_existing(&link.join("inner"), &me(), false).unwrap_err();
        assert!(message.contains(&link.display().to_string()), "{message}");
        assert!(check_existing(&target.join("inner"), &me(), false).is_ok());
    }

    #[test]
    fn a_seed_file_with_a_second_hard_link_is_refused() {
        let dir = tempfile::TempDir::new().unwrap();
        let seed = dir.path().join("seed.toml");
        std::fs::write(&seed, "bind = \"127.0.0.1:1\"\n").unwrap();
        assert!(check_existing(&seed, &me(), true).is_ok());
        std::fs::hard_link(&seed, dir.path().join("other.toml")).unwrap();
        let Failure(message) = check_existing(&seed, &me(), true).unwrap_err();
        assert!(
            message.contains(&seed.display().to_string()) && message.contains("hard links"),
            "{message}"
        );
    }

    #[test]
    fn the_tree_below_a_data_directory_may_hold_no_junction_and_no_foreign_owner() {
        let dir = tempfile::TempDir::new().unwrap();
        std::fs::create_dir_all(dir.path().join("a").join("b")).unwrap();
        std::fs::write(dir.path().join("a").join("b").join("f"), "x").unwrap();
        assert!(check_tree(dir.path(), &me()).is_ok());
        if !is_elevated_process() {
            let Failure(message) = check_tree(dir.path(), &[]).unwrap_err();
            assert!(
                message.contains(&dir.path().join("a").display().to_string()),
                "{message}"
            );
        }
        // a hard-linked file would have its other name's access rights rewritten
        let original = dir.path().join("a").join("f2");
        std::fs::write(&original, "x").unwrap();
        let alias = dir.path().join("alias");
        std::fs::hard_link(&original, &alias).unwrap();
        let Failure(message) = check_tree(dir.path(), &me()).unwrap_err();
        assert!(message.contains("hard links"), "{message}");
        std::fs::remove_file(&alias).unwrap();
        assert!(check_tree(dir.path(), &me()).is_ok());
        let elsewhere = tempfile::TempDir::new().unwrap();
        let link = dir.path().join("a").join("b").join("link");
        junction(&link, elsewhere.path());
        let Failure(message) = check_tree(dir.path(), &me()).unwrap_err();
        assert!(message.contains(&link.display().to_string()), "{message}");
    }

    #[test]
    fn the_start_type_is_a_definition_field_and_the_grace_note_shows_in_the_dry_run() {
        let plan = InstallPlan {
            exe: r"C:\a\locate64.exe".into(),
            seed: r"C:\s\seed.toml".into(),
            data_dir: r"C:\d".into(),
            starter_seed: None,
            group: None,
        };
        let mut def = ServiceDefinition::new("x", &plan, Duration::from_secs(10));
        assert_eq!(def.start_type, SERVICE_AUTO_START);
        assert_eq!(INITIAL_START_TYPE, SERVICE_DEMAND_START);
        assert!(def.describe().contains("start: automatic"));
        def.start_type = SERVICE_DEMAND_START;
        def.grace_note = Some(" (the default: unreadable)");
        let text = def.describe();
        assert!(text.contains("start: manual"), "{text}");
        assert!(
            text.contains("gets 30 s to stop (the default: unreadable)"),
            "{text}"
        );
    }

    #[test]
    fn the_definition_is_what_install_registers_and_dry_run_prints() {
        let plan = InstallPlan {
            exe: r"C:\Program Files\locate64\locate64.exe".into(),
            seed: r"C:\ProgramData\locate64\seed.toml".into(),
            data_dir: r"C:\ProgramData\locate64".into(),
            starter_seed: None,
            group: None,
        };
        let def = ServiceDefinition::new("locate64-server", &plan, Duration::from_secs(10));
        assert_eq!(def.account, r"NT SERVICE\locate64-server");
        // the grace plus a margin
        assert_eq!(def.preshutdown_ms, 30_000);
        let text = def.describe();
        assert!(text.contains(&def.image_path), "{text}");
        assert!(text.contains("restart after 5 s, 5 s, 30 s"), "{text}");
        assert!(text.contains("the Service gets 30 s"), "{text}");
        let long = ServiceDefinition::new("x", &plan, Duration::from_secs(120));
        assert_eq!(long.preshutdown_ms, 140_000);
    }

    #[test]
    fn the_shutdown_grace_comes_from_the_seed_file() {
        let data = Path::new(r"C:\data");
        assert_eq!(shutdown_grace(None, data), Duration::from_secs(10));
        assert_eq!(
            shutdown_grace(Some("shutdown_grace_seconds = 45\n"), data),
            Duration::from_secs(45)
        );
        assert_eq!(
            shutdown_grace(Some("bind = \"nonsense"), data),
            Duration::from_secs(10)
        );
    }

    #[test]
    fn pre_shutdown_is_a_stop_request() {
        assert_eq!(classify(SERVICE_CONTROL_PRESHUTDOWN), Control::Stop);
        let signal = Arc::new(StopSignal::default());
        assert!(signal.on_control(SERVICE_CONTROL_PRESHUTDOWN));
    }

    #[test]
    fn pending_states_are_reported_as_such_not_as_running() {
        assert_eq!(transition_of(SERVICE_START_PENDING), Some("starting"));
        assert_eq!(transition_of(SERVICE_STOP_PENDING), Some("stopping"));
        assert_eq!(transition_of(SERVICE_RUNNING), None);
        assert_eq!(transition_of(SERVICE_STOPPED), None);
    }

    fn plan(exe: &str) -> InstallPlan {
        InstallPlan {
            exe: exe.into(),
            seed: r"C:\ProgramData\locate64\seed.toml".into(),
            data_dir: r"C:\ProgramData\locate64".into(),
            starter_seed: None,
            group: None,
        }
    }

    #[test]
    fn the_definition_text_changes_with_the_binary_and_matches_what_is_read_back() {
        let scm = Scm::new(None, "l64test-unit-text");
        let old = scm.definition_text(&plan(r"C:\old\locate64.exe")).unwrap();
        let new = scm.definition_text(&plan(r"C:\new\locate64.exe")).unwrap();
        assert!(old.contains("start: automatic"), "{old}");
        assert!(old.contains(r"C:\old\locate64.exe"), "{old}");
        assert_ne!(old, new);
        // what the SCM returns for an installed service is rendered the same way
        let image = render_image_path(
            r"C:\old\locate64.exe",
            Path::new(r"C:\ProgramData\locate64\seed.toml"),
            Path::new(r"C:\ProgramData\locate64"),
        );
        let read_back = Registration {
            account: r"NT SERVICE\l64test-unit-text".into(),
            start_type: SERVICE_AUTO_START,
            image_path: image,
            preshutdown_ms: Some(30_000),
            failure: Some(FailureActions {
                reset_secs: RESET_PERIOD_SECS,
                actions: RESTART_DELAYS_MS
                    .iter()
                    .map(|ms| (SC_ACTION_RESTART, *ms))
                    .collect(),
            }),
        };
        assert_eq!(read_back.text(), old);
    }

    #[test]
    fn a_changed_shutdown_grace_account_or_failure_action_changes_the_text() {
        let scm = Scm::new(None, "l64test-unit-text");
        let dir = tempfile::TempDir::new().unwrap();
        let seed = dir.path().join("seed.toml");
        let mut p = plan(r"C:\old\locate64.exe");
        p.seed = seed.clone();
        std::fs::write(&seed, "shutdown_grace_seconds = 10\n").unwrap();
        let before = scm.definition_text(&p).unwrap();
        assert!(before.contains("the Service gets 30 s to stop"), "{before}");
        std::fs::write(&seed, "shutdown_grace_seconds = 60\n").unwrap();
        let after = scm.definition_text(&p).unwrap();
        assert!(after.contains("the Service gets 80 s to stop"), "{after}");
        let mut other = scm.definition(&p).registration();
        other.account = r"NT SERVICE\other".into();
        assert_ne!(other.text(), after);
        let mut other = scm.definition(&p).registration();
        other.failure = Some(FailureActions {
            reset_secs: RESET_PERIOD_SECS,
            actions: vec![(SC_ACTION_NONE, 0)],
        });
        assert_ne!(other.text(), after);
    }

    /// A file whose access rights are only the entries `icacls_args` give (no
    /// inheritance), for the binary check.
    fn file_with_rights(dir: &Path, icacls_args: &[&str]) -> PathBuf {
        let file = dir.join("locate64.exe");
        std::fs::write(&file, "x").unwrap();
        let out = std::process::Command::new("icacls.exe")
            .arg(&file)
            .arg("/inheritance:r")
            .args(icacls_args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        file
    }

    #[test]
    fn a_deny_for_users_cannot_be_cancelled_by_an_allow_for_everyone() {
        // the DACL is (D;;FRFX;;;BU)(A;;FRFX;;;WD): Users are denied first
        let dir = tempfile::TempDir::new().unwrap();
        let user = std::env::var("USERNAME").unwrap();
        let file = file_with_rights(
            dir.path(),
            &[
                "/grant:r",
                &format!("{user}:F"),
                "/grant",
                "*S-1-1-0:(RX)",
                "/deny",
                "*S-1-5-32-545:(RX)",
            ],
        );
        let scm = Scm::new(None, "l64test-unit-bin");
        assert!(scm.check_binary(&file, None).is_err());
    }

    #[test]
    fn an_allow_for_a_group_of_the_services_token_is_enough() {
        // SERVICE is in the token, and neither Users nor Everyone is named
        let dir = tempfile::TempDir::new().unwrap();
        let file = file_with_rights(dir.path(), &["/grant:r", "*S-1-5-6:(RX)"]);
        let scm = Scm::new(None, "l64test-unit-bin");
        assert!(scm.check_binary(&file, None).is_ok());
    }

    fn ace(allow: bool, sid: &str, mask: u32) -> Ace {
        Ace {
            allow,
            sid: sid.into(),
            mask,
        }
    }

    #[test]
    fn entries_are_taken_in_order_and_rights_add_up_across_groups() {
        let token: Vec<String> = ["S-1-1-0", "S-1-5-32-545"].map(String::from).to_vec();
        let (read, exec) = (FILE_READ_DATA, FILE_EXECUTE);
        let need = read | exec;
        // read from one group, execute from another
        let split = [ace(true, "S-1-1-0", read), ace(true, "S-1-5-32-545", exec)];
        assert!(access_granted(&split, &token, need));
        // a deny first wins, a deny after the allows does not
        let deny_first = [ace(false, "S-1-5-32-545", exec), ace(true, "S-1-1-0", need)];
        assert!(!access_granted(&deny_first, &token, need));
        let deny_last = [ace(true, "S-1-1-0", need), ace(false, "S-1-5-32-545", exec)];
        assert!(access_granted(&deny_last, &token, need));
        // entries for accounts that are not in the token do not count
        assert!(!access_granted(
            &[ace(true, "S-1-5-21-1", need)],
            &token,
            need
        ));
        // a generic right counts as its file rights
        assert!(access_granted(
            &[ace(true, "S-1-1-0", GENERIC_ALL)],
            &token,
            need
        ));
    }

    #[test]
    fn a_binary_that_users_can_read_and_execute_is_accepted() {
        let scm = Scm::new(None, "l64test-unit-bin");
        let cmd = PathBuf::from(std::env::var("SystemRoot").unwrap()).join(r"System32\cmd.exe");
        assert!(scm.check_binary(&cmd, None).is_ok());
    }

    #[test]
    fn a_missing_binary_is_refused() {
        let scm = Scm::new(None, "l64test-unit-bin");
        assert!(
            scm.check_binary(Path::new(r"C:\no\such\locate64.exe"), None)
                .is_err()
        );
    }

    #[test]
    fn a_service_that_is_not_installed_has_no_installed_definition() {
        let scm = Scm::new(None, "l64test-unit-none");
        assert!(scm.installed_definition().ok().unwrap().is_none());
    }

    #[test]
    fn the_serve_log_since_a_start_keeps_the_lines_stamped_at_or_after_it() {
        use crate::service_first_run::ServiceLog;
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("serve.log");
        std::fs::write(
            &path,
            "2026-12-04T10:00:00Z old line\n2026-12-04T10:00:05Z first\n2026-12-04T10:01:00Z second\n",
        )
        .unwrap();
        let log = ServeLog {
            path: path.clone(),
            offset: 0,
        };
        // 10:00:05.5: the stamps have whole seconds, so that second counts
        let started = std::time::UNIX_EPOCH + Duration::from_millis(1_796_378_405_500);
        assert_eq!(
            log.since(started).unwrap(),
            "2026-12-04T10:00:05Z first\n2026-12-04T10:01:00Z second\n"
        );
        assert_eq!(log.tail(1).unwrap(), "2026-12-04T10:01:00Z second\n");
        assert_eq!(log.show_hint(), path.display().to_string());
        let missing = ServeLog::open(dir.path().join("none.log"));
        assert!(missing.since(std::time::UNIX_EPOCH).is_err());
    }

    #[test]
    fn the_log_is_read_from_where_it_ended_before_install_and_the_tail_is_bounded() {
        use crate::service_first_run::ServiceLog;
        use std::io::Write;
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("serve.log");
        // a long log of earlier runs, all stamped in the far future
        let old: String = (0..2000)
            .map(|i| format!("2999-01-01T00:00:00Z earlier line {i}\n"))
            .collect();
        std::fs::write(&path, &old).unwrap();
        let log = ServeLog::open(path.clone());
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"2999-01-01T00:00:01Z new line\n")
            .unwrap();
        assert_eq!(
            log.since(std::time::UNIX_EPOCH).unwrap(),
            "2999-01-01T00:00:01Z new line\n"
        );
        assert_eq!(
            log.tail(2).unwrap(),
            "2999-01-01T00:00:00Z earlier line 1999\n2999-01-01T00:00:01Z new line\n"
        );
        // asked for more lines than the bound holds: only whole lines of the end
        let all = log.tail(100_000).unwrap();
        assert!(all.len() as u64 <= TAIL_BYTES, "{}", all.len());
        assert!(all.starts_with("2999-"), "{}", &all[..40]);
        // a log that was replaced by a shorter one is read from its start
        std::fs::write(&path, "2999-01-01T00:00:02Z fresh\n").unwrap();
        assert_eq!(
            log.since(std::time::UNIX_EPOCH).unwrap(),
            "2999-01-01T00:00:02Z fresh\n"
        );
    }

    #[test]
    fn a_right_set_without_synchronize_is_not_enough_to_run_a_binary() {
        let token = vec!["S-1-1-0".to_string()];
        let without = [ace(true, "S-1-1-0", FILE_READ_DATA | FILE_EXECUTE)];
        assert!(access_granted(
            &without,
            &token,
            FILE_READ_DATA | FILE_EXECUTE
        ));
        assert!(!access_granted(
            &without,
            &token,
            FILE_READ_DATA | FILE_EXECUTE | SYNCHRONIZE
        ));
        let with = [ace(
            true,
            "S-1-1-0",
            FILE_READ_DATA | FILE_EXECUTE | SYNCHRONIZE,
        )];
        assert!(access_granted(
            &with,
            &token,
            FILE_READ_DATA | FILE_EXECUTE | SYNCHRONIZE
        ));
    }

    #[test]
    fn a_synchronize_less_file_is_refused_by_the_check() {
        // icacls (RX) grants read, execute and SYNCHRONIZE; (RD,X) leaves SYNCHRONIZE out
        let dir = tempfile::TempDir::new().unwrap();
        let file = file_with_rights(dir.path(), &["/grant:r", "*S-1-1-0:(RD,X)"]);
        let scm = Scm::new(None, "l64test-unit-bin");
        assert!(scm.check_binary(&file, None).is_err());
    }

    #[test]
    fn conditional_denies_count_and_object_denies_cannot_be_evaluated() {
        assert_eq!(ace_kind(ACCESS_ALLOWED_ACE_TYPE), AceKind::Allow);
        assert_eq!(ace_kind(ACCESS_DENIED_ACE_TYPE), AceKind::Deny);
        assert_eq!(ace_kind(ACCESS_DENIED_CALLBACK_ACE_TYPE), AceKind::Deny);
        assert_eq!(
            ace_kind(ACCESS_DENIED_OBJECT_ACE_TYPE),
            AceKind::Unevaluable
        );
        assert_eq!(
            ace_kind(ACCESS_DENIED_CALLBACK_OBJECT_ACE_TYPE),
            AceKind::Unevaluable
        );
        // allow-callback (9) and allow-object (5) grant nothing that is certain
        assert_eq!(ace_kind(9), AceKind::Ignored);
        assert_eq!(ace_kind(5), AceKind::Ignored);
    }

    #[test]
    fn failure_actions_name_their_types_and_the_disabled_start_is_named() {
        let f = FailureActions {
            reset_secs: 7200,
            actions: vec![
                (SC_ACTION_NONE, 0),
                (SC_ACTION_REBOOT, 60_000),
                (SC_ACTION_RUN_COMMAND, 0),
            ],
        };
        assert_eq!(
            f.text(),
            "none after 0 s, reboot after 60 s, run command after 0 s (the count resets after 2 h)"
        );
        assert_eq!(start_name(SERVICE_DISABLED), "disabled");
    }
}
