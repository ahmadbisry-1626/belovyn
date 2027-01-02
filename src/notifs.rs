use crate::{banners, media, prefs, shelf::load_icon_sized};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock,
        mpsc::{self, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Foundation::Size,
    UI::Notifications::{
        KnownNotificationBindings, Management::*, NotificationKinds, UserNotification,
    },
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::{
            Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
            WinRT::{RO_INIT_MULTITHREADED, RoInitialize},
        },
        UI::WindowsAndMessaging::{PostMessageW, WM_APP},
    },
    core::Result,
};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

pub const WM_NOTIF: u32 = WM_APP + 3;
const KEEP: usize = 50;

#[derive(Clone)]
pub struct Item {
    pub id: u32,
    pub app_id: String,
    pub app: String,
    pub title: String,
    pub body: String,
    pub icon: Option<Arc<Vec<u8>>>,
    pub time: i64, // unix seconds, 0 = unknown
}

pub struct State {
    pub items: Vec<Item>, // newest first
    pub unread: bool,
    pub scroll: usize,
    alert: Option<(Item, Instant)>,
}

impl State {
    // The notification shown in the notch, with the time it has left
    pub fn alert(&self) -> Option<(&Item, Duration)> {
        let (item, since) = self.alert.as_ref()?;
        // Belovyn's own alerts (id 0) stay longer, so a finished timer isn't missed
        let secs = if item.id == 0 {
            20
        } else {
            crate::prefs::read(|p| p.alert_secs)
        };
        let shown = Duration::from_secs(secs.into());
        Some((item, shown.checked_sub(since.elapsed())?))
    }
}

enum Command {
    Dismiss(u32),
    Clear,
}

static STATE: Mutex<State> = Mutex::new(State {
    items: Vec::new(),
    unread: false,
    scroll: 0,
    alert: None,
});
static SENDER: OnceLock<Sender<Command>> = OnceLock::new();

pub fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

// a readable name for a muted app
pub fn app_name(id: &str) -> String {
    if let Some(item) = state().items.iter().find(|i| i.app_id == id) {
        return item.app.clone();
    }
    let base = id.split('!').next().unwrap_or(id);
    let base = base
        .split('_')
        .next()
        .unwrap_or(base)
        .trim_end_matches(".exe");
    base.rsplit(['\\', '.']).next().unwrap_or(base).to_string()
}

// Belovyn's own alert (timer): shown in the notch, never listed
pub fn announce(title: &str, body: &str) {
    let item = Item {
        id: 0,
        app_id: String::new(),
        app: "Belovyn".into(),
        title: title.into(),
        body: body.into(),
        icon: None,
        time: 0,
    };
    state().alert = Some((item, Instant::now()));
}
// Closes Belovyn's own alert once it's been seen
pub fn acknowledge() -> bool {
    let mut state = state();
    let own = state.alert().is_some_and(|(item, _)| item.id == 0);
    if own {
        state.alert = None;
    }
    own
}

pub fn dismiss(id: u32) {
    state().items.retain(|i| i.id != id);
    if let Some(tx) = SENDER.get() {
        let _ = tx.send(Command::Dismiss(id));
    }
}

pub fn clear() {
    {
        let mut state = state();
        state.items.clear();
        state.alert = None;
        state.scroll = 0;
    }
    if let Some(tx) = SENDER.get() {
        let _ = tx.send(Command::Clear);
    }
}

fn allowed(listener: &UserNotificationListener) -> bool {
    let mut status = listener
        .GetAccessStatus()
        .unwrap_or(UserNotificationListenerAccessStatus::Unspecified);
    if status == UserNotificationListenerAccessStatus::Unspecified {
        if let Ok(answer) = listener.RequestAccessAsync().and_then(|op| op.get()) {
            status = answer;
        }
    }
    status == UserNotificationListenerAccessStatus::Allowed
}

type Icons = HashMap<String, Option<Arc<Vec<u8>>>>;

// Apps without a Start menu entry often list their icon here
fn registered_icon(app_id: &str) -> Option<String> {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(format!(r"Software\Classes\AppUserModelId\{app_id}"))
        .and_then(|key| key.get_value("IconUri"))
        .ok()
}

// Close to the size on screen, so drawing it barely has to rescale
const ICON_PX: usize = 48;

// The Windows shell icon as ICON_PX squared. It wants its own single-threaded COM.
fn shell_icon(path: String) -> Option<Vec<u8>> {
    let worker = thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // ask for a big one and shrink it ourselves, for smooth edges
        let icon = load_icon_sized(&path, 256).ok();
        CoUninitialize();
        icon
    });
    let mut icon = worker.join().ok()??;
    let (w, h) = (icon.width as usize, icon.height as usize);
    if w == 0 || h == 0 {
        return None;
    }

    // Direct2D wants premultiplied alpha, and some icons come without it
    if icon
        .pixels
        .chunks_exact(4)
        .any(|p| p[..3].iter().any(|&c| c > p[3]))
    {
        for p in icon.pixels.chunks_exact_mut(4) {
            let a = u32::from(p[3]);
            for c in &mut p[..3] {
                *c = (u32::from(*c) * a / 255) as u8;
            }
        }
    }

    // each new pixel is the average of the block it covers
    let mut pixels = Vec::with_capacity(ICON_PX * ICON_PX * 4);
    for y in 0..ICON_PX {
        let top = y * h / ICON_PX;
        let bottom = ((y + 1) * h / ICON_PX).max(top + 1);
        for x in 0..ICON_PX {
            let left = x * w / ICON_PX;
            let right = ((x + 1) * w / ICON_PX).max(left + 1);
            let mut sum = [0u32; 4];
            for row in top..bottom {
                for p in icon.pixels[(row * w + left) * 4..(row * w + right) * 4].chunks_exact(4) {
                    for (total, &c) in sum.iter_mut().zip(p) {
                        *total += u32::from(c);
                    }
                }
            }
            let count = ((bottom - top) * (right - left)) as u32;
            pixels.extend(sum.map(|total| (total / count) as u8));
        }
    }
    Some(pixels)
}

