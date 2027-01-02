// Full screen, window and area capture: clipboard + Pictures\Screenshots
use crate::ui::{Fonts, rgba, rounded, utf16};
use std::{
    cell::{Cell, OnceCell, RefCell},
    ffi::c_void,
    time::Instant,
};
use windows::{
    Graphics::Imaging::{BitmapAlphaMode, BitmapEncoder, BitmapPixelFormat},
    Storage::Streams::{DataReader, InMemoryRandomAccessStream},
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dwm::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::*,
        },
        System::{
            Com::CoTaskMemFree,
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            LibraryLoader::GetModuleHandleW,
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            Ole::CF_DIB,
            SystemInformation::GetLocalTime,
            WinRT::{RO_INIT_MULTITHREADED, RoInitialize},
        },
        UI::{
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::{
                GetKeyState, ReleaseCapture, SetCapture, SetFocus, VK_ESCAPE, VK_SPACE,
            },
            Shell::{FOLDERID_Pictures, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, PCWSTR, Result, w},
};

pub const TIMER: usize = 0x5407;
pub const WM_SHOT: u32 = WM_APP + 71;
const CLASS: PCWSTR = w!("BelovynSnip");
const TOAST_MS: u128 = 3500;
const COPIED: usize = 1;
const SAVED: usize = 2;
const LOUPE: f32 = 120.0;
const ZOOM_SRC: i32 = 15; // source pixels shown in the magnifier

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Full,
    Window,
    Area,
}

thread_local! {
    static OWNER: Cell<Option<HWND>> = const { Cell::new(None) };
    static PENDING: Cell<Option<Mode>> = const { Cell::new(None) };
    static SNIP: RefCell<Option<Snip>> = const { RefCell::new(None) };
    static CLOSED: Cell<Option<Instant>> = const { Cell::new(None) };
    static TOAST: Cell<Option<(Instant, usize, i32, i32)>> = const { Cell::new(None) };
    static FONTS: OnceCell<Option<Fonts>> = const { OnceCell::new() };
    static FACTORY: OnceCell<Option<ID2D1Factory>> = const { OnceCell::new() };
}

// A 32-bit top-down bitmap with its own DC
struct Frame {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    w: i32,
    h: i32,
}

impl Frame {
    fn new(w: i32, h: i32) -> Result<Self> {
        let info = BITMAPINFO {
            bmiHeader: header(w, -h),
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut bits: *mut c_void = std::ptr::null_mut();
            match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(bitmap) => Ok(Self {
                    dc,
                    bitmap,
                    old: SelectObject(dc, bitmap.into()),
                    bits: bits.cast(),
                    w,
                    h,
                }),
                Err(e) => {
                    let _ = DeleteDC(dc);
                    Err(e)
                }
            }
        }
    }

    fn pixels(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize) }
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

fn header(w: i32, h: i32) -> BITMAPINFOHEADER {
    BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w,
        biHeight: h,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    }
}

struct Snip {
    bright: Frame,
    dim: Frame,
    back: Frame,
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    guide_brush: HBRUSH,
    region: HRGN,
    scale: f32,
    mode: Mode,
    windows: Vec<RECT>, // front to back, for window mode
    cursor: (i32, i32),
    anchor: Option<(i32, i32)>,
    selection: RECT,
}

impl Drop for Snip {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.guide_brush.into());
            let _ = DeleteObject(self.region.into());
        }
    }
}

impl Snip {
    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    fn under(&self, (x, y): (i32, i32)) -> RECT {
        self.windows
            .iter()
            .find(|r| (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y))
            .copied()
            .unwrap_or_default()
    }

    fn selected(&self) -> bool {
        self.selection.right - self.selection.left > 2
            && self.selection.bottom - self.selection.top > 2
    }

    // "640 × 360" above the selection, or inside it when there's no room
    fn badge(&self) -> Option<RECT> {
        if !self.selected() {
            return None;
        }
        let (w, h, gap) = (self.px(104.0), self.px(26.0), self.px(8.0));
        let r = self.selection;
        let above = r.top - h - gap;
        let top = if above >= 0 { above } else { r.top + gap };
        let left = r.left.min(self.back.w - w).max(0);
        Some(rect(left, top, w, h))
    }

