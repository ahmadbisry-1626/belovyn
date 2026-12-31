use crate::{calendar::to_days, media};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Instant,
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HWND},
        System::{
            SystemInformation::{GetLocalTime, GetTickCount},
            Threading::{
                OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
        },
        UI::{
            Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
            WindowsAndMessaging::{
                GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId, SetTimer,
            },
        },
    },
    core::PWSTR,
};

pub const TIMER: usize = 12;
const EVERY_MS: u32 = 5_000;
const IDLE_MS: u32 = 180_000;
const KEEP_DAYS: i64 = 400;

struct Log {
    seconds: BTreeMap<(i64, String), u32>, // (day, app)
    last: Instant,
    unsaved: u32,
}

// A Mutex, because closing the console saves from another thread
static LOG: Mutex<Option<Log>> = Mutex::new(None);

static PATHS: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new()); // app -> exe
static DIR_READY: AtomicBool = AtomicBool::new(false);
static REVISION: AtomicU64 = AtomicU64::new(0);

pub fn revision() -> u64 {
    REVISION.load(Ordering::Relaxed)
}

fn ensure_dir(path: &Path) {
    if DIR_READY.load(Ordering::Relaxed) {
        return;
    }
    if let Some(folder) = path.parent() {
        if std::fs::create_dir_all(folder).is_ok() {
            DIR_READY.store(true, Ordering::Relaxed);
        }
    }
}

fn paths() -> MutexGuard<'static, BTreeMap<String, String>> {
    PATHS.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn path_of(app: &str) -> Option<String> {
    paths().get(app).cloned()
}

// Written only when a new app shows up or one moves
fn remember(app: &str, exe: &str) {
    let text = {
        let mut known = paths();
        if known.get(app).is_some_and(|old| old == exe) {
            return;
        }
        known.insert(app.to_string(), exe.to_string());
        known
            .iter()
            .map(|(a, p)| format!("{a}\t{p}\n"))
            .collect::<String>()
    };
    if let Some(path) = file() {
        ensure_dir(&path);
        let _ = std::fs::write(path.with_file_name("screentime_apps.tsv"), text);
    }
}

fn log() -> MutexGuard<'static, Option<Log>> {
    LOG.lock().unwrap_or_else(|e| e.into_inner())
}

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"Belovyn\screentime.tsv"))
}

fn today() -> i64 {
    let now = unsafe { GetLocalTime() };
    to_days(now.wYear.into(), now.wMonth.into(), now.wDay.into())
}

pub fn start(hwnd: HWND) {
    if let Some(text) =
        file().and_then(|p| std::fs::read_to_string(p.with_file_name("screentime_apps.tsv")).ok())
    {
        paths().extend(
            text.lines()
                .filter_map(|l| l.split_once('\t'))
                .map(|(a, p)| (a.to_string(), p.to_string())),
        );
    }
    let oldest = today() - KEEP_DAYS;
    let text = file()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default();
    let seconds = text
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let day: i64 = parts.next()?.parse().ok()?;
            let app = parts.next()?.to_string();
            let spent: u32 = parts.next()?.parse().ok()?;
            (day >= oldest).then_some(((day, app), spent))
        })
        .collect();
    *log() = Some(Log {
        seconds,
        last: Instant::now(),
        unsaved: 0,
    });
    unsafe { SetTimer(Some(hwnd), TIMER, EVERY_MS, None) };
}

fn away() -> bool {
    let mut input = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    let idle = unsafe {
        GetLastInputInfo(&mut input).as_bool()
            && GetTickCount().wrapping_sub(input.dwTime) > IDLE_MS
    };
    // watching a video counts even without touching anything
    idle && !media::now().as_ref().is_some_and(|t| t.playing)
}

fn active_app() -> Option<String> {
    unsafe {
        let window = GetForegroundWindow();
        let mut id = 0;
        GetWindowThreadProcessId(window, Some(&mut id));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let mut path = [0u16; 520];
        let mut len = path.len() as u32;
        let found = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        found.ok()?;

        let path = String::from_utf16_lossy(&path[..len as usize]);
        let name = path.rsplit('\\').next()?.trim_end_matches(".exe");
        match name {
            // system popups, not something you "use"
            "LockApp"
            | "OpenWith"
            | "ShellExperienceHost"
            | "SearchHost"
            | "StartMenuExperienceHost" => None,
            // Store apps hide behind one host, so use the window title
            "ApplicationFrameHost" => {
                let mut title = [0u16; 128];
                let n = GetWindowTextW(window, &mut title).max(0) as usize;
                (n > 0).then(|| String::from_utf16_lossy(&title[..n]))
            }
            _ => {
                remember(name, &path);
                Some(name.to_string())
            }
        }
    }
}

pub fn sample() {
    let app = if away() { None } else { active_app() };
    let day = today();
    let due = {
        let mut guard = log();
        let Some(log) = guard.as_mut() else { return };
        // capped, so sleep or hibernate never counts as usage
        let passed = log.last.elapsed().as_secs_f32().round().min(10.0) as u32;
        log.last = Instant::now();
        if let Some(app) = app {
            let key = if app.contains('\t') {
                app.replace('\t', " ")
            } else {
                app
            };
            *log.seconds.entry((day, key)).or_default() += passed;
            log.unsaved += 1;
            REVISION.fetch_add(1, Ordering::Relaxed);
        }
        log.unsaved >= 12
    };
    if due {
        save();
    }
}

pub fn save() {
    let (text, path, snapshot_unsaved) = {
        let guard = log();
        let (Some(log), Some(path)) = (guard.as_ref(), file()) else {
            return;
        };
        let text: String = log
            .seconds
            .iter()
            .map(|((day, app), spent)| format!("{day}\t{app}\t{spent}\n"))
            .collect();
        (text, path, log.unsaved)
    };
    ensure_dir(&path);
    // write aside then swap, so a crash can't leave half a file
    let temp = path.with_extension("tmp");
    if std::fs::write(&temp, text).is_ok() && std::fs::rename(&temp, &path).is_ok() {
        if let Some(log) = log().as_mut() {
            log.unsaved = log.unsaved.saturating_sub(snapshot_unsaved);
        }
    }
}

// Total seconds between two days without allocating or sorting
pub fn total(from: i64, to: i64) -> u32 {
    let guard = log();
    let Some(log) = guard.as_ref() else {
        return 0;
    };
    log.seconds
        .range((from, String::new())..(to + 1, String::new()))
        .map(|(_, spent)| *spent)
        .sum()
}

// Seconds per app between two days, biggest first
pub fn per_app(from: i64, to: i64) -> Vec<(String, u32)> {
    let mut list: Vec<(String, u32)> = {
        let guard = log();
        let Some(log) = guard.as_ref() else {
            return Vec::new();
        };
        let mut sums = BTreeMap::<&str, u32>::new();
        for ((_, app), spent) in log
            .seconds
            .range((from, String::new())..(to + 1, String::new()))
        {
            *sums.entry(app.as_str()).or_default() += spent;
        }
        sums.into_iter()
            .map(|(app, spent)| (app.to_string(), spent))
            .collect()
    };
    list.sort_by_key(|(_, spent)| std::cmp::Reverse(*spent));
    list
}

// Total seconds of each day, starting at `from`
pub fn per_day(from: i64, out: &mut [u32]) {
    if let Some(log) = log().as_ref() {
        let end = from + out.len() as i64;
        for ((day, _), spent) in log
            .seconds
            .range((from, String::new())..(end, String::new()))
        {
            out[(day - from) as usize] += spent;
        }
    }
}
