mod banners;
mod media;
mod notif;
mod shelf;
mod volume;

use std::{thread, time::Duration};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

use std::sync::Mutex;
use sysinfo::{CpuRefreshKind, Disks, Networks, RefreshKind, System};
use tauri::{Emitter, LogicalSize, Manager, PhysicalPosition, PhysicalSize, State, WebviewWindow};
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

#[tauri::command]
fn autostart_get(app: tauri::AppHandle) -> bool {
    app.autolaunch().is_enabled().unwrap_or(false)
}

#[tauri::command]
fn autostart_set(app: tauri::AppHandle, enabled: bool) {
    let launcher = app.autolaunch();
    let _ = if enabled {
        launcher.enable()
    } else {
        launcher.disable()
    };
}

#[cfg(target_os = "windows")]
use std::cell::RefCell;

#[cfg(target_os = "windows")]
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};

#[cfg(target_os = "windows")]
use windows_sys::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData,
    IsClipboardFormatAvailable, OpenClipboard, SetClipboardData,
};

#[cfg(target_os = "windows")]
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[cfg(target_os = "windows")]
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};

#[cfg(target_os = "windows")]
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

#[cfg(target_os = "windows")]
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyCursor, DispatchMessageW, GetCursorPos, GetMessageW,
    LoadCursorFromFileW, MSG, RegisterClassW, SetSystemCursor, SystemParametersInfoW,
    TranslateMessage, WM_CLIPBOARDUPDATE, WM_DESTROY, WNDCLASSW,
};

