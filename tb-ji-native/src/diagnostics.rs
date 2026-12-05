//! Bounded local diagnostics for support exports.
//!
//! The in-memory ring keeps the most recent structured records only. Callers
//! pass stable [`Code`] values and optional durations; the module never records
//! user names, paths, speech lines, or free-form error text. Record times are
//! milliseconds since diagnostics were initialized.
//!
//! A startup that fails after [`init`] can leave one path-free record in
//! `<settings file>.diagnostics/startup-failure.json`. The next normal startup
//! loads it into the exported report, so failures remain reportable even though
//! the failing process has exited.

use std::{
    collections::VecDeque,
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, MutexGuard},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

const REPORT_FORMAT: u32 = 1;
const STARTUP_FAILURE_FORMAT: u32 = 1;
const EVENT_LIMIT: usize = 64;
const SETTINGS_DIAGNOSTICS_SUFFIX: &str = ".diagnostics";
const STARTUP_FAILURE_FILE: &str = "startup-failure.json";
const EXPORT_PREFIX: &str = "tb-ji-diagnostics-";

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Startup,
    Settings,
    Catalog,
    Decode,
    Asset,
    Window,
    Recycle,
    Ipc,
    Diagnostics,
}

/// Stable machine-readable reason codes. Keep the serialized names stable:
/// they are the only error vocabulary that reaches an exported report.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    StartupFailed,
    Arguments,
    Instance,
    SettingsPath,
    SettingsOpen,
    SettingsWrite,
    SettingsRestored,
    Migration,
    Rollback,
    CatalogOpen,
    CatalogInvalid,
    BuiltinActions,
    ImportedActions,
    MediaCleanup,
    AssetImport,
    DecoderStart,
    VideoOpen,
    VideoRead,
    AvatarLoad,
    BackgroundLoad,
    FontLoad,
    WindowCreate,
    WorkArea,
    RecycleRegister,
    TrayAdd,
    ActionIpcStart,
    DiagnosticsLoad,
    DiagnosticsExport,
}

