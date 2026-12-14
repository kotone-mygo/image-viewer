//! `config.toml` / `state.toml` schema, XDG paths, atomic writes and logging
//! (spec §3.6, §2.7).

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

pub const CONFIG_VERSION: u32 = 1;
pub const STATE_VERSION: u32 = 1;
pub const MIN_WINDOW: (u32, u32) = (820, 520);
pub const DEFAULT_WINDOW: (u32, u32) = (1280, 800);
pub const MAX_RECENT: usize = 10;
pub const LOG_LIMIT: u64 = 2 * 1024 * 1024;

// ---------------------------------------------------------------- paths

#[derive(Clone, Debug)]
pub struct Paths {
    pub config_dir: PathBuf,
    pub state_dir: PathBuf,
    pub cache_dir: PathBuf,
    /// Directory dialogs open in and the default **Save As** target sits in.
    /// The Windows test build points it at `D:\temp`, the parent of its state
    /// root (ADR-0005), so it is not always the user's home directory.
    pub home: PathBuf,
}

impl Paths {
    pub fn test(root: &Path) -> Paths {
        Paths {
            config_dir: root.join("config/image-viewer"),
            state_dir: root.join("state/image-viewer"),
            cache_dir: root.join("cache/image-viewer"),
            home: root.to_path_buf(),
        }
    }

    pub fn config_path(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }

    pub fn state_path(&self) -> PathBuf {
        self.state_dir.join("state.toml")
    }

    pub fn log_dir(&self) -> PathBuf {
        self.state_dir.join("log")
    }

    pub fn latest_log(&self) -> PathBuf {
        self.log_dir().join("latest.log")
    }

    pub fn previous_log(&self) -> PathBuf {
        self.log_dir().join("previous.log")
    }

    pub fn thumbnail_dir(&self) -> PathBuf {
        self.cache_dir.join("thumbnails").join("v1")
    }
}

#[cfg(not(windows))]
impl Paths {
    pub fn from_env() -> Paths {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        let xdg = |name: &str, fallback: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| home.join(fallback))
        };
        Paths {
            config_dir: xdg("XDG_CONFIG_HOME", ".config").join("image-viewer"),
            state_dir: xdg("XDG_STATE_HOME", ".local/state").join("image-viewer"),
            cache_dir: xdg("XDG_CACHE_HOME", ".cache").join("image-viewer"),
            home,
        }
    }
}

/// The Windows test build keeps every file it writes under one visible root so
/// a test run leaves nothing in the real profile and can be deleted wholesale
/// (ADR-0005). Deliberately not a platform convention: this is a test build,
/// not a second supported platform.
#[cfg(windows)]
const WINDOWS_TEST_ROOT: &str = r"D:\temp\image-viewer";

#[cfg(windows)]
impl Paths {
    pub fn from_env() -> Paths {
        windows_test_paths(Path::new(WINDOWS_TEST_ROOT))
    }
}

/// Test-build layout: `config`, `state` and `cache` under one root, with the
/// root's parent as the directory dialogs open in (ADR-0005). Split out from
/// `from_env` so the layout stays checkable on any host.
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_test_paths(root: &Path) -> Paths {
    Paths {
        config_dir: root.join("config"),
        state_dir: root.join("state"),
        cache_dir: root.join("cache"),
        home: root.parent().unwrap_or(root).to_path_buf(),
    }
}