#[cfg(target_os = "windows")]
#[link(name = "kernel32")]
unsafe extern "system" {
    #[link_name = "GlobalFree"]
    fn global_free(hmem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
}

const CF_UNICODETEXT: u32 = 13;
const CF_BITMAP: u32 = 2;
const CF_DIB: u32 = 8;

// next to the other consts (CF_UNICODETEXT etc.)
static COLLAPSED_W: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(155);
static HOVER_MS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static TARGET: Mutex<(f64, u32)> = Mutex::new((10.0, 0));

#[tauri::command]
fn set_hover_delay(ms: u32) {
    HOVER_MS.store(ms.min(1500), std::sync::atomic::Ordering::Relaxed);
}

#[cfg(target_os = "windows")]
static FS_HIDE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
// true only when Belovyn hid itself, so we never un-hide a manual hide
#[cfg(target_os = "windows")]
static AUTO_HIDDEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[tauri::command]
fn set_fullscreen_hide(enabled: bool) {
    #[cfg(target_os = "windows")]
    FS_HIDE.store(enabled, std::sync::atomic::Ordering::Relaxed);
    #[cfg(not(target_os = "windows"))]
    let _ = enabled;
}

#[cfg(target_os = "windows")]
fn fullscreen_app_active() -> bool {
    use windows::Win32::UI::Shell::{
        QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
        SHQueryUserNotificationState,
    };

    unsafe {
        matches!(
            SHQueryUserNotificationState(),
            Ok(s) if s == QUNS_BUSY
                || s == QUNS_RUNNING_D3D_FULL_SCREEN
                || s == QUNS_PRESENTATION_MODE
        )
    }
}

#[tauri::command]
fn monitor_count(app: tauri::AppHandle) -> usize {
    app.get_webview_window("main")
        .and_then(|w| w.available_monitors().ok())
        .map(|m| m.len())
        .unwrap_or(1)
}

#[tauri::command]
fn place_island(app: tauri::AppHandle, offset: f64, monitor: u32) -> Result<(), String> {
    let window = app
        .get_webview_window("main")
        .ok_or("Main window not found")?;
    let offset = offset.clamp(0.0, 200.0);
    if let Ok(mut t) = TARGET.lock() {
        *t = (offset, monitor);
    }
    place(&window, 580.0, 340.0, offset, monitor).map_err(|e| e.to_string())
}

#[tauri::command]
fn set_collapsed_width(width: u32) {
    COLLAPSED_W.store(width.clamp(155, 560), std::sync::atomic::Ordering::Relaxed);
}

// --------------------------------------------------
// Existing greeting command
// --------------------------------------------------

#[tauri::command]
fn greet(name: &str) -> String {
    format!("Hello, {}! You've been greeted from Rust!", name)
}

// --------------------------------------------------
// System Monitor
// --------------------------------------------------

struct MonitorState {
    system: System,
    networks: Networks,
    disks: Disks,
}

impl MonitorState {
    fn new() -> Self {
        Self {
            system: System::new_with_specifics(
                RefreshKind::nothing().with_cpu(CpuRefreshKind::everything()),
            ),
            networks: Networks::new_with_refreshed_list(),
            disks: Disks::new_with_refreshed_list(),
        }
    }
}

#[derive(serde::Serialize)]
struct DiskStats {
    name: String,
    mount_point: String,
    used_space: u64,
    total_space: u64,
    usage: f32,
}

#[derive(serde::Serialize)]
struct SystemStats {
    cpu_usage: f32,
    used_memory: u64,
    total_memory: u64,
    memory_usage: f32,
    download_speed: u64,
    upload_speed: u64,
    disks: Vec<DiskStats>,
}

#[tauri::command]
fn get_system_stats(state: State<'_, Mutex<MonitorState>>) -> Result<SystemStats, String> {
    let mut state = state.lock().map_err(|e| e.to_string())?;

    // CPU and memory
    state.system.refresh_cpu_usage();
    state.system.refresh_memory();

    let cpu_usage = state.system.global_cpu_usage().clamp(0.0, 100.0);
    let used_memory = state.system.used_memory();
    let total_memory = state.system.total_memory();

    let memory_usage = if total_memory > 0 {
        (used_memory as f32 / total_memory as f32) * 100.0
    } else {
        0.0
    };

    // Network speeds (bytes per second since last refresh)
    state.networks.refresh(true);

    let mut download_speed = 0u64;
    let mut upload_speed = 0u64;

    for (_, network) in &state.networks {
        download_speed += network.received();
        upload_speed += network.transmitted();
    }

    // Disk usage
    state.disks.refresh(true);

    let disks = state
        .disks
        .iter()
        .map(|disk| {
            let total_space = disk.total_space();
            let available_space = disk.available_space();
            let used_space = total_space.saturating_sub(available_space);

            let usage = if total_space > 0 {
                (used_space as f32 / total_space as f32) * 100.0
            } else {
                0.0
            };

            let mount_point = disk.mount_point().to_string_lossy().to_string();

            let name = if mount_point.is_empty() {
                disk.name().to_string_lossy().to_string()
            } else {
                mount_point
                    .trim_end_matches('\\')
                    .trim_end_matches('/')
                    .to_string()
            };

            DiskStats {
                name,
                mount_point,
                used_space,
                total_space,
                usage,
            }
        })
        .collect();

    Ok(SystemStats {
        cpu_usage,
        used_memory,
        total_memory,
        memory_usage,
        download_speed,
        upload_speed,
        disks,
    })
}

// --------------------------------------------------
// Existing window positioning
// --------------------------------------------------

fn pick_monitor(window: &WebviewWindow, monitor: u32) -> tauri::Result<Option<tauri::Monitor>> {
    let picked = if monitor > 0 {
        window
            .available_monitors()?
            .into_iter()
            .nth(monitor as usize - 1)
    } else {
        None
    };
    match picked {
        Some(m) => Ok(Some(m)),
        None => window.primary_monitor(),
    }
}

fn expected_xy(
    window: &WebviewWindow,
    width: f64,
    offset: f64,
    monitor: u32,
) -> tauri::Result<Option<(i32, i32)>> {
    let Some(t) = pick_monitor(window, monitor)? else {
        return Ok(None);
    };
    let pos = t.position();
    let size = t.size();
    let scale = t.scale_factor();
    let w = (width * scale).round() as i32;
    Ok(Some((
        pos.x + (size.width as i32 - w) / 2,
        pos.y + (offset * scale).round() as i32,
    )))
}

// monitor: 0 = primary, 1.. = position in the monitor list
fn place(
    window: &WebviewWindow,
    width: f64,
    height: f64,
    offset: f64,
    monitor: u32,
) -> tauri::Result<()> {
    let Some(target) = pick_monitor(window, monitor)? else {
        return Ok(());
    };
    let pos = target.position();

    // move first so the window picks up that monitor's DPI before resizing
    window.set_position(PhysicalPosition::new(pos.x, pos.y))?;
    window.set_size(LogicalSize::new(width, height))?;

    if let Some((x, y)) = expected_xy(window, width, offset, monitor)? {
        window.set_position(PhysicalPosition::new(x, y))?;
    }
    Ok(())
}

// --------------------------------------------------
// Existing cursor monitoring
// --------------------------------------------------

#[cfg(target_os = "windows")]
fn start_cursor_monitor(window: WebviewWindow, picking: Arc<AtomicBool>) {
    use std::time::Instant;
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsWindowVisible};

    thread::spawn(move || {
        let Ok(hwnd) = window.hwnd() else { return };
        let hwnd = hwnd.0 as HWND;

        let mut expanded = false;
        let mut pending: Option<Instant> = None;
        let mut scale = window.scale_factor().unwrap_or(1.0);
        let mut scale_at = Instant::now();
        let mut fix_at = Instant::now();
        let mut fs_at = Instant::now();

        loop {
            if picking.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(50));
                continue;
            }

            // fullscreen game or video: hide, and bring the island back afterwards
            if fs_at.elapsed() >= Duration::from_secs(1) {
                fs_at = Instant::now();
                let full = FS_HIDE.load(Ordering::Relaxed) && fullscreen_app_active();
                let visible = unsafe { IsWindowVisible(hwnd) } != 0;

                if full && visible {
                    if expanded {
                        expanded = false;
                        let _ = window.set_ignore_cursor_events(true);
                        let _ = window.emit("island-leave", ());
                    }
                    if window.hide().is_ok() {
                        AUTO_HIDDEN.store(true, Ordering::Relaxed);
                    }
                } else if !full && AUTO_HIDDEN.swap(false, Ordering::Relaxed) {
                    let _ = window.show();
                }
            }

            // hidden (eyedropper, draw overlay): nothing to watch
            if unsafe { IsWindowVisible(hwnd) } == 0 {
                thread::sleep(Duration::from_millis(150));
                continue;
            }

            // boot/login can move or rescale the window after we placed it, so re-check
            if fix_at.elapsed() >= Duration::from_secs(2) {
                fix_at = Instant::now();
                let (off, mon) = TARGET.lock().map(|t| *t).unwrap_or((10.0, 0));
                if let (Ok(Some((x, y))), Ok(p)) = (
                    expected_xy(&window, 580.0, off, mon),
                    window.outer_position(),
                ) {
                    if (p.x - x).abs() > 2 || (p.y - y).abs() > 2 {
                        let _ = place(&window, 580.0, 340.0, off, mon);
                    }
                }
            }

            // DPI rarely changes, so ask Tauri once a second instead of every tick
            if scale_at.elapsed() >= Duration::from_secs(1) {
                scale = window.scale_factor().unwrap_or(scale);
                scale_at = Instant::now();
            }

            let mut point = POINT { x: 0, y: 0 };
            let mut rect: RECT = unsafe { std::mem::zeroed() };

            if unsafe { GetCursorPos(&mut point) } == 0 {
                thread::sleep(Duration::from_millis(100));
                continue;
            }
            if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
                break; // window is gone
            }

            let win_w = rect.right - rect.left;
            let win_h = rect.bottom - rect.top;
            let collapsed_w = (COLLAPSED_W.load(Ordering::Relaxed) as f64 * scale).round() as i32;
            let collapsed_h = (45.0 * scale).round() as i32;

            let (left, width, height) = if expanded {
                (rect.left, win_w, win_h)
            } else {
                (
                    rect.left + (win_w - collapsed_w) / 2,
                    collapsed_w,
                    collapsed_h,
                )
            };
            let top = rect.top;

            let inside = point.x >= left
                && point.x < left + width
                && point.y >= top
                && point.y < top + height;

            // cursor within ~160px of the island: poll fast, otherwise relax
            let margin = (160.0 * scale).round() as i32;
            let near = point.x >= left - margin
                && point.x < left + width + margin
                && point.y >= top - margin
                && point.y < top + height + margin;

            if inside != expanded {
                if inside {
                    // hover delay: the cursor has to stay inside before we expand
                    let delay = HOVER_MS.load(Ordering::Relaxed) as u128;
                    let since = *pending.get_or_insert_with(Instant::now);
                    if since.elapsed().as_millis() < delay {
                        thread::sleep(Duration::from_millis(16));
                        continue;
                    }
                }
                pending = None;
                expanded = inside;

                let _ = window.set_ignore_cursor_events(!expanded);

                if expanded {
                    let _ = window.emit("island-enter", ());
                } else {
                    let _ = window.emit("island-leave", ());
                }
            } else {
                pending = None;
            }

            let wait = if expanded || near { 16 } else { 80 };
            thread::sleep(Duration::from_millis(wait));
        }
    });
}