    fn loupe(&self) -> Option<RECT> {
        if self.mode != Mode::Area {
            return None;
        }
        let (size, gap) = (self.px(LOUPE), self.px(22.0));
        let (x, y) = self.cursor;
        let flip = |at: i32, max: i32| {
            if at + gap + size > max {
                at - gap - size
            } else {
                at + gap
            }
        };
        Some(rect(flip(x, self.back.w), flip(y, self.back.h), size, size))
    }

    fn hint(&self) -> Option<RECT> {
        if self.anchor.is_some() {
            return None;
        }
        let (w, h) = (self.px(330.0), self.px(36.0));
        Some(rect((self.back.w - w) / 2, self.px(28.0), w, h))
    }

    // full screen guide lines, before dragging
    fn guides(&self) -> Option<[RECT; 2]> {
        if self.mode != Mode::Area || self.anchor.is_some() {
            return None;
        }
        let (x, y) = self.cursor;
        Some([rect(0, y, self.back.w, 1), rect(x, 0, 1, self.back.h)])
    }

    // everything that changes between two frames
    fn dirty(&self) -> [RECT; 6] {
        let grow = |mut r: RECT| {
            let by = self.px(6.0);
            unsafe {
                let _ = InflateRect(&mut r, by, by);
            }
            r
        };
        let [h, v] = self.guides().unwrap_or_default();
        [
            if self.selected() {
                grow(self.selection)
            } else {
                RECT::default()
            },
            self.badge().map(grow).unwrap_or_default(),
            self.loupe().map(grow).unwrap_or_default(),
            self.hint().map(grow).unwrap_or_default(),
            h,
            v,
        ]
    }
}

fn rect(left: i32, top: i32, w: i32, h: i32) -> RECT {
    RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

pub fn init(owner: HWND) {
    OWNER.set(Some(owner));
    unsafe {
        let Ok(instance) = GetModuleHandleW(None) else {
            return;
        };
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_CROSS).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        });
    }
}

pub fn request(mode: Mode) {
    PENDING.set(Some(mode));
}

pub fn pending() -> bool {
    PENDING.get().is_some()
}

// Handles WM_SHOT: starts the notch notification
pub fn notify(wp: WPARAM, lp: LPARAM) {
    let size = lp.0 as u32;
    TOAST.set(Some((
        Instant::now(),
        wp.0,
        (size & 0xFFFF) as i32,
        (size >> 16) as i32,
    )));
}

pub fn toast_left() -> Option<u32> {
    let age = TOAST.get()?.0.elapsed().as_millis();
    (age < TOAST_MS).then(|| (TOAST_MS - age) as u32 + 20)
}

// (success, title, detail)
pub fn toast() -> Option<(bool, &'static str, String)> {
    toast_left()?;
    let (_, flags, w, h) = TOAST.get()?;
    let title = match (flags & COPIED != 0, flags & SAVED != 0) {
        (true, true) => "Screenshot saved",
        (true, false) => "Copied, not saved",
        (false, true) => "Saved, not copied",
        (false, false) => "Screenshot failed",
    };
    let detail = if flags == 0 {
        "Please try again".to_string()
    } else {
        format!("{w} × {h} pixels")
    };
    Some((flags != 0, title, detail))
}

fn post(owner: HWND, flags: usize, w: i32, h: i32) {
    let size = (w as u32 & 0xFFFF) | ((h as u32) << 16);
    unsafe {
        let _ = PostMessageW(Some(owner), WM_SHOT, WPARAM(flags), LPARAM(size as isize));
    }
}

// Runs after the island has collapsed
pub fn run() {
    let Some(owner) = OWNER.get() else { return };
    unsafe {
        let _ = KillTimer(Some(owner), TIMER);
    }
    let Some(mode) = PENDING.take() else { return };
    unsafe {
        let _ = ShowWindow(owner, SW_HIDE);
        let _ = DwmFlush(); // wait until the island is really gone
    }
    let screen = crate::system::screen_rect();
    let (w, h) = (screen.right - screen.left, screen.bottom - screen.top);
    let done = grab(screen.left, screen.top, w, h).and_then(|shot| {
        if mode == Mode::Full {
            deliver_full(shot);
            restore();
            Ok(())
        } else {
            overlay(shot, mode, screen)
        }
    });
    if done.is_err() {
        restore();
        post(owner, 0, 0, 0);
    }
}