// ---------------------------------------------------------------- config

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Toolbar {
    #[default]
    Fixed,
    Compact,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ListPosition {
    #[default]
    Rail,
    Filmstrip,
    Drawer,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Density {
    S,
    #[default]
    M,
    L,
}

impl Density {
    pub fn px(self) -> f32 {
        match self {
            Density::S => 56.0,
            Density::M => 80.0,
            Density::L => 112.0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Presentation {
    #[default]
    Short,
    ShortFull,
    Full,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    pub toolbar: Toolbar,
    pub list: ListPosition,
    pub density: Density,
    pub presentation: Presentation,
    pub font_size: u32,
    pub show_list: bool,
    pub show_hidden: bool,
}

impl Default for UiConfig {
    fn default() -> UiConfig {
        UiConfig {
            toolbar: Toolbar::Fixed,
            list: ListPosition::Rail,
            density: Density::M,
            presentation: Presentation::Short,
            font_size: 14,
            show_list: true,
            show_hidden: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    pub ui: UiConfig,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            version: CONFIG_VERSION,
            ui: UiConfig::default(),
        }
    }
}

impl Config {
    pub fn normalized(mut self) -> Config {
        self.version = CONFIG_VERSION;
        if !matches!(self.ui.font_size, 12 | 14 | 16) {
            self.ui.font_size = 14;
        }
        self
    }
}

#[derive(Clone, Debug)]
pub enum LoadWarning {
    Corrupt { backup: PathBuf },
    Unreadable { path: PathBuf, kind: io::ErrorKind },
}

#[derive(Clone, Debug, Default)]
pub struct Loaded<T> {
    pub value: T,
    pub warning: Option<LoadWarning>,
    pub backed_up: bool,
}

pub fn load_config(path: &Path) -> Loaded<Config> {
    let mut loaded = load_toml::<Config>(path);
    loaded.value = loaded.value.normalized();
    loaded
}

pub fn load_state(path: &Path) -> Loaded<State> {
    load_toml(path)
}

fn load_toml<T>(path: &Path) -> Loaded<T>
where
    T: Default + for<'de> Deserialize<'de> + HasVersion,
{
    if !path.exists() {
        return Loaded {
            value: T::default(),
            warning: None,
            backed_up: false,
        };
    }
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => {
            return Loaded {
                value: T::default(),
                warning: Some(LoadWarning::Unreadable {
                    path: path.to_path_buf(),
                    kind: error.kind(),
                }),
                backed_up: false,
            };
        }
    };
    let version_ok = toml::from_str::<toml::Value>(&text)
        .ok()
        .and_then(|v| v.get("version").and_then(|v| v.as_integer()))
        .is_some_and(|v| v == i64::from(T::VERSION));
    let parsed: Result<T, _> = toml::from_str(&text);
    if version_ok {
        if let Ok(value) = parsed {
            return Loaded {
                value,
                warning: None,
                backed_up: false,
            };
        }
    }
    let backed_up = backup(path).is_ok();
    Loaded {
        value: T::default(),
        warning: Some(LoadWarning::Corrupt {
            backup: backup_name(path),
        }),
        backed_up,
    }
}

pub trait HasVersion {
    const VERSION: u32;
}

impl HasVersion for Config {
    const VERSION: u32 = CONFIG_VERSION;
}

fn backup(path: &Path) -> io::Result<()> {
    fs::copy(path, backup_name(path)).map(|_| ())
}

fn backup_name(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.bak", path.display()))
}

pub fn save_config(path: &Path, config: &Config) -> io::Result<()> {
    let text = toml::to_string_pretty(&config.clone().normalized())
        .map_err(|e| io::Error::other(e.to_string()))?;
    write_atomic(path, text.as_bytes())
}

// ---------------------------------------------------------------- state

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowState {
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

impl Default for WindowState {
    fn default() -> WindowState {
        WindowState {
            width: DEFAULT_WINDOW.0,
            height: DEFAULT_WINDOW.1,
            maximized: false,
        }
    }
}

impl WindowState {
    pub fn clamped(&self) -> WindowState {
        WindowState {
            width: self.width.max(MIN_WINDOW.0),
            height: self.height.max(MIN_WINDOW.1),
            maximized: self.maximized,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub version: u32,
    pub last_dir: Option<PathBuf>,
    pub recent_files: Vec<PathBuf>,
    pub window: WindowState,
}

impl Default for State {
    fn default() -> State {
        State {
            version: STATE_VERSION,
            last_dir: None,
            recent_files: Vec::new(),
            window: WindowState::default(),
        }
    }
}

impl HasVersion for State {
    const VERSION: u32 = STATE_VERSION;
}

impl State {
    /// Drop paths that no longer exist and enforce the 10-entry cap. Recent
    /// files are always stored as absolute paths (spec §3.6).
    pub fn pruned(mut self) -> State {
        self.version = STATE_VERSION;
        self.recent_files = self
            .recent_files
            .iter()
            .filter_map(|p| std::path::absolute(p).ok())
            .collect();
        let mut seen = std::collections::HashSet::new();
        self.recent_files.retain(|p| seen.insert(p.clone()));
        self.recent_files.retain(|p| p.is_file());
        self.recent_files.truncate(MAX_RECENT);
        self.last_dir = self.last_dir.and_then(|p| std::path::absolute(p).ok());
        self.window = self.window.clamped();
        self
    }

    pub fn remember(&mut self, path: &Path) {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        self.recent_files.retain(|p| p != &path);
        self.recent_files.insert(0, path);
        self.recent_files.truncate(MAX_RECENT);
    }

    pub fn recent_for_empty(&self) -> impl Iterator<Item = &PathBuf> {
        self.recent_files.iter().take(5)
    }
}

pub fn save_state(path: &Path, state: &State) -> io::Result<()> {
    let text = toml::to_string_pretty(state).map_err(|e| io::Error::other(e.to_string()))?;
    write_atomic(path, text.as_bytes())
}

// ---------------------------------------------------------------- io

pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(
        ".{}.{}.tmp",
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".to_owned()),
        std::process::id()
    ));
    let result = (|| {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Atomic write for cache artifacts (thumbnails). Unlike [`write_atomic`] it
/// does not fsync and gives every temp file a unique name, so two workers
/// writing the same key cannot steal each other's temp file (spec v1.2 §3.5).
pub fn write_atomic_unique(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(
        ".{}.{}.{}.tmp",
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".to_owned()),
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

// ---------------------------------------------------------------- logging

pub struct LogHandle;

#[derive(Clone)]
struct DualWriter {
    file: Option<Arc<Mutex<Option<fs::File>>>>,
    latest: Arc<PathBuf>,
    previous: Arc<PathBuf>,
}

impl Write for DualWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let _ = io::stderr().write_all(buf);
        if let Some(file) = &self.file {
            if let Ok(mut file) = file.lock() {
                let too_large = file
                    .as_ref()
                    .and_then(|f| f.metadata().ok())
                    .map(|m| m.len() + buf.len() as u64 > LOG_LIMIT)
                    .unwrap_or(false);
                if too_large {
                    *file = None;
                    let _ = fs::remove_file(&*self.previous);
                    let _ = fs::rename(&*self.latest, &*self.previous);
                    *file = fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&*self.latest)
                        .ok();
                }
                if let Some(file) = file.as_mut() {
                    let _ = file.write_all(buf);
                }
            }
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let _ = io::stderr().flush();
        if let Some(file) = &self.file {
            if let Ok(mut file) = file.lock() {
                if let Some(file) = file.as_mut() {
                    let _ = file.flush();
                }
            }
        }
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for DualWriter {
    type Writer = DualWriter;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// Rotate `latest.log` → `previous.log` at startup (spec §2.7).
pub fn init_logging(paths: &Paths) -> LogHandle {
    let _ = fs::create_dir_all(paths.log_dir());
    let latest = paths.latest_log();
    let previous = paths.previous_log();
    if latest.exists() {
        let _ = fs::remove_file(&previous);
        let _ = fs::rename(&latest, &previous);
    }
    let file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&latest)
        .ok();
    let writer = DualWriter {
        file: file.map(|f| Arc::new(Mutex::new(Some(f)))),
        latest: Arc::new(latest.clone()),
        previous: Arc::new(previous.clone()),
    };
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(writer)
        .with_target(false)
        .try_init();
    install_panic_hook();
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        session = std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "unknown".into()),
        log = %latest.display(),
        "image-viewer starting"
    );
    LogHandle
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".to_owned());
        tracing::error!(
            location = %info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default(),
            "panic: {payload}"
        );
        if std::env::var_os("RUST_BACKTRACE").is_some() {
            tracing::error!("backtrace: {}", std::backtrace::Backtrace::force_capture());
        }
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_atomic_write_replaces_and_leaves_no_temp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache/thumb.webp");
        write_atomic_unique(&path, b"one").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"one");
        write_atomic_unique(&path, b"two").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"two");
        let leftovers = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .count();
        assert_eq!(leftovers, 0);
    }

    #[test]
    fn concurrent_writes_to_the_same_key_both_succeed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("same.webp");
        let one = path.clone();
        let two = path.clone();
        let first = std::thread::spawn(move || write_atomic_unique(&one, b"one"));
        let second = std::thread::spawn(move || write_atomic_unique(&two, b"two"));
        assert!(first.join().unwrap().is_ok());
        assert!(second.join().unwrap().is_ok());
        let body = fs::read(&path).unwrap();
        assert!(body == b"one" || body == b"two");
    }

    #[test]
    fn windows_test_build_keeps_state_under_one_root() {
        let root = Path::new("/scratch/image-viewer");
        let paths = windows_test_paths(root);
        assert_eq!(paths.config_dir.parent(), Some(root));
        assert_eq!(paths.state_dir.parent(), Some(root));
        assert_eq!(paths.cache_dir.parent(), Some(root));
        assert_eq!(paths.config_dir.file_name().unwrap(), "config");
        assert_eq!(paths.state_dir.file_name().unwrap(), "state");
        assert_eq!(paths.cache_dir.file_name().unwrap(), "cache");
        assert_eq!(
            paths.home,
            root.parent().unwrap(),
            "dialogs open above the state root"
        );
    }

    #[test]
    fn config_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::test(dir.path());
        let mut config = Config::default();
        config.ui.toolbar = Toolbar::Compact;
        config.ui.list = ListPosition::Drawer;
        config.ui.density = Density::L;
        config.ui.presentation = Presentation::Full;
        config.ui.font_size = 16;
        config.ui.show_hidden = true;
        save_config(&paths.config_path(), &config).unwrap();
        let loaded = load_config(&paths.config_path());
        assert_eq!(loaded.value, config);
        assert!(loaded.warning.is_none());
        let text = fs::read_to_string(paths.config_path()).unwrap();
        assert!(text.contains("toolbar = \"compact\""));
        assert!(text.contains("font_size = 16"));
    }

    #[test]
    fn missing_config_uses_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let loaded = load_config(&Paths::test(dir.path()).config_path());
        assert_eq!(loaded.value, Config::default());
        assert!(!loaded.backed_up);
    }

    #[test]
    fn wrong_version_backs_up_and_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::test(dir.path());
        fs::create_dir_all(&paths.config_dir).unwrap();
        fs::write(paths.config_path(), "version = 9\n[ui]\nfont_size = 16\n").unwrap();
        let loaded = load_config(&paths.config_path());
        assert_eq!(loaded.value, Config::default());
        assert!(loaded.backed_up);
        assert!(PathBuf::from(format!("{}.bak", paths.config_path().display())).exists());
        assert!(paths.config_path().exists(), "original is not overwritten");
    }

    #[test]
    fn corrupt_state_backs_up_silently() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::test(dir.path());
        fs::create_dir_all(&paths.state_dir).unwrap();
        fs::write(paths.state_path(), "not toml [[[").unwrap();
        let loaded = load_state(&paths.state_path());
        assert_eq!(loaded.value, State::default());
        assert!(loaded.warning.is_some());
        assert!(loaded.backed_up);
    }

    #[test]
    fn state_recent_is_deduped_and_capped() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = State::default();
        for i in 0..12 {
            let path = dir.path().join(format!("{i}.png"));
            fs::write(&path, b"").unwrap();
            state.remember(&path);
        }
        assert_eq!(state.recent_files.len(), MAX_RECENT);
        assert!(state.recent_files[0].ends_with("11.png"));
        state.remember(&dir.path().join("12.png"));
        assert_eq!(state.recent_files.len(), MAX_RECENT);
        // A path that does not exist is pruned on load.
        state.recent_files.insert(0, dir.path().join("gone.png"));
        let pruned = state.clone().pruned();
        assert!(!pruned.recent_files.iter().any(|p| p.ends_with("gone.png")));
    }

    #[test]
    fn presentation_roundtrips_snake_case() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::test(dir.path());
        let mut config = Config::default();
        config.ui.presentation = Presentation::ShortFull;
        save_config(&paths.config_path(), &config).unwrap();
        let text = fs::read_to_string(paths.config_path()).unwrap();
        assert!(text.contains("presentation = \"short_full\""), "{text}");
        assert_eq!(load_config(&paths.config_path()).value, config);
        config.ui.presentation = Presentation::Full;
        save_config(&paths.config_path(), &config).unwrap();
        assert_eq!(load_config(&paths.config_path()).value, config);
    }

    #[test]
    fn log_rotates_at_startup_and_at_two_megabytes() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::test(dir.path());
        fs::create_dir_all(paths.log_dir()).unwrap();
        fs::write(paths.latest_log(), vec![b'x'; 3 * 1024 * 1024]).unwrap();
        let _handle = init_logging(&paths);
        assert!(paths.previous_log().exists(), "startup rotation");
        assert!(paths.latest_log().exists());
        assert!(fs::metadata(paths.previous_log()).unwrap().len() >= 3 * 1024 * 1024);

        let big = "y".repeat(1_500_000);
        tracing::info!("{big}");
        tracing::info!("{big}");
        // The second line pushes latest.log past 2 MB, so it rotates again.
        assert!(fs::metadata(paths.previous_log()).unwrap().len() >= 1_000_000);
    }

    #[test]
    fn window_is_clamped() {
        let state = State {
            window: WindowState {
                width: 100,
                height: 100,
                maximized: true,
            },
            ..State::default()
        }
        .pruned();
        assert_eq!((state.window.width, state.window.height), MIN_WINDOW);
        assert!(state.window.maximized);
    }

    #[test]
    fn atomic_write_leaves_no_tmp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.toml");
        write_atomic(&path, b"hello").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"hello");
        let leftovers: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn invalid_font_size_falls_back() {
        let config = Config {
            ui: UiConfig {
                font_size: 13,
                ..UiConfig::default()
            },
            ..Config::default()
        }
        .normalized();
        assert_eq!(config.ui.font_size, 14);
    }
}