// --------------------------------------------------
// Clipboard monitoring
// --------------------------------------------------

#[cfg(target_os = "windows")]
#[tauri::command]
fn copy_text(text: String) -> Result<(), String> {
    use std::ptr;

    unsafe {
        if OpenClipboard(ptr::null_mut()) == 0 {
            return Err("Failed to open clipboard".into());
        }

        if EmptyClipboard() == 0 {
            CloseClipboard();
            return Err("Failed to empty clipboard".into());
        }

        let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();

        let size = utf16.len() * std::mem::size_of::<u16>();

        let handle = GlobalAlloc(GMEM_MOVEABLE, size);

        if handle.is_null() {
            CloseClipboard();
            return Err("Failed to allocate clipboard memory".into());
        }

        let pointer = GlobalLock(handle) as *mut u16;

        if pointer.is_null() {
            global_free(handle);
            CloseClipboard();
            return Err("Failed to lock clipboard memory".into());
        }

        ptr::copy_nonoverlapping(utf16.as_ptr(), pointer, utf16.len());

        GlobalUnlock(handle);

        if SetClipboardData(CF_UNICODETEXT, handle).is_null() {
            global_free(handle);
            CloseClipboard();
            return Err("Failed to set clipboard data".into());
        }

        CloseClipboard();
    }

    Ok(())
}

