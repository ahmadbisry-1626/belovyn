use std::cell::{Cell, RefCell};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::DwmFlush, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::VK_ESCAPE, WindowsAndMessaging::*},
    },
    core::{Result, w},
};

const CELLS: i32 = 11; // source pixels across the magnifier

// A frozen picture of every screen, plus a buffer to compose frames without flicker
#[derive(Clone, Copy)]
struct Shot {
    dc: HDC,
    back: HDC,
    bitmaps: [HBITMAP; 2],
    width: i32,
    height: i32,
    zoom: i32,
}

thread_local! {
    static OWNER: Cell<isize> = const { Cell::new(0) };
    static OVERLAY: Cell<isize> = const { Cell::new(0) };
    static SHOT: RefCell<Option<Shot>> = const { RefCell::new(None) };
    static CURSOR: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
}

pub fn init(owner: HWND) {
    OWNER.set(owner.0 as isize);
}

fn owner() -> HWND {
    HWND(OWNER.get() as *mut _)
}

pub fn start() {
    if OVERLAY.get() == 0 {
        if let Err(e) = open() {
            eprintln!("eyedropper failed: {e}");
        }
    }
}

fn open() -> Result<()> {
    unsafe {
        let (left, top) = (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
        );
        let width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let height = GetSystemMetrics(SM_CYVIRTUALSCREEN);

        // keep the island out of the picture
        let _ = ShowWindow(owner(), SW_HIDE);
        let _ = DwmFlush();
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let back = CreateCompatibleDC(Some(screen));
        let bitmaps = [
            CreateCompatibleBitmap(screen, width, height),
            CreateCompatibleBitmap(screen, width, height),
        ];
        SelectObject(dc, bitmaps[0].into());
        SelectObject(back, bitmaps[1].into());
        let copied = BitBlt(dc, 0, 0, width, height, Some(screen), left, top, SRCCOPY);
        ReleaseDC(None, screen);
        let _ = ShowWindow(owner(), SW_SHOWNOACTIVATE);

        let zoom = (12 * GetDpiForWindow(owner()) as i32 + 48) / 96;
        SHOT.set(Some(Shot {
            dc,
            back,
            bitmaps,
            width,
            height,
            zoom,
        }));
        if let Err(e) = copied {
            release();
            return Err(e);
        }

        let mut cursor = POINT::default();
        GetCursorPos(&mut cursor)?;
        CURSOR.set((cursor.x - left, cursor.y - top));

        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(overlay_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_CROSS)?,
            lpszClassName: w!("BelovynDropper"),
            ..Default::default()
        };
        RegisterClassW(&class); // fails harmlessly the second time
        let overlay = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class.lpszClassName,
            w!("Eyedropper"),
            WS_POPUP | WS_VISIBLE,
            left,
            top,
            width,
            height,
            None,
            None,
            Some(instance),
            None,
        )?;
        OVERLAY.set(overlay.0 as isize);
        let _ = SetForegroundWindow(overlay);
    }
    Ok(())
}

fn release() {
    if let Some(shot) = SHOT.take() {
        unsafe {
            let _ = DeleteDC(shot.dc);
            let _ = DeleteDC(shot.back);
            for bitmap in shot.bitmaps {
                let _ = DeleteObject(bitmap.into());
            }
        }
    }
}

// Where the magnifier box goes: beside the cursor, flipped near an edge
fn loupe(shot: &Shot, (x, y): (i32, i32)) -> RECT {
    let size = CELLS * shot.zoom;
    let label = shot.zoom * 2;
    let gap = shot.zoom * 2;
    let left = if x + gap + size > shot.width {
        x - gap - size
    } else {
        x + gap
    };
    let top = if y + gap + size + label > shot.height {
        y - gap - size - label
    } else {
        y + gap
    };
    RECT {
        left,
        top,
        right: left + size,
        bottom: top + size + label,
    }
}

// "#RRGGBB" under the cursor, plus the raw color
fn color(shot: &Shot, (x, y): (i32, i32)) -> (String, COLORREF) {
    let raw = unsafe { GetPixel(shot.dc, x, y) };
    let [r, g, b, _] = raw.0.to_le_bytes();
    (format!("#{r:02X}{g:02X}{b:02X}"), raw)
}

unsafe fn fill(dc: HDC, rect: RECT, color: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(dc, &rect, brush);
        let _ = DeleteObject(brush.into());
    }
}

