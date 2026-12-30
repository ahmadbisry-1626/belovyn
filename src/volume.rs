// Volume of the app that owns the current media, or the master volume if it has no audio session
use std::{
    cell::RefCell,
    ptr::null,
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE},
        Media::Audio::{
            AudioSessionStateActive, Endpoints::IAudioEndpointVolume, IAudioSessionControl2,
            IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume,
            MMDeviceEnumerator, eConsole, eRender,
        },
        Storage::Packaging::Appx::GetApplicationUserModelId,
        System::{
            Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx},
            Threading::{
                OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
        },
    },
    core::{Interface, PWSTR},
};

const READ_EVERY: Duration = Duration::from_millis(500);
const FIND_EVERY: Duration = Duration::from_secs(2); // picks up new sessions and device switches

static APP: Mutex<String> = Mutex::new(String::new());
static APP_CHANGES: AtomicU32 = AtomicU32::new(0);

// Called by the media thread. Kept apart from media::now(), which is locked while drawing
pub fn follow(app_id: String) {
    let mut app = APP.lock().unwrap_or_else(|e| e.into_inner());
    if *app != app_id {
        *app = app_id;
        APP_CHANGES.fetch_add(1, Ordering::Release);
    }
}

enum Target {
    App(Vec<ISimpleAudioVolume>), // never empty, the playing session first
    Master(IAudioEndpointVolume),
}

struct Cache {
    target: Option<Target>,
    changes: u32,
    found_at: Instant,
    read_at: Instant,
    level: f32,
    muted: bool,
}

thread_local! {
    static CACHE: RefCell<Option<Cache>> = const { RefCell::new(None) };
}

fn device() -> Option<IMMDevice> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); // no-op after the first
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()
    }
}

// Store apps report their real ID, desktop apps are matched by exe name
fn owns(process: HANDLE, app_id: &str, exe: &str) -> bool {
    let mut buffer = [0_u16; 520];
    let mut len = buffer.len() as u32;
    unsafe {
        let text = PWSTR(buffer.as_mut_ptr());
        if GetApplicationUserModelId(process, &mut len, Some(text)) == ERROR_SUCCESS {
            let id = String::from_utf16_lossy(&buffer[..len.saturating_sub(1) as usize]);
            if id.eq_ignore_ascii_case(app_id) {
                return true;
            }
        }
        len = buffer.len() as u32;
        let text = PWSTR(buffer.as_mut_ptr());
        if QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, text, &mut len).is_err() {
            return false;
        }
    }
    let path = String::from_utf16_lossy(&buffer[..len as usize]).to_ascii_lowercase();
    let name = path.rsplit('\\').next().unwrap_or_default();
    name.strip_suffix(".exe") == Some(exe)
}

// "Spotify.exe", "Chrome" and "MSEdge" become the exe name without extension
fn exe_name(app_id: &str) -> String {
    // Firefox uses a hash of its install path as the ID
    if app_id.len() == 16 && app_id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return "firefox".into();
    }
    let id = app_id.to_ascii_lowercase();
    let name = id.rsplit('\\').next().unwrap_or_default();
    name.strip_suffix(".exe").unwrap_or(name).into()
}

fn sessions(device: &IMMDevice, app_id: &str) -> windows::core::Result<Vec<ISimpleAudioVolume>> {
    let exe = exe_name(app_id);
    let mut found = Vec::new();
    unsafe {
        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
        let list = manager.GetSessionEnumerator()?;
        for i in 0..list.GetCount()? {
            let Ok(control) = list
                .GetSession(i)
                .and_then(|s| s.cast::<IAudioSessionControl2>())
            else {
                continue;
            };
            let pid = control.GetProcessId().unwrap_or(0);
            if pid == 0 {
                continue; // system sounds
            }
            let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                continue;
            };
            let matches = owns(process, app_id, &exe);
            let _ = CloseHandle(process);
            if matches {
                let volume = control.cast::<ISimpleAudioVolume>()?;
                if control.GetState() == Ok(AudioSessionStateActive) {
                    found.insert(0, volume);
                } else {
                    found.push(volume);
                }
            }
        }
    }
    Ok(found)
}

fn find() -> Option<Target> {
    let device = device()?;
    let app_id = APP.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if !app_id.is_empty() {
        if let Ok(found) = sessions(&device, &app_id) {
            if !found.is_empty() {
                return Some(Target::App(found));
            }
        }
    }
    unsafe { device.Activate(CLSCTX_ALL, None).ok().map(Target::Master) }
}

fn read(target: &Target) -> windows::core::Result<(f32, bool)> {
    unsafe {
        match target {
            Target::App(list) => Ok((list[0].GetMasterVolume()?, list[0].GetMute()?.as_bool())),
            Target::Master(e) => Ok((e.GetMasterVolumeLevelScalar()?, e.GetMute()?.as_bool())),
        }
    }
}

// Finds the target and reads it only when the cached values are stale
fn with_cache<T>(f: impl FnOnce(&mut Cache) -> T) -> T {
    CACHE.with_borrow_mut(|slot| {
        let changes = APP_CHANGES.load(Ordering::Acquire);
        let stale = slot
            .as_ref()
            .is_none_or(|c| c.changes != changes || c.found_at.elapsed() >= FIND_EVERY);
        if stale {
            let now = Instant::now();
            let target = find();
            let (level, muted) = target
                .as_ref()
                .and_then(|t| read(t).ok())
                .unwrap_or((0.0, false));
            *slot = Some(Cache {
                target,
                changes,
                found_at: now,
                read_at: now,
                level,
                muted,
            });
        }
        let cache = slot.as_mut().expect("filled above");
        if cache.read_at.elapsed() >= READ_EVERY {
            if let Some(Ok((level, muted))) = cache.target.as_ref().map(read) {
                (cache.level, cache.muted) = (level, muted);
            }
            cache.read_at = Instant::now();
        }
        f(cache)
    })
}

pub fn get() -> (f32, bool) {
    with_cache(|c| (c.level, c.muted))
}

fn write(cache: &mut Cache, level: Option<f32>, muted: bool) {
    unsafe {
        match &cache.target {
            Some(Target::App(list)) => {
                for app in list {
                    if let Some(level) = level {
                        let _ = app.SetMasterVolume(level, null());
                    }
                    let _ = app.SetMute(muted, null());
                }
            }
            Some(Target::Master(e)) => {
                if let Some(level) = level {
                    let _ = e.SetMasterVolumeLevelScalar(level, null());
                }
                let _ = e.SetMute(muted, null());
            }
            None => return,
        }
    }
    cache.level = level.unwrap_or(cache.level);
    cache.muted = muted;
    cache.read_at = Instant::now();
}

pub fn set(level: f32) {
    with_cache(|c| write(c, Some(level.clamp(0.0, 1.0)), false));
}

pub fn toggle_mute() {
    with_cache(|c| write(c, None, !c.muted));
}

// One notch of the mouse wheel
pub fn step(down: bool) {
    set(get().0 + if down { -0.04 } else { 0.04 });
}