#[cfg(target_os = "windows")]
thread_local! {
    static CLIPBOARD_APP: RefCell<Option<tauri::AppHandle>> =
        const { RefCell::new(None) };
}

#[cfg(target_os = "windows")]
unsafe fn read_clipboard_text() -> Option<String> {
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }

        let result = (|| {
            if IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 {
                return None;
            }

            let handle = GetClipboardData(CF_UNICODETEXT);

            if handle.is_null() {
                return None;
            }

            let pointer = GlobalLock(handle) as *const u16;

            if pointer.is_null() {
                return None;
            }

            let mut length = 0;

            while *pointer.add(length) != 0 {
                length += 1;
            }

            let text = String::from_utf16_lossy(std::slice::from_raw_parts(pointer, length));

            GlobalUnlock(handle);

            if text.trim().is_empty() {
                None
            } else {
                Some(text)
            }
        })();

        CloseClipboard();

        result
    }
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn clipboard_window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if msg == WM_CLIPBOARDUPDATE {
            let payload = match read_clipboard_text() {
                Some(text) => Some(text),
                None if IsClipboardFormatAvailable(CF_DIB) != 0
                    || IsClipboardFormatAvailable(CF_BITMAP) != 0 =>
                {
                    Some(String::new()) // image copied, no text
                }
                None => None,
            };

            if let Some(payload) = payload {
                CLIPBOARD_APP.with(|app| {
                    if let Some(app) = app.borrow().as_ref() {
                        let _ = app.emit("clipboard-updated", payload);
                    }
                });
            }

            return 0;
        }

        if msg == WM_DESTROY {
            return 0;
        }

        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