fn grab(x: i32, y: i32, w: i32, h: i32) -> Result<Frame> {
    let frame = Frame::new(w, h)?;
    unsafe {
        let screen = GetDC(None);
        let copied = BitBlt(
            frame.dc,
            0,
            0,
            w,
            h,
            Some(screen),
            x,
            y,
            SRCCOPY | CAPTUREBLT,
        );
        ReleaseDC(None, screen);
        copied?;
        let _ = GdiFlush();
    }
    Ok(frame)
}

// Visible app windows, front to back, relative to the captured screen
fn windows_on(screen: RECT) -> Vec<RECT> {
    unsafe extern "system" fn each(window: HWND, lp: LPARAM) -> BOOL {
        unsafe {
            let (screen, found) = &mut *(lp.0 as *mut (RECT, Vec<RECT>));
            let tool = GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
            if !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() || tool {
                return true.into();
            }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(
                window,
                DWMWA_CLOAKED,
                (&raw mut cloaked).cast(),
                size_of::<u32>() as u32,
            );
            let mut r = RECT::default();
            let bounds = DwmGetWindowAttribute(
                window,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&raw mut r).cast(),
                size_of::<RECT>() as u32,
            );
            let mut seen = RECT::default();
            if cloaked == 0 && bounds.is_ok() && IntersectRect(&mut seen, &r, screen).as_bool() {
                let _ = OffsetRect(&mut seen, -screen.left, -screen.top);
                found.push(seen);
            }
        }
        true.into()
    }
    let mut state = (screen, Vec::new());
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM((&raw mut state) as isize));
    }
    state.1
}

fn overlay(mut bright: Frame, mode: Mode, screen: RECT) -> Result<()> {
    let (w, h) = (bright.w, bright.h);
    let mut dim = Frame::new(w, h)?;
    for (out, &p) in dim.pixels().iter_mut().zip(bright.pixels().iter()) {
        *out = (p >> 1) & 0x7F7F7F;
    }
    let back = Frame::new(w, h)?;
    let windows = if mode == Mode::Window {
        windows_on(screen)
    } else {
        Vec::new()
    };

    unsafe {
        let factory = FACTORY.with(|cell| {
            cell.get_or_init(|| D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok())
                .clone()
        });
        let factory = factory.ok_or_else(windows::core::Error::from_win32)?;
        let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            ..Default::default()
        })?;
        let brush = target.CreateSolidColorBrush(&rgba(0xFFFFFF, 1.0), None)?;

        let instance = GetModuleHandleW(None)?;
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            CLASS,
            w!("Belovyn Snip"),
            WS_POPUP,
            screen.left,
            screen.top,
            w,
            h,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let dpi = GetDpiForWindow(window) as f32;
        target.SetDpi(dpi, dpi);

        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        let guide_brush = CreateSolidBrush(COLORREF(0x00F8B8D3)); // lavender, BGR
        let region = CreateRectRgn(0, 0, 0, 0);
        let mut snip = Snip {
            bright,
            dim,
            back,
            target,
            brush,
            guide_brush,
            region,
            scale: dpi / 96.0,
            mode,
            windows,
            cursor: (at.x - screen.left, at.y - screen.top),
            anchor: None,
            selection: RECT::default(),
        };
        if mode == Mode::Window {
            snip.selection = snip.under(snip.cursor);
        }
        SNIP.set(Some(snip));

        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetForegroundWindow(window);
        let _ = SetFocus(Some(window));
    }
    Ok(())
}

// Windows may switch DND on by itself while our overlay covers the screen
pub fn overlay_recently() -> bool {
    SNIP.with_borrow(Option::is_some) || CLOSED.get().is_some_and(|t| t.elapsed().as_secs() < 3)
}

fn restore() {
    CLOSED.set(Some(Instant::now()));
    if let Some(owner) = OWNER.get() {
        unsafe {
            let _ = ShowWindow(owner, SW_SHOWNOACTIVATE);
        }
    }
}

fn point(lp: LPARAM) -> (i32, i32) {
    (i32::from(lp.0 as i16), i32::from((lp.0 >> 16) as i16))
}