fn read(n: &UserNotification, icons: &mut Icons) -> Result<Item> {
    let info = n.AppInfo()?;
    let display = info.DisplayInfo()?;
    let app_id = info.AppUserModelId()?.to_string();
    let icon = icons
        .entry(app_id.clone())
        .or_insert_with(|| {
            // the Start menu icon, then the toast logo, then the registered icon file
            shell_icon(format!(r"shell:AppsFolder\{app_id}"))
                .or_else(|| {
                    let logo = display.GetLogo(Size {
                        Width: 48.0,
                        Height: 48.0,
                    });
                    let stream = logo.and_then(|l| l.OpenReadAsync()).and_then(|op| op.get());
                    stream.and_then(|s| media::decode_square(&s)).ok()
                })
                .or_else(|| shell_icon(registered_icon(&app_id)?))
                .map(Arc::new)
        })
        .clone();

    let binding = n
        .Notification()?
        .Visual()?
        .GetBinding(&KnownNotificationBindings::ToastGeneric()?)?;
    let mut texts = binding
        .GetTextElements()?
        .into_iter()
        .filter_map(|t| t.Text().ok())
        .map(|t| t.to_string());

    Ok(Item {
        id: n.Id()?,
        app_id,
        app: display.DisplayName()?.to_string(),
        title: texts.next().unwrap_or_default(),
        body: texts.collect::<Vec<_>>().join(" "),
        // Windows counts 100ns ticks from 1601
        time: n
            .CreationTime()
            .map_or(0, |t| t.UniversalTime / 10_000_000 - 11_644_473_600),
        icon,
    })
}

// Returns true when the list changed
fn scan(
    listener: &UserNotificationListener,
    seen: &mut HashSet<u32>,
    icons: &mut Icons,
    silent: bool,
) -> Result<bool> {
    let list = listener
        .GetNotificationsAsync(NotificationKinds::Toast)?
        .get()?;
    let mut present = HashSet::new();
    let mut fresh = Vec::new();
    for n in list {
        let id = n.Id()?;
        if seen.contains(&id) {
            present.insert(id);
        } else if let Ok(item) = read(&n, icons) {
            present.insert(id);
            fresh.push(item); // failed reads are retried next scan
        }
    }
    let changed = present != *seen;
    *seen = present;
    if !changed {
        return Ok(false);
    }

    // apps seen for the first time get their popup hidden too (outside the UI lock)
    let (hide, muted) = prefs::read(|p| (p.hide_popups, p.muted.clone()));
    if hide {
        for item in &fresh {
            let _ = banners::silence(&item.app_id);
        }
    }

    let mut state = state();
    state.items.retain(|i| seen.contains(&i.id));
    fresh.sort_by_key(|i| i.id);

    let loud = fresh.iter().rev().find(|i| !muted.contains(&i.app_id));
    if let Some(newest) = loud.filter(|_| !silent) {
        // Do not disturb: keep the unread dot, skip the popup on the island
        if crate::toggles::dnd() != Some(true) {
            state.alert = Some((newest.clone(), Instant::now()));
        }
        state.unread = true;
    }

    for item in fresh {
        state.items.insert(0, item);
    }
    state.items.truncate(KEEP);
    state.scroll = state.scroll.min(state.items.len().saturating_sub(1));
    Ok(true)
}

pub fn start(hwnd: HWND) {
    let (tx, rx) = mpsc::channel();
    let _ = SENDER.set(tx);
    let window = hwnd.0 as isize;

    thread::spawn(move || {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let Ok(listener) = UserNotificationListener::Current() else {
            return;
        };
        let (mut seen, mut icons) = (HashSet::new(), Icons::new());
        let mut silent = true; // don't alert for what was already there

        loop {
            let mut wait = 30;
            if allowed(&listener) {
                wait = 2;
                if let Ok(changed) = scan(&listener, &mut seen, &mut icons, silent) {
                    silent = false;
                    if changed {
                        unsafe {
                            let hwnd = HWND(window as *mut _);
                            let _ = PostMessageW(Some(hwnd), WM_NOTIF, WPARAM(0), LPARAM(0));
                        }
                    }
                }
            }
            // Windows has no change event for unpackaged apps, so check on a timer
            match rx.recv_timeout(Duration::from_secs(wait)) {
                Ok(Command::Dismiss(id)) => {
                    let _ = listener.RemoveNotification(id);
                }
                Ok(Command::Clear) => {
                    // remove each one, the bulk clear can leave them in Windows
                    for &id in &seen {
                        if let Err(e) = listener.RemoveNotification(id) {
                            eprintln!("could not remove notification {id}: {e:?}");
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
    });
}