#[cfg(target_os = "windows")]
fn start_clipboard_monitor(app: tauri::AppHandle) {
    thread::spawn(move || {
        CLIPBOARD_APP.with(|state| {
            *state.borrow_mut() = Some(app);
        });

        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());

            let class_name: Vec<u16> = "BelovynClipboardListener\0".encode_utf16().collect();

            let window_class = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(clipboard_window_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: instance,
                hIcon: std::ptr::null_mut(),
                hCursor: std::ptr::null_mut(),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_name.as_ptr(),
            };

            if RegisterClassW(&window_class) == 0 {
                return;
            }

            // HWND_MESSAGE is the special parent for message-only windows.
            let message_window = CreateWindowExW(
                0,
                class_name.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                -3isize as HWND,
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );

            if message_window.is_null() {
                return;
            }

            if AddClipboardFormatListener(message_window) == 0 {
                return;
            }

            let mut message: MSG = std::mem::zeroed();

            while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    });
}

// --------------------------------------------------
// Screen Eyedropper
// --------------------------------------------------

#[cfg(target_os = "windows")]
fn sample_screen_color(x: i32, y: i32) -> Result<String, String> {
    use windows_sys::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};

    unsafe {
        let hdc = GetDC(std::ptr::null_mut());

        if hdc.is_null() {
            return Err("Failed to get screen device context".into());
        }

        let color = GetPixel(hdc, x, y);

        ReleaseDC(std::ptr::null_mut(), hdc);

        if color == 0xFFFFFFFF {
            return Err("Failed to retrieve pixel color".into());
        }

        let red = color & 0xFF;
        let green = (color >> 8) & 0xFF;
        let blue = (color >> 16) & 0xFF;

        Ok(format!("#{:02X}{:02X}{:02X}", red, green, blue))
    }
}

#[cfg(target_os = "windows")]
#[tauri::command]
fn get_screen_color() -> Result<String, String> {
    unsafe {
        let mut point = POINT { x: 0, y: 0 };

        if GetCursorPos(&mut point) == 0 {
            return Err("Failed to get cursor position".into());
        }

        sample_screen_color(point.x, point.y)
    }
}

#[cfg(target_os = "windows")]
fn set_eyedropper_cursor(app: &tauri::AppHandle) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use tauri::path::BaseDirectory;

    // Replace the common Windows cursor types.
    // This ensures the pipette remains visible over links and text.
    const CURSOR_IDS: [u32; 5] = [
        32512, // Normal
        32513, // IBeam
        32515, // Cross
        32649, // Hand
        32650, // AppStarting
    ];

    let path = app
        .path()
        .resolve("eyedropper.cur", BaseDirectory::Resource)
        .map_err(|e| e.to_string())?;

    let wide_path: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        for id in CURSOR_IDS {
            let cursor = LoadCursorFromFileW(wide_path.as_ptr());

            if cursor.is_null() {
                restore_system_cursor();
                return Err("Failed to load eyedropper cursor".into());
            }

            if SetSystemCursor(cursor, id) == 0 {
                DestroyCursor(cursor);
                restore_system_cursor();

                return Err("Failed to set eyedropper cursor".into());
            }
        }
    }

    Ok(())
}

#[cfg(target_os = "windows")]
fn restore_system_cursor() {
    unsafe {
        const SPI_SETCURSORS: u32 = 0x0057;

        SystemParametersInfoW(SPI_SETCURSORS, 0, std::ptr::null_mut(), 0);
    }
}

const LOUPE_GRID: i32 = 11;
const LOUPE_W: f64 = 140.0;
const LOUPE_H: f64 = 172.0;

#[cfg(target_os = "windows")]
#[derive(Clone, serde::Serialize)]
struct EyedropperFrame {
    hex: String,
    pixels: Vec<u32>, // 0xRRGGBB, u32::MAX = off screen
}

#[cfg(target_os = "windows")]
struct Loupe {
    hwnd: HWND,
    scale: f64,
    screen: windows_sys::Win32::Graphics::Gdi::HDC,
    mem: windows_sys::Win32::Graphics::Gdi::HDC,
    bitmap: windows_sys::Win32::Graphics::Gdi::HBITMAP,
    last_pixels: Vec<u32>,
    last_pos: (i32, i32),
}