fn paint(window: HWND) {
    let mut ps = PAINTSTRUCT::default();
    unsafe {
        // GetUpdateRgn must run before BeginPaint, which clears the update region
        SNIP.with_borrow(|slot| {
            if let Some(s) = slot {
                GetUpdateRgn(window, s.region, false);
            }
        });
        let screen = BeginPaint(window, &mut ps);
        SNIP.with_borrow(|slot| {
            if let Some(s) = slot {
                SelectClipRgn(s.back.dc, Some(s.region));
                compose(s);
                SelectClipRgn(s.back.dc, None);
                let r = ps.rcPaint;
                let _ = BitBlt(
                    screen,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    Some(s.back.dc),
                    r.left,
                    r.top,
                    SRCCOPY,
                );
            }
        });
        let _ = EndPaint(window, &ps);
    }
}

fn compose(s: &Snip) {
    let (w, h) = (s.back.w, s.back.h);
    unsafe {
        let _ = BitBlt(s.back.dc, 0, 0, w, h, Some(s.dim.dc), 0, 0, SRCCOPY);
        if s.selected() {
            let r = s.selection;
            let _ = BitBlt(
                s.back.dc,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                Some(s.bright.dc),
                r.left,
                r.top,
                SRCCOPY,
            );
        }
        if let Some(lines) = s.guides() {
            for line in lines {
                FillRect(s.back.dc, &line, s.guide_brush);
            }
        }
        if let Some(l) = s.loupe() {
            let radius = s.px(28.0);
            let clip = CreateRoundRectRgn(l.left, l.top, l.right, l.bottom, radius, radius);
            let saved = SaveDC(s.back.dc);
            ExtSelectClipRgn(s.back.dc, Some(clip), RGN_AND);
            SetStretchBltMode(s.back.dc, COLORONCOLOR); // crisp pixels
            let _ = StretchBlt(
                s.back.dc,
                l.left,
                l.top,
                l.right - l.left,
                l.bottom - l.top,
                Some(s.bright.dc),
                s.cursor.0 - ZOOM_SRC / 2,
                s.cursor.1 - ZOOM_SRC / 2,
                ZOOM_SRC,
                ZOOM_SRC,
                SRCCOPY,
            );
            let _ = RestoreDC(s.back.dc, saved);
            let _ = DeleteObject(clip.into());
        }
        chrome(s);
    }
}