// ---------------------------------------------------------------- thumbnail cache

/// `blake3(path + mtime + size + schema + px)` (spec §3.5).
pub fn thumbnail_digest(key: &crate::core::ThumbKey) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    let path = key.path.as_os_str().as_encoded_bytes();
    hasher.update(&(path.len() as u64).to_le_bytes());
    hasher.update(path);
    let mtime = key
        .mtime
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    hasher.update(&(mtime as u64).to_le_bytes());
    hasher.update(&(mtime >> 64).to_le_bytes());
    hasher.update(&key.size.to_le_bytes());
    hasher.update(&key.schema.to_le_bytes());
    hasher.update(&key.px.to_le_bytes());
    *hasher.finalize().as_bytes()
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

pub fn thumbnail_path(paths: &Paths, key: &crate::core::ThumbKey) -> PathBuf {
    let digest = thumbnail_digest(key);
    paths
        .thumbnail_dir()
        .join(format!("{:02x}", digest[0]))
        .join(format!("{:02x}", digest[1]))
        .join(format!("{}.webp", hex(&digest)))
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    use crate::core::ThumbKey;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn thumbnail_key_changes_with_every_input() {
        let base = ThumbKey {
            path: PathBuf::from("/tmp/a.png"),
            px: 256,
            mtime: UNIX_EPOCH + Duration::from_secs(1),
            size: 10,
            schema: 1,
        };
        let digest = thumbnail_digest(&base);
        for mutate in [
            |k: &mut ThumbKey| k.path = PathBuf::from("/tmp/b.png"),
            |k: &mut ThumbKey| k.px = 128,
            |k: &mut ThumbKey| k.mtime = UNIX_EPOCH + Duration::from_secs(2),
            |k: &mut ThumbKey| k.size = 11,
            |k: &mut ThumbKey| k.schema = 2,
        ] {
            let mut other = base.clone();
            mutate(&mut other);
            assert_ne!(digest, thumbnail_digest(&other));
        }
    }

    #[test]
    fn cache_path_uses_two_hex_levels_and_webp() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::test(dir.path());
        let key = ThumbKey {
            path: PathBuf::from("/tmp/a.png"),
            px: 256,
            mtime: UNIX_EPOCH,
            size: 10,
            schema: 1,
        };
        let path = thumbnail_path(&paths, &key);
        let digest = thumbnail_digest(&key);
        assert_eq!(
            path.parent()
                .unwrap()
                .parent()
                .unwrap()
                .file_name()
                .unwrap(),
            format!("{:02x}", digest[0]).as_str()
        );
        assert!(path.to_string_lossy().ends_with(".webp"));
        assert!(path.to_string_lossy().contains("thumbnails/v1/"));
    }
}