#[cfg(target_os = "windows")]
impl Loupe {
    fn new(window: &WebviewWindow) -> Option<Self> {
        use windows_sys::Win32::Graphics::Gdi::{
            CreateCompatibleBitmap, CreateCompatibleDC, GetDC, SelectObject,
        };

        let hwnd = window.hwnd().ok()?.0 as HWND;
        let scale = window.scale_factor().unwrap_or(1.0);

        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            let mem = CreateCompatibleDC(screen);
            let bitmap = CreateCompatibleBitmap(screen, LOUPE_GRID, LOUPE_GRID);
            SelectObject(mem, bitmap as _);

            Some(Self {
                hwnd,
                scale,
                screen,
                mem,
                bitmap,
                last_pixels: Vec::new(),
                last_pos: (i32::MIN, i32::MIN),
            })
        }
    }

    fn sample(&self, cx: i32, cy: i32) -> Vec<u32> {
        use windows_sys::Win32::Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, DIB_RGB_COLORS, GetDIBits, SRCCOPY,
        };

        let half = LOUPE_GRID / 2;
        let mut buf = vec![0u32; (LOUPE_GRID * LOUPE_GRID) as usize];

        unsafe {
            BitBlt(
                self.mem,
                0,
                0,
                LOUPE_GRID,
                LOUPE_GRID,
                self.screen,
                cx - half,
                cy - half,
                SRCCOPY,
            );

            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = LOUPE_GRID;
            bmi.bmiHeader.biHeight = -LOUPE_GRID; // top-down
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB;

            GetDIBits(
                self.mem,
                self.bitmap,
                0,
                LOUPE_GRID as u32,
                buf.as_mut_ptr() as *mut _,
                &mut bmi,
                DIB_RGB_COLORS,
            );
        }

        // BGRA bytes read as a little-endian u32 are already 0xAARRGGBB
        for p in buf.iter_mut() {
            *p &= 0x00FF_FFFF;
        }

        buf
    }

    fn tick(&mut self, app: &tauri::AppHandle) {
        use windows_sys::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
        };

        let mut p = POINT { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut p) } == 0 {
            return;
        }

        let pixels = self.sample(p.x, p.y);

        // nothing changed, skip all work
        if (p.x, p.y) == self.last_pos && pixels == self.last_pixels {
            return;
        }

        if (p.x, p.y) != self.last_pos {
            let w = (LOUPE_W * self.scale).round() as i32;
            let h = (LOUPE_H * self.scale).round() as i32;
            let gap = (22.0 * self.scale).round() as i32;

            let mut x = p.x + gap;
            let mut y = p.y + gap;

            unsafe {
                let monitor = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
                let mut info: MONITORINFO = std::mem::zeroed();
                info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;

                if GetMonitorInfoW(monitor, &mut info) != 0 {
                    if x + w > info.rcMonitor.right {
                        x = p.x - gap - w;
                    }
                    if y + h > info.rcMonitor.bottom {
                        y = p.y - gap - h;
                    }
                }

                SetWindowPos(
                    self.hwnd,
                    std::ptr::null_mut(),
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
            }
        }

        let hex = format!("#{:06X}", pixels[pixels.len() / 2]);

        self.last_pos = (p.x, p.y);
        self.last_pixels = pixels.clone();

        let _ = app.emit_to("loupe", "eyedropper-frame", EyedropperFrame { hex, pixels });
    }
}

#[cfg(target_os = "windows")]
impl Drop for Loupe {
    fn drop(&mut self) {
        use windows_sys::Win32::Graphics::Gdi::{DeleteDC, DeleteObject, ReleaseDC};

        unsafe {
            DeleteObject(self.bitmap as _);
            DeleteDC(self.mem);
            ReleaseDC(std::ptr::null_mut(), self.screen);
        }
    }
}