impl Code {
    pub fn category(self) -> Category {
        use Code::*;
        match self {
            StartupFailed | Arguments | Instance => Category::Startup,
            SettingsPath | SettingsOpen | SettingsWrite | SettingsRestored | Migration
            | Rollback => Category::Settings,
            CatalogOpen | CatalogInvalid | BuiltinActions | ImportedActions => Category::Catalog,
            DecoderStart | VideoOpen | VideoRead | AvatarLoad | BackgroundLoad => Category::Decode,
            MediaCleanup | AssetImport | FontLoad => Category::Asset,
            WindowCreate | WorkArea | TrayAdd => Category::Window,
            RecycleRegister => Category::Recycle,
            ActionIpcStart => Category::Ipc,
            DiagnosticsLoad | DiagnosticsExport => Category::Diagnostics,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DecodeKind {
    Video,
    Avatar,
    Background,
    Preview,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DecodeState {
    #[default]
    Idle,
    Ready,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
struct DecodeStatus {
    state: DecodeState,
    succeeded: u64,
    failed: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_failure: Option<Code>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
struct DecodeReport {
    video: DecodeStatus,
    avatar: DecodeStatus,
    background: DecodeStatus,
    preview: DecodeStatus,
}

impl DecodeReport {
    fn slot(&mut self, kind: DecodeKind) -> &mut DecodeStatus {
        match kind {
            DecodeKind::Video => &mut self.video,
            DecodeKind::Avatar => &mut self.avatar,
            DecodeKind::Background => &mut self.background,
            DecodeKind::Preview => &mut self.preview,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Event {
    at_ms: u64,
    category: Category,
    code: Code,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct StartupFailure {
    format: u32,
    at_unix_ms: u64,
    app_version: String,
    windows_build: Option<u32>,
    category: Category,
    code: Code,
    elapsed_ms: u64,
}

struct State {
    started: Instant,
    directory: Option<PathBuf>,
    startup_ms: Option<u64>,
    previous_startup_failure: Option<StartupFailure>,
    events: VecDeque<Event>,
    decode: DecodeReport,
}

impl State {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            directory: None,
            startup_ms: None,
            previous_startup_failure: None,
            events: VecDeque::with_capacity(EVENT_LIMIT),
            decode: DecodeReport::default(),
        }
    }
}

fn shared() -> MutexGuard<'static, State> {
    static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(State::new()));
    STATE.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Points diagnostics at `<settings file>.diagnostics` and loads (once) the
/// startup failure left by the previous run. Call after the settings path is
/// resolved and before the rest of startup.
pub fn init(settings_path: &Path) -> PathBuf {
    let directory = diagnostics_directory(settings_path);
    let previous = take_startup_failure(&directory).or_else(|| {
        default_directory()
            .filter(|fallback| fallback != &directory)
            .and_then(|fallback| take_startup_failure(&fallback))
    });
    let mut state = shared();
    state.directory = Some(directory.clone());
    state.previous_startup_failure = previous;
    directory
}

/// Records how long the current startup took to reach the running state.
pub fn startup_completed(elapsed: Duration) {
    shared().startup_ms = Some(millis(elapsed));
}

pub(super) fn startup_pending() -> bool {
    shared().startup_ms.is_none()
}

/// Records a structured incident without a duration.
pub fn note(code: Code) {
    push(code, None);
}
/// Marks a decode operation as having produced a usable result.
pub fn decode_succeeded(kind: DecodeKind, elapsed: Duration) {
    let mut state = shared();
    let slot = state.decode.slot(kind);
    slot.state = DecodeState::Ready;
    slot.succeeded += 1;
    slot.last_ms = Some(millis(elapsed));
}

/// Marks a decode operation as failed and records the stable reason code.
pub fn decode_failed(kind: DecodeKind, code: Code, elapsed: Duration) {
    let mut state = shared();
    let slot = state.decode.slot(kind);
    slot.state = DecodeState::Failed;
    slot.failed += 1;
    slot.last_ms = Some(millis(elapsed));
    slot.last_failure = Some(code);
    push_into(&mut state, code, Some(millis(elapsed)));
}

/// Saves one narrow record for a startup that is about to fail. The next
/// [`init`] picks it up and includes it in the exported report.
///
/// Returns the written file path so the caller can mention it to the user.
pub fn persist_startup_failure(code: Code, elapsed: Duration) -> io::Result<PathBuf> {
    let directory = shared()
        .directory
        .clone()
        .or_else(default_directory)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "APPDATA is unavailable"))?;
    let failure = StartupFailure {
        format: STARTUP_FAILURE_FORMAT,
        at_unix_ms: unix_millis(),
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        windows_build: windows_build(),
        category: code.category(),
        code,
        elapsed_ms: millis(elapsed),
    };
    fs::create_dir_all(&directory)?;
    let path = directory.join(STARTUP_FAILURE_FILE);
    let mut bytes = serde_json::to_vec_pretty(&failure).map_err(io::Error::other)?;
    bytes.push(b'\n');
    fs::write(&path, bytes)?;
    Ok(path)
}

/// Writes a bounded structured report to `path`. The report contains no user
/// names, paths, speech lines, or free-form error text.
pub fn export(path: &Path) -> io::Result<()> {
    let report = report(&shared());
    let mut file = fs::File::create(path)?;
    serde_json::to_writer_pretty(&mut file, &report).map_err(io::Error::other)?;
    file.write_all(b"\n")?;
    file.sync_all()
}

/// Default file name for a save dialog.
pub fn suggested_file_name() -> String {
    format!("{EXPORT_PREFIX}{}.json", unix_seconds())
}

/// Fallback location used when diagnostics were never initialized (for
/// example when settings resolution itself failed).
pub fn default_directory() -> Option<PathBuf> {
    env::var_os("APPDATA").map(|root| {
        PathBuf::from(root)
            .join("com.tbji.desktop-pet.native")
            .join("diagnostics")
    })
}

fn diagnostics_directory(settings_path: &Path) -> PathBuf {
    let mut name = settings_path.file_name().unwrap_or_default().to_os_string();
    name.push(SETTINGS_DIAGNOSTICS_SUFFIX);
    settings_path.with_file_name(name)
}

fn take_startup_failure(directory: &Path) -> Option<StartupFailure> {
    let path = directory.join(STARTUP_FAILURE_FILE);
    let bytes = fs::read(path).ok()?;
    let failure: StartupFailure = serde_json::from_slice(&bytes).ok()?;
    (failure.format == STARTUP_FAILURE_FORMAT).then_some(failure)
}

fn push(code: Code, duration_ms: Option<u64>) {
    push_into(&mut shared(), code, duration_ms);
}

fn push_into(state: &mut State, code: Code, duration_ms: Option<u64>) {
    if state.events.len() == EVENT_LIMIT {
        state.events.pop_front();
    }
    state.events.push_back(Event {
        at_ms: millis(state.started.elapsed()),
        category: code.category(),
        code,
        duration_ms,
    });
}

fn report(state: &State) -> Report {
    Report {
        format: REPORT_FORMAT,
        app: App {
            name: env!("CARGO_PKG_NAME"),
            version: env!("CARGO_PKG_VERSION"),
            profile: if cfg!(debug_assertions) {
                "debug"
            } else {
                "release"
            },
        },
        runtime: Runtime {
            os: env::consts::OS,
            arch: env::consts::ARCH,
            windows_build: windows_build(),
        },
        generated_at_unix_ms: unix_millis(),
        session_ms: millis(state.started.elapsed()),
        startup_ms: state.startup_ms,
        previous_startup_failure: state.previous_startup_failure.clone(),
        decode: state.decode,
        events: state.events.iter().cloned().collect(),
    }
}

#[derive(Serialize)]
struct Report {
    format: u32,
    app: App,
    runtime: Runtime,
    generated_at_unix_ms: u64,
    session_ms: u64,
    startup_ms: Option<u64>,
    previous_startup_failure: Option<StartupFailure>,
    decode: DecodeReport,
    events: Vec<Event>,
}

#[derive(Serialize)]
struct App {
    name: &'static str,
    version: &'static str,
    profile: &'static str,
}

#[derive(Serialize)]
struct Runtime {
    os: &'static str,
    arch: &'static str,
    windows_build: Option<u32>,
}

fn millis(duration: Duration) -> u64 {
    duration.as_millis().min(u64::MAX as u128) as u64
}

fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, millis)
}

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

fn windows_build() -> Option<u32> {
    #[repr(C)]
    struct OsVersionInfoW {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        service_pack: [u16; 128],
    }

    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
    }

    let mut info = OsVersionInfoW {
        size: std::mem::size_of::<OsVersionInfoW>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform: 0,
        service_pack: [0; 128],
    };
    (unsafe { RtlGetVersion(&mut info) } >= 0).then_some(info.build)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_keeps_only_the_latest_events() {
        let mut state = State::new();
        for _ in 0..(EVENT_LIMIT + 3) {
            push_into(&mut state, Code::VideoRead, Some(7));
        }
        let report = report(&state);
        assert_eq!(report.events.len(), EVENT_LIMIT);
        assert_eq!(report.events[0].category, Category::Decode);
        assert_eq!(
            report.events.last().map(|event| event.code),
            Some(Code::VideoRead)
        );
    }
}
