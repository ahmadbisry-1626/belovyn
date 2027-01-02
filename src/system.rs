// Everything that ties the island to Windows: visibility, blink, hover, screens, autostart
use crate::prefs;
use std::cell::Cell;
use std::time::Instant;
use windows::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::Threading::GetCurrentProcessId,
    System::{Power::*, SystemServices::GUID_CONSOLE_DISPLAY_STATE},
    UI::{Shell::*, WindowsAndMessaging::*},
};
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_SET_VALUE},
};

pub const HOVER: usize = 8; // timer id
pub const LOOK: usize = 9; // timer id
// (wait after this move, where the eyes go), one 9 second loop like the old CSS
const GLANCES: [(u32, f32); 4] = [(1620, -2.0), (1980, 0.0), (1620, 2.0), (3780, 0.0)];
pub const WM_APPBAR: u32 = WM_APP + 23;
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

thread_local! {
    static HIDDEN: Cell<bool> = const { Cell::new(false) }; // by the user
    static FULLSCREEN: Cell<bool> = const { Cell::new(false) };
    static WAITING: Cell<bool> = const { Cell::new(false) }; // hover delay running
    static GLANCE: Cell<usize> = const { Cell::new(0) };
    static SCREEN_OFF: Cell<bool> = const { Cell::new(false) };
    static LEFT_FULL: Cell<Option<Instant>> = const { Cell::new(None) };
}

pub fn screen_off() -> bool {
    SCREEN_OFF.get()
}

// Asks Windows to tell us when the display turns off or on
pub fn watch_display(hwnd: HWND) {
    unsafe {
        let _ = RegisterPowerSettingNotification(
            HANDLE(hwnd.0),
            &GUID_CONSOLE_DISPLAY_STATE,
            DEVICE_NOTIFY_WINDOW_HANDLE,
        );
    }
}

// True when the display is on, so the island should redraw
pub fn display_event(wp: WPARAM, lp: LPARAM) -> bool {
    if wp.0 as u32 != PBT_POWERSETTINGCHANGE {
        return false;
    }
    let setting = unsafe { &*(lp.0 as *const POWERBROADCAST_SETTING) };
    if setting.PowerSetting != GUID_CONSOLE_DISPLAY_STATE {
        return false;
    }
    // 0 = off, 1 = on, 2 = dimmed
    SCREEN_OFF.set(setting.Data[0] == 0);
    !SCREEN_OFF.get()
}

// Shows or hides the island, and runs the blink timer only while it's visible
pub fn apply(hwnd: HWND) {
    let (eyes, hide_fullscreen) = prefs::read(|p| (p.eyes, p.fullscreen_hide));
    let show = !HIDDEN.get() && !(FULLSCREEN.get() && hide_fullscreen);
    unsafe {
        let _ = ShowWindow(hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
        if show && eyes < 2 {
            let every = if eyes == 0 { 4000 } else { 8000 };
            SetTimer(Some(hwnd), crate::BLINK, every, None);
        } else {
            let _ = KillTimer(Some(hwnd), crate::BLINK);
        }
        // only lively eyes look around
        if show && eyes == 0 {
            GLANCE.set(0);
            SetTimer(Some(hwnd), LOOK, 1800, None);
            SetTimer(Some(hwnd), crate::eyes::TIMER, 40, None);
        } else {
            let _ = KillTimer(Some(hwnd), LOOK);
            let _ = KillTimer(Some(hwnd), crate::eyes::TIMER);
        }
    }
}

pub fn toggle(hwnd: HWND) {
    HIDDEN.set(!HIDDEN.get());
    apply(hwnd);
}

// True if the island should open now, false while the hover delay runs
pub fn hover(hwnd: HWND, already_open: bool) -> bool {
    let delay = prefs::read(|p| p.hover_ms);
    if delay == 0 || already_open {
        return true;
    }
    if !WAITING.replace(true) {
        unsafe { SetTimer(Some(hwnd), HOVER, delay, None) };
    }
    false
}

pub fn stop_hover(hwnd: HWND) {
    WAITING.set(false);
    unsafe {
        let _ = KillTimer(Some(hwnd), HOVER);
    }
}

// Books the next glance and returns where the eyes go now
pub fn glance(hwnd: HWND) -> f32 {
    let step = GLANCE.get();
    GLANCE.set((step + 1) % GLANCES.len());
    let (wait, to) = GLANCES[step];
    unsafe { SetTimer(Some(hwnd), LOOK, wait, None) };
    to
}

fn appbar(hwnd: HWND) -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uCallbackMessage: WM_APPBAR,
        ..Default::default()
    }
}