unsafe fn paint(hwnd: HWND, shot: &Shot) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let area = ps.rcPaint;
        let (w, h) = (area.right - area.left, area.bottom - area.top);
        let back = shot.back;
        let _ = BitBlt(
            back,
            area.left,
            area.top,
            w,
            h,
            Some(shot.dc),
            area.left,
            area.top,
            SRCCOPY,
        );

        let cursor = CURSOR.get();
        let frame = loupe(shot, cursor);
        let size = CELLS * shot.zoom;
        let view = RECT {
            bottom: frame.top + size,
            ..frame
        };
        fill(back, view, COLORREF(0));
        SetStretchBltMode(back, COLORONCOLOR); // hard pixel edges
        let _ = StretchBlt(
            back,
            view.left,
            view.top,
            size,
            size,
            Some(shot.dc),
            cursor.0 - CELLS / 2,
            cursor.1 - CELLS / 2,
            CELLS,
            CELLS,
            SRCCOPY,
        );

        // outline the pixel that gets picked, and the box itself
        let middle = CELLS / 2 * shot.zoom;
        let pixel = RECT {
            left: view.left + middle,
            top: view.top + middle,
            right: view.left + middle + shot.zoom,
            bottom: view.top + middle + shot.zoom,
        };
        let white = HBRUSH(GetStockObject(WHITE_BRUSH).0);
        FrameRect(back, &pixel, white);

        let (hex, raw) = color(shot, cursor);
        let bar = RECT {
            top: view.bottom,
            ..frame
        };
        fill(back, bar, COLORREF(0x111111));
        let pad = shot.zoom / 2;
        let swatch = RECT {
            left: bar.left + pad,
            top: bar.top + pad,
            right: bar.left + pad + shot.zoom,
            bottom: bar.bottom - pad,
        };
        fill(back, swatch, raw);
        SetBkMode(back, TRANSPARENT);
        SetTextColor(back, COLORREF(0xFFFFFF));
        let font = CreateFontW(
            -(shot.zoom * 5 / 4),
            0,
            0,
            0,
            600,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI"),
        );
        let old = SelectObject(back, font.into());
        let text: Vec<u16> = hex.encode_utf16().collect();
        let _ = TextOutW(back, swatch.right + pad, bar.top + pad / 2, &text);
        SelectObject(back, old);
        let _ = DeleteObject(font.into());
        FrameRect(back, &frame, white);

        let _ = BitBlt(
            dc,
            area.left,
            area.top,
            w,
            h,
            Some(back),
            area.left,
            area.top,
            SRCCOPY,
        );
        let _ = EndPaint(hwnd, &ps);
    }
}

fn pick(shot: &Shot) {
    let (hex, _) = color(shot, CURSOR.get());
    crate::clipboard::copy(&hex);
    crate::notifs::announce(&hex, "Color copied");
    unsafe {
        let _ = PostMessageW(Some(owner()), crate::notifs::WM_NOTIF, WPARAM(0), LPARAM(0));
    }
}

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let shot = SHOT.with_borrow(|s| *s);
    unsafe {
        match (msg, shot) {
            (WM_PAINT, Some(shot)) => paint(hwnd, &shot),
            (WM_MOUSEMOVE, Some(shot)) => {
                let next = (i32::from(lp.0 as i16), i32::from((lp.0 >> 16) as i16));
                // repaint only where the magnifier was and where it goes
                let _ = InvalidateRect(Some(hwnd), Some(&loupe(&shot, CURSOR.get())), false);
                let _ = InvalidateRect(Some(hwnd), Some(&loupe(&shot, next)), false);
                CURSOR.set(next);
            }
            (WM_LBUTTONUP, Some(shot)) => {
                pick(&shot);
                let _ = DestroyWindow(hwnd);
            }
            (WM_RBUTTONUP, _) => {
                let _ = DestroyWindow(hwnd);
            }
            (WM_KEYDOWN, _) if wp.0 == usize::from(VK_ESCAPE.0) => {
                let _ = DestroyWindow(hwnd);
            }
            // Alt+Tab away cancels, so the overlay can't get stuck
            (WM_ACTIVATE, _) if wp.0 & 0xffff == 0 => {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            (WM_DESTROY, _) => {
                OVERLAY.set(0);
                release();
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    LRESULT(0)
}