// The anti-aliased parts: border, handles, badges
fn chrome(s: &Snip) {
    FONTS.with(|cell| {
        let Some(fonts) = cell.get_or_init(|| Fonts::new().ok()) else {
            return;
        };
        let dip = |v: i32| v as f32 / s.scale;
        let area = |r: RECT| D2D_RECT_F {
            left: dip(r.left),
            top: dip(r.top),
            right: dip(r.right),
            bottom: dip(r.bottom),
        };
        let fill = |x: f32, y: f32, w: f32, h: f32, radius: f32, color: u32, a: f32| unsafe {
            s.brush.SetColor(&rgba(color, a));
            s.target
                .FillRoundedRectangle(&rounded(x, y, w, h, radius), &s.brush);
        };
        let outline = |r: RECT, radius: f32, color: u32, a: f32, width: f32| unsafe {
            s.brush.SetColor(&rgba(color, a));
            let d = area(r);
            let shape = rounded(d.left, d.top, d.right - d.left, d.bottom - d.top, radius);
            s.target.DrawRoundedRectangle(&shape, &s.brush, width, None);
        };
        let pill = |r: RECT, label: &[u16]| unsafe {
            let d = area(r);
            let (w, h) = (d.right - d.left, d.bottom - d.top);
            fill(d.left, d.top, w, h, h / 2.0, 0x1E1B24, 0.94);
            outline(r, h / 2.0, 0xFFFFFF, 0.12, 1.0);
            s.brush.SetColor(&rgba(0xFFF6FA, 1.0));
            s.target.DrawText(
                label,
                &fonts.body,
                &d,
                &s.brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        };

        unsafe {
            let bounds = rect(0, 0, s.back.w, s.back.h);
            if s.target.BindDC(s.back.dc, &bounds).is_err() {
                return;
            }
            s.target.BeginDraw();
        }

        if s.selected() {
            let r = s.selection;
            outline(r, 0.0, 0xFFFFFF, 0.9, 1.5);
            let d = area(r);
            let len = 16.0_f32
                .min((d.right - d.left) / 2.0)
                .min((d.bottom - d.top) / 2.0);
            // L shaped corner handles
            for (x, sx) in [(d.left, 1.0_f32), (d.right, -1.0)] {
                for (y, sy) in [(d.top, 1.0_f32), (d.bottom, -1.0)] {
                    let across = x.min(x + len * sx) - 2.0;
                    let down = y.min(y + len * sy) - 2.0;
                    fill(across, y - 2.0, len + 4.0, 4.0, 2.0, 0xD8BBFF, 1.0);
                    fill(x - 2.0, down, 4.0, len + 4.0, 2.0, 0xD8BBFF, 1.0);
                }
            }
        }
        if let Some(r) = s.badge() {
            let size = format!(
                "{} × {}",
                s.selection.right - s.selection.left,
                s.selection.bottom - s.selection.top
            );
            pill(r, &utf16(&size));
        }
        if let Some(l) = s.loupe() {
            outline(l, 14.0, 0xFFFFFF, 0.85, 2.0);
            let d = area(l);
            let cell = LOUPE / ZOOM_SRC as f32;
            let mid = (d.left + LOUPE / 2.0, d.top + LOUPE / 2.0);
            let center = rect(
                s.px(mid.0 - cell / 2.0),
                s.px(mid.1 - cell / 2.0),
                s.px(cell),
                s.px(cell),
            );
            outline(center, 1.0, 0xD8BBFF, 1.0, 1.5);
        }
        if let Some(r) = s.hint() {
            const HINT_WIN: PCWSTR = w!("Click a window to capture  ·  Esc to cancel");
            const HINT_AREA: PCWSTR = w!("Drag to select  ·  Space to move  ·  Esc to cancel");
            let label = unsafe {
                if s.mode == Mode::Window {
                    HINT_WIN.as_wide()
                } else {
                    HINT_AREA.as_wide()
                }
            };
            pill(r, label);
        }

        unsafe {
            let _ = s.target.EndDraw(None, None);
        }
    });
}

// Changes the overlay and repaints what moved
fn update(window: HWND, change: impl FnOnce(&mut Snip)) {
    let dirty = SNIP.with_borrow_mut(|slot| {
        let s = slot.as_mut()?;
        let old = s.dirty();
        change(s);
        Some((old, s.dirty()))
    });
    let Some((old, new)) = dirty else { return };
    for r in old.iter().chain(&new) {
        unsafe {
            let _ = InvalidateRect(Some(window), Some(r), false);
        }
    }
}

fn close(window: HWND) {
    unsafe {
        let _ = ReleaseCapture();
        let _ = DestroyWindow(window);
    }
    restore();
}

unsafe extern "system" fn proc(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => paint(window),
        WM_LBUTTONDOWN => {
            update(window, |s| {
                s.cursor = point(lp);
                s.anchor = Some(s.cursor);
            });
            unsafe {
                SetCapture(window);
            }
        }
        WM_MOUSEMOVE => update(window, |s| {
            let (x, y) = point(lp);
            let (px, py) = s.cursor;
            s.cursor = (x, y);
            if s.mode == Mode::Window {
                s.selection = s.under(s.cursor);
                return;
            }
            let Some((mut ax, mut ay)) = s.anchor else {
                return;
            };
            // hold Space to move the whole selection
            if unsafe { GetKeyState(i32::from(VK_SPACE.0)) } < 0 {
                (ax, ay) = (ax + x - px, ay + y - py);
                s.anchor = Some((ax, ay));
            }
            s.selection = RECT {
                left: ax.min(x).max(0),
                top: ay.min(y).max(0),
                right: ax.max(x).min(s.back.w),
                bottom: ay.max(y).min(s.back.h),
            };
        }),
        WM_LBUTTONUP => {
            if SNIP.with_borrow(|s| s.as_ref().is_some_and(|s| s.anchor.is_some())) {
                // taken out first: destroying the window sends more messages
                if let Some(mut s) = SNIP.take() {
                    close(window);
                    // a plain click in area mode cancels
                    if s.selected() {
                        let r = s.selection;
                        deliver(&mut s.bright, r);
                    }
                }
            }
        }
        WM_KEYDOWN if wp.0 == usize::from(VK_ESCAPE.0) => {
            SNIP.take();
            close(window);
        }
        WM_RBUTTONUP | WM_CLOSE => {
            SNIP.take();
            close(window);
        }
        _ => return unsafe { DefWindowProcW(window, msg, wp, lp) },
    }
    LRESULT(0)
}

struct SendFrame(Frame);
unsafe impl Send for SendFrame {}

