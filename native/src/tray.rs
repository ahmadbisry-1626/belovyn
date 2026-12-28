use windows::{
    Win32::{
        Foundation::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, Result, w},
};

pub const WM_TRAY: u32 = WM_APP + 1;

pub enum Action {
    Toggle,
    Settings,
    Quit,
}
fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    }
}

// The icon build.rs puts in the exe (resource 1)
pub fn app_icon() -> HICON {
    unsafe {
        let own = GetModuleHandleW(None)
            .and_then(|exe| LoadIconW(Some(exe.into()), PCWSTR(1 as *const u16)));
        own.or_else(|_| LoadIconW(None, IDI_APPLICATION))
            .unwrap_or_default()
    }
}

pub fn add(hwnd: HWND) -> Result<()> {
    let mut icon = data(hwnd);
    icon.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    icon.uCallbackMessage = WM_TRAY;
    icon.hIcon = app_icon();
    for (to, from) in icon.szTip.iter_mut().zip("Belovyn".encode_utf16()) {
        *to = from;
    }
    unsafe { Shell_NotifyIconW(NIM_ADD, &icon).ok() }
}

pub fn remove(hwnd: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data(hwnd));
    }
}

pub fn on_event(hwnd: HWND, lp: LPARAM) -> Option<Action> {
    if lp.0 as u32 != WM_RBUTTONUP {
        return None;
    }
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let _ = AppendMenuW(menu, MF_STRING, 1, w!("Show / hide island"));
        let _ = AppendMenuW(menu, MF_STRING, 3, w!("Settings"));
        let _ = AppendMenuW(menu, MF_STRING, 2, w!("Quit Belovyn"));
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        let _ = SetForegroundWindow(hwnd);
        let picked = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            at.x,
            at.y,
            None,
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
        match picked.0 {
            1 => Some(Action::Toggle),
            2 => Some(Action::Quit),
            3 => Some(Action::Settings),
            _ => None,
        }
    }
}