#[cfg(target_os = "windows")]
#[tauri::command]
fn start_eyedropper(
    app: tauri::AppHandle,
    picking: tauri::State<'_, Arc<AtomicBool>>,
) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON,
    };

    if picking.swap(true, Ordering::Relaxed) {
        return Err("Eyedropper is already active".into());
    }

    let window = match app.get_webview_window("main") {
        Some(window) => window,
        None => {
            picking.store(false, Ordering::Relaxed);
            return Err("Main window not found".to_string());
        }
    };

    if let Err(error) = window.hide() {
        picking.store(false, Ordering::Relaxed);
        return Err(error.to_string());
    }

    if let Err(error) = set_eyedropper_cursor(&app) {
        let _ = window.show();
        picking.store(false, Ordering::Relaxed);
        return Err(error);
    }

    let loupe = app.get_webview_window("loupe");
    let app_handle = app.clone();
    let picking_state = picking.inner().clone();

    thread::spawn(move || {
        let is_pressed = |key: u16| unsafe { (GetAsyncKeyState(key as i32) as u16 & 0x8000) != 0 };

        let finish = |color: Option<String>| {
            picking_state.store(false, Ordering::Relaxed);

            restore_system_cursor();

            if let Some(l) = &loupe {
                let _ = l.hide();
            }

            let _ = window.show();

            match color {
                Some(hex) => match copy_text(hex.clone()) {
                    Ok(()) => {
                        let _ = app_handle.emit("eyedropper-selected", hex);
                    }
                    Err(error) => {
                        let _ = app_handle.emit("eyedropper-error", error);
                    }
                },
                None => {
                    let _ = app_handle.emit("eyedropper-cancelled", ());
                }
            }
        };

        let mut tracker = loupe.as_ref().and_then(Loupe::new);

        if let Some(t) = tracker.as_mut() {
            t.tick(&app_handle);
        }
        if let Some(l) = &loupe {
            let _ = l.show();
        }

        // Wait for the activation click to be released.
        while is_pressed(VK_LBUTTON) {
            if is_pressed(VK_ESCAPE) {
                finish(None);
                return;
            }

            if let Some(t) = tracker.as_mut() {
                t.tick(&app_handle);
            }

            thread::sleep(Duration::from_millis(10));
        }

        loop {
            if !picking_state.load(Ordering::Relaxed) || is_pressed(VK_ESCAPE) {
                finish(None);
                return;
            }

            if is_pressed(VK_LBUTTON) {
                let mut color = None;
                let mut point = POINT { x: 0, y: 0 };

                if unsafe { GetCursorPos(&mut point) } != 0 {
                    color = sample_screen_color(point.x, point.y).ok();
                }

                finish(color);
                return;
            }

            if let Some(t) = tracker.as_mut() {
                t.tick(&app_handle);
            }

            thread::sleep(Duration::from_millis(16));
        }
    });

    let _ = app.emit("eyedropper-started", ());

    Ok(())
}

#[tauri::command]
fn start_draw_overlay(app: tauri::AppHandle) -> Result<(), String> {
    let main = app
        .get_webview_window("main")
        .ok_or("Main window not found")?;

    let overlay = app
        .get_webview_window("draw-overlay")
        .ok_or("Draw overlay window not found")?;

    // cover the monitor the island is on
    if let Ok(Some(monitor)) = main.current_monitor() {
        let pos = monitor.position();
        let size = monitor.size();

        overlay
            .set_size(PhysicalSize::new(size.width, size.height))
            .map_err(|e| e.to_string())?;
        overlay
            .set_position(PhysicalPosition::new(pos.x, pos.y))
            .map_err(|e| e.to_string())?;
    }

    main.hide().map_err(|e| e.to_string())?;

    if let Err(error) = overlay.show() {
        let _ = main.show();
        return Err(error.to_string());
    }

    overlay.set_focus().map_err(|e| {
        let _ = overlay.hide();
        let _ = main.show();
        e.to_string()
    })?;

    Ok(())
}

#[tauri::command]
fn stop_draw_overlay(app: tauri::AppHandle) -> Result<(), String> {
    let overlay = app
        .get_webview_window("draw-overlay")
        .ok_or("Draw overlay window not found")?;

    let main = app
        .get_webview_window("main")
        .ok_or("Main window not found")?;

    overlay.hide().map_err(|e| e.to_string())?;
    main.show().map_err(|e| e.to_string())?;

    Ok(())
}