// Full-screen capture: sets alpha in place and reuses the frame without copying a second buffer
fn deliver_full(mut frame: Frame) {
    let (w, h) = (frame.w, frame.h);
    for p in frame.pixels() {
        *p |= 0xFF00_0000;
    }
    let mut flags = if copy_to_clipboard(frame.pixels(), w, h).is_ok() {
        COPIED
    } else {
        0
    };
    let Some(owner) = OWNER.get() else { return };
    let owner = owner.0 as isize;
    let frame = SendFrame(frame);
    std::thread::spawn(move || {
        let mut frame = frame;
        match save_png(frame.0.pixels(), w as u32, h as u32) {
            Ok(()) => flags |= SAVED,
            Err(e) => eprintln!("screenshot not saved: {e}"),
        }
        post(HWND(owner as *mut c_void), flags, w, h);
    });
}

// Crops, copies to the clipboard, saves a PNG in the background, then reports
fn deliver(frame: &mut Frame, r: RECT) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let stride = frame.w as usize;
    let mut pixels = Vec::with_capacity((w * h) as usize);
    for row in r.top..r.bottom {
        let start = row as usize * stride + r.left as usize;
        pixels.extend(
            frame.pixels()[start..start + w as usize]
                .iter()
                .map(|p| p | 0xFF00_0000),
        );
    }
    let mut flags = if copy_to_clipboard(&pixels, w, h).is_ok() {
        COPIED
    } else {
        0
    };
    let Some(owner) = OWNER.get() else { return };
    let owner = owner.0 as isize;
    std::thread::spawn(move || {
        match save_png(&pixels, w as u32, h as u32) {
            Ok(()) => flags |= SAVED,
            Err(e) => eprintln!("screenshot not saved: {e}"),
        }
        post(HWND(owner as *mut c_void), flags, w, h);
    });
}

fn copy_to_clipboard(pixels: &[u32], w: i32, h: i32) -> Result<()> {
    let head = size_of::<BITMAPINFOHEADER>();
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, head + pixels.len() * 4)?;
        let data = GlobalLock(memory).cast::<u8>();
        if data.is_null() {
            let _ = GlobalFree(Some(memory));
            return Err(windows::core::Error::from_win32());
        }
        data.cast::<BITMAPINFOHEADER>()
            .write_unaligned(header(w, h));
        // the clipboard wants rows bottom-up
        for (i, row) in pixels.chunks_exact(w as usize).rev().enumerate() {
            std::ptr::copy_nonoverlapping(
                row.as_ptr().cast::<u8>(),
                data.add(head + i * w as usize * 4),
                w as usize * 4,
            );
        }
        let _ = GlobalUnlock(memory);
        let result = OpenClipboard(OWNER.get()).and_then(|()| {
            let set = EmptyClipboard()
                .and_then(|()| SetClipboardData(u32::from(CF_DIB.0), Some(HANDLE(memory.0))));
            let _ = CloseClipboard();
            set.map(|_| ())
        });
        if result.is_err() {
            let _ = GlobalFree(Some(memory));
        }
        result
    }
}

fn save_png(pixels: &[u32], w: u32, h: u32) -> std::result::Result<(), Box<dyn std::error::Error>> {
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let bytes =
        unsafe { std::slice::from_raw_parts(pixels.as_ptr().cast::<u8>(), pixels.len() * 4) };

    let stream = InMemoryRandomAccessStream::new()?;
    let encoder = BitmapEncoder::CreateAsync(BitmapEncoder::PngEncoderId()?, &stream)?.get()?;
    encoder.SetPixelData(
        BitmapPixelFormat::Bgra8,
        BitmapAlphaMode::Ignore,
        w,
        h,
        96.0,
        96.0,
        bytes,
    )?;
    encoder.FlushAsync()?.get()?;

    let size = stream.Size()? as u32;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    reader.LoadAsync(size)?.get()?;
    let mut png = vec![0; size as usize];
    reader.ReadBytes(&mut png)?;

    let pictures = unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None)?;
        let text = path.to_string();
        CoTaskMemFree(Some(path.0 as *const c_void));
        text?
    };
    let folder = std::path::Path::new(&pictures).join("Screenshots");
    std::fs::create_dir_all(&folder)?;
    let t = unsafe { GetLocalTime() };
    let name = format!(
        "Belovyn {}-{:02}-{:02} {:02}.{:02}.{:02}.{:03}.png",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    );
    std::fs::write(folder.join(name), png)?;
    Ok(())
}