// An app bar that reserves no space: we only want Windows' fullscreen notice
pub fn watch_fullscreen(hwnd: HWND) {
    unsafe { SHAppBarMessage(ABM_NEW, &mut appbar(hwnd)) };
}

pub fn unwatch_fullscreen(hwnd: HWND) {
    unsafe { SHAppBarMessage(ABM_REMOVE, &mut appbar(hwnd)) };
}

fn fullscreen_in_front() -> bool {
    unsafe {
        let window = GetForegroundWindow();
        if window.is_invalid() || window == GetShellWindow() {
            return false;
        }
        // Belovyn's own overlays don't count
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        if process == GetCurrentProcessId() {
            return false;
        }
        let mut name = [0_u16; 64];
        let len = GetClassNameW(window, &mut name) as usize;
        let class = String::from_utf16_lossy(&name[..len]);
        if matches!(
            class.as_str(),
            "Progman" | "WorkerW" | "XamlExplorerHostIslandWindow"
        ) {
            return false;
        }
        // a maximized window with a title bar isn't fullscreen
        let style = GetWindowLongW(window, GWL_STYLE) as u32;
        if IsZoomed(window).as_bool() && style & WS_CAPTION.0 == WS_CAPTION.0 {
            return false;
        }
        let mut area = RECT::default();
        if GetWindowRect(window, &mut area).is_err() {
            return false;
        }
        let screen = screen_rect();
        area.left <= screen.left
            && area.top <= screen.top
            && area.right >= screen.right
            && area.bottom >= screen.bottom
    }
}

pub fn check_fullscreen(hwnd: HWND) {
    let full = fullscreen_in_front();
    if FULLSCREEN.replace(full) != full {
        if !full {
            LEFT_FULL.set(Some(Instant::now()));
        }
        apply(hwnd);
    }
}

// Windows may switch DND on by itself around fullscreen apps
pub fn fullscreen_recently() -> bool {
    FULLSCREEN.get() || LEFT_FULL.get().is_some_and(|t| t.elapsed().as_secs() < 3)
}

pub fn appbar_event(hwnd: HWND, wp: WPARAM, _lp: LPARAM) {
    if wp.0 as u32 == ABN_FULLSCREENAPP {
        check_fullscreen(hwnd);
    }
}

unsafe extern "system" fn collect(
    _monitor: HMONITOR,
    _dc: HDC,
    area: *mut RECT,
    list: LPARAM,
) -> windows::core::BOOL {
    unsafe {
        (*(list.0 as *mut Vec<RECT>)).push(*area);
    }
    true.into()
}

pub fn monitors() -> Vec<RECT> {
    let mut list: Vec<RECT> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(collect), LPARAM(&raw mut list as isize));
    }
    list
}

// The screen the island lives on
pub fn screen_rect() -> RECT {
    let screen = prefs::read(|p| p.screen) as usize;
    let chosen = screen
        .checked_sub(1)
        .and_then(|i| monitors().get(i).copied());
    chosen.unwrap_or_else(|| unsafe {
        RECT {
            left: 0,
            top: 0,
            right: GetSystemMetrics(SM_CXSCREEN),
            bottom: GetSystemMetrics(SM_CYSCREEN),
        }
    })
}

// The command Windows runs at sign in: this exe, quoted
fn run_command() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(format!("\"{}\"", exe.display()))
}

// On only if Windows would really start this exe
pub fn autostart() -> bool {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let registered = user
        .open_subkey(RUN)
        .and_then(|k| k.get_value::<String, _>("Belovyn"));
    // Task Manager's "Disable" sets the lowest bit of the first byte
    let disabled = user
        .open_subkey(APPROVED)
        .and_then(|k| k.get_raw_value("Belovyn"))
        .is_ok_and(|v| v.bytes.first().is_some_and(|b| b & 1 == 1));

    !disabled
        && registered
            .ok()
            .zip(run_command())
            .is_some_and(|(saved, now)| saved.eq_ignore_ascii_case(&now))
}

pub fn set_autostart(on: bool) {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let Ok((run, _)) = user.create_subkey(RUN) else {
        return;
    };
    if !on {
        let _ = run.delete_value("Belovyn");
    } else if let Some(command) = run_command() {
        let _ = run.set_value("Belovyn", &command);
        // clear the "disabled" mark Task Manager may have left
        if let Ok(key) = user.open_subkey_with_flags(APPROVED, KEY_SET_VALUE) {
            let _ = key.delete_value("Belovyn");
        }
    }
}