#[tauri::command]
fn quit_app(app: tauri::AppHandle) {
    app.exit(0); // fires RunEvent::Exit, so your popup restore still runs
}

// --------------------------------------------------
// Tauri application
// --------------------------------------------------

const TOGGLE_KEYS: &str = "Ctrl+Alt+B";

// holds the tray item so the label can follow the window state
struct TrayToggle(MenuItem<tauri::Wry>);

fn toggle_island(app: &tauri::AppHandle) {
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    let visible = window.is_visible().unwrap_or(true);

    let _ = if visible {
        window.hide()
    } else {
        window.show()
    };

    if let Some(item) = app.try_state::<TrayToggle>() {
        let _ = item.0.set_text(if visible {
            "Show island"
        } else {
            "Hide island"
        });
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let shortcut = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyB);
    tauri::Builder::default()
        .manage(Arc::new(AtomicBool::new(false)))
        .manage(Mutex::new(MonitorState::new()))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, sc, event| {
                    if sc == &shortcut && event.state() == ShortcutState::Pressed {
                        toggle_island(app);
                    }
                })
                .build(),
        )
        .plugin(tauri_plugin_clipboard_manager::init())
        .invoke_handler(tauri::generate_handler![
            greet,
            get_system_stats,
            copy_text,
            get_screen_color,
            start_eyedropper,
            start_draw_overlay,
            stop_draw_overlay,
            media::media_refresh,
            media::media_toggle,
            media::media_next,
            media::media_prev,
            media::media_seek,
            volume::get_volume,
            volume::set_volume,
            set_collapsed_width,
            shelf::shelf_stat,
            shelf::shelf_open,
            shelf::shelf_reveal,
            notif::notif_start,
            shelf::shelf_icon,
            notif::notif_dismiss,
            notif::notif_clear,
            banners::banners_set,
            banners::banners_silence,
            quit_app,
            autostart_get,
            autostart_set,
            set_hover_delay,
            place_island,
            monitor_count,
            set_fullscreen_hide,
        ])
        .setup(move |app| {
            let window = app
                .get_webview_window("main")
                .expect("main window not found");
            let toggle = MenuItem::with_id(app, "toggle", "Hide island", true, Some(TOGGLE_KEYS))?;
            let quit = MenuItem::with_id(app, "quit", "Quit Belovyn", true, None::<&str>)?;
            let menu =
                Menu::with_items(app, &[&toggle, &PredefinedMenuItem::separator(app)?, &quit])?;
            app.manage(TrayToggle(toggle));

            TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip("Belovyn")
                .menu(&menu)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "toggle" => toggle_island(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .build(app)?;

            // ignore the error: another app may already own the shortcut
            let _ = app.global_shortcut().register(shortcut);

            place(&window, 580.0, 340.0, 10.0, 0)?;

            #[cfg(target_os = "windows")]
            {
                window.set_ignore_cursor_events(true)?;
                {
                    use windows::Win32::Foundation::HWND as WinHwnd;
                    use windows::Win32::Graphics::Dwm::{
                        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmSetWindowAttribute,
                    };

                    if let Ok(h) = window.hwnd() {
                        let pref = DWMWCP_DONOTROUND;
                        unsafe {
                            let _ = DwmSetWindowAttribute(
                                WinHwnd(h.0),
                                DWMWA_WINDOW_CORNER_PREFERENCE,
                                &pref as *const _ as *const _,
                                std::mem::size_of_val(&pref) as u32,
                            );
                        }
                    }
                }
                let picking = app.state::<Arc<AtomicBool>>().inner().clone();

                start_cursor_monitor(window.clone(), picking);

                start_clipboard_monitor(app.handle().clone());
                app.manage(media::start(app.handle().clone()));

                // loupe window: clicks pass through it
                if let Some(loupe) = app.get_webview_window("loupe") {
                    loupe.set_ignore_cursor_events(true)?;
                }
            }

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, event| {
            if let tauri::RunEvent::Exit = event {
                banners::restore_on_exit();
            }
        });
}
