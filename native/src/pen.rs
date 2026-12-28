use std::cell::Cell;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, Result, w},
};

const COLORS: [u32; 4] = [0xff4545, 0xffd43b, 0x6ee7a0, 0x8bdfff];
const SIZES: [f32; 3] = [2.0, 4.0, 10.0]; // brush radius
const SLOTS: i32 = 11; // grip, 4 colors, 3 sizes, erase, clear, close
const CLEAR: u32 = 0x0100_0000; // alpha 1/255: invisible, but still catches the mouse

// The drawing surface: premultiplied ARGB pixels we paint ourselves
#[derive(Clone, Copy)]
struct Pad {
    dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u32,
    width: i32,
    height: i32,
    scale: f32,
}

thread_local! {
    static OVERLAY: Cell<isize> = const { Cell::new(0) };
    static PAD: Cell<Option<Pad>> = const { Cell::new(None) };
    static LAST: Cell<Option<(f32, f32)>> = const { Cell::new(None) };
    static COLOR: Cell<usize> = const { Cell::new(0) };
    static SIZE: Cell<usize> = const { Cell::new(1) };
    static ERASER: Cell<bool> = const { Cell::new(false) };
}

pub fn start() {
    if OVERLAY.get() == 0 {
        if let Err(e) = open() {
            eprintln!("draw failed: {e}");
        }
    }
}

fn close() {
    let overlay = HWND(OVERLAY.get() as *mut _);
    unsafe {
        let _ = DestroyWindow(overlay); // takes the toolbar with it
    }
}

fn open() -> Result<()> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let cursor = LoadCursorW(None, IDC_CROSS)?;
        let canvas = WNDCLASSW {
            lpfnWndProc: Some(overlay_proc),
            hInstance: instance,
            hCursor: cursor,
            lpszClassName: w!("BelovynDraw"),
            ..Default::default()
        };
        let bar = WNDCLASSW {
            lpfnWndProc: Some(bar_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("BelovynDrawBar"),
            ..Default::default()
        };
        // fail harmlessly the second time
        RegisterClassW(&canvas);
        RegisterClassW(&bar);

        let (width, height) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let overlay = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            canvas.lpszClassName,
            w!("Draw"),
            WS_POPUP,
            0,
            0,
            width,
            height,
            None,
            None,
            Some(instance),
            None,
        )?;
        OVERLAY.set(overlay.0 as isize);
        let scale = GetDpiForWindow(overlay) as f32 / 96.0;

        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top-down
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let dc = CreateCompatibleDC(None);
        SelectObject(dc, bitmap.into());
        let pad = Pad {
            dc,
            bitmap,
            bits: bits.cast(),
            width,
            height,
            scale,
        };
        PAD.set(Some(pad));
        clear(overlay, pad);

        let slot = (44.0 * scale) as i32;
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            bar.lpszClassName,
            PCWSTR::null(),
            WS_POPUP | WS_VISIBLE,
            (width - slot * SLOTS) / 2,
            (24.0 * scale) as i32,
            slot * SLOTS,
            slot,
            Some(overlay), // owned, so it always stays above the drawing
            None,
            Some(instance),
            None,
        )?;
        let _ = ShowWindow(overlay, SW_SHOW);
        let _ = SetForegroundWindow(overlay);
    }
    Ok(())
}

// Push only the changed rectangle to the screen
fn present(hwnd: HWND, pad: Pad, dirty: RECT) {
    let size = windows::Win32::Foundation::SIZE {
        cx: pad.width,
        cy: pad.height,
    };
    let origin = POINT::default();
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
        ..Default::default()
    };
    let info = UPDATELAYEREDWINDOWINFO {
        cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
        psize: &size,
        hdcSrc: pad.dc,
        pptSrc: &origin,
        pblend: &blend,
        dwFlags: ULW_ALPHA,
        prcDirty: &dirty,
        ..Default::default()
    };
    unsafe {
        let _ = UpdateLayeredWindowIndirect(hwnd, &info);
    }
}

fn clear(hwnd: HWND, pad: Pad) {
    unsafe {
        let len = (pad.width * pad.height) as usize;
        std::slice::from_raw_parts_mut(pad.bits, len).fill(CLEAR);
    }
    present(
        hwnd,
        pad,
        RECT {
            left: 0,
            top: 0,
            right: pad.width,
            bottom: pad.height,
        },
    );
}

// A round-capped, antialiased line from a to b
fn stroke(hwnd: HWND, pad: Pad, a: (f32, f32), b: (f32, f32)) {
    let erase = ERASER.get();
    let radius = SIZES[SIZE.get()] * pad.scale * if erase { 4.0 } else { 1.0 };
    let color = COLORS[COLOR.get()];
    let reach = radius + 1.0;
    let area = RECT {
        left: ((a.0.min(b.0) - reach) as i32).max(0),
        top: ((a.1.min(b.1) - reach) as i32).max(0),
        right: ((a.0.max(b.0) + reach) as i32 + 1).min(pad.width),
        bottom: ((a.1.max(b.1) + reach) as i32 + 1).min(pad.height),
    };
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = (dx * dx + dy * dy).max(f32::EPSILON);
    let pixels =
        unsafe { std::slice::from_raw_parts_mut(pad.bits, (pad.width * pad.height) as usize) };
    for y in area.top..area.bottom {
        for x in area.left..area.right {
            let (px, py) = (x as f32 - a.0, y as f32 - a.1);
            // distance to the nearest point on the segment
            let t = ((px * dx + py * dy) / length).clamp(0.0, 1.0);
            let distance = (px - dx * t).hypot(py - dy * t);
            let cover = (radius + 0.5 - distance).clamp(0.0, 1.0);
            if cover <= 0.0 {
                continue;
            }
            let pixel = &mut pixels[(y * pad.width + x) as usize];
            if erase {
                *pixel = CLEAR;
                continue;
            }
            let old = pixel.to_le_bytes();
            let new = [color & 0xff, (color >> 8) & 0xff, (color >> 16) & 0xff, 255];
            *pixel = u32::from_le_bytes(std::array::from_fn(|i| {
                (new[i] as f32 * cover + old[i] as f32 * (1.0 - cover)) as u8
            }));
        }
    }
    present(hwnd, pad, area);
}

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let point = (f32::from(lp.0 as i16), f32::from((lp.0 >> 16) as i16));
    unsafe {
        match (msg, PAD.get()) {
            (WM_LBUTTONDOWN, Some(pad)) => {
                SetCapture(hwnd);
                LAST.set(Some(point));
                stroke(hwnd, pad, point, point);
            }
            (WM_MOUSEMOVE, Some(pad)) => {
                if let Some(last) = LAST.get() {
                    stroke(hwnd, pad, last, point);
                    LAST.set(Some(point));
                }
            }
            (WM_LBUTTONUP, _) => {
                let _ = ReleaseCapture();
            }
            // ends the stroke, also if something else steals the mouse
            (WM_CAPTURECHANGED, _) => LAST.set(None),
            (WM_KEYDOWN, _) if wp.0 == usize::from(VK_ESCAPE.0) => close(),
            (WM_DESTROY, pad) => {
                if let Some(pad) = pad {
                    let _ = DeleteDC(pad.dc);
                    let _ = DeleteObject(pad.bitmap.into());
                }
                PAD.set(None);
                LAST.set(None);
                OVERLAY.set(0);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    LRESULT(0)
}

// 0xRRGGBB to GDI's 0x00BBGGRR
fn rgb(color: u32) -> COLORREF {
    COLORREF(color.swap_bytes() >> 8)
}

unsafe fn paint_bar(hwnd: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut area = RECT::default();
        let _ = GetClientRect(hwnd, &mut area);
        let slot = area.bottom;

        let fill = |rect: RECT, color: u32| {
            let brush = CreateSolidBrush(rgb(color));
            FillRect(dc, &rect, brush);
            let _ = DeleteObject(brush.into());
        };
        let dot = |i: i32, radius: i32, color: u32| {
            let (x, y) = (slot * i + slot / 2, slot / 2);
            let brush = CreateSolidBrush(rgb(color));
            let old = SelectObject(dc, brush.into());
            let pen = SelectObject(dc, GetStockObject(NULL_PEN));
            let _ = Ellipse(dc, x - radius, y - radius, x + radius, y + radius);
            SelectObject(dc, pen);
            SelectObject(dc, old);
            let _ = DeleteObject(brush.into());
        };
        let label = |i: i32, text: &str| {
            let mut rect = RECT {
                left: slot * i,
                top: 0,
                right: slot * (i + 1),
                bottom: slot,
            };
            let mut text: Vec<u16> = text.encode_utf16().collect();
            DrawTextW(
                dc,
                &mut text,
                &mut rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        };

        fill(area, 0x1b1b1b);
        // highlight the chosen color or eraser, and the chosen size
        let tool = if ERASER.get() {
            8
        } else {
            1 + COLOR.get() as i32
        };
        for i in [tool, 5 + SIZE.get() as i32] {
            fill(
                RECT {
                    left: slot * i + 3,
                    top: 3,
                    right: slot * (i + 1) - 3,
                    bottom: slot - 3,
                },
                0x3a3a3a,
            );
        }
        let font = CreateFontW(
            -(slot * 15 / 44),
            0,
            0,
            0,
            400,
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
        let old = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, rgb(0xdddddd));
        label(0, "≡");
        for (i, color) in COLORS.iter().enumerate() {
            dot(1 + i as i32, slot / 5, *color);
        }
        for (i, _) in SIZES.iter().enumerate() {
            dot(5 + i as i32, slot / 16 + i as i32 * slot / 16 + 1, 0xdddddd);
        }
        label(8, "Erase");
        label(9, "Clear");
        label(10, "×");
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
        let _ = EndPaint(hwnd, &ps);
    }
}

unsafe extern "system" fn bar_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let mut area = RECT::default();
        let _ = GetClientRect(hwnd, &mut area);
        let slot = area.bottom.max(1);
        match msg {
            WM_PAINT => paint_bar(hwnd),
            // the grip slot drags the toolbar like a title bar
            WM_NCHITTEST => {
                let mut point = POINT {
                    x: i32::from(lp.0 as i16),
                    y: i32::from((lp.0 >> 16) as i16),
                };
                let _ = ScreenToClient(hwnd, &mut point);
                let hit = if point.x < slot { HTCAPTION } else { HTCLIENT };
                return LRESULT(hit as isize);
            }
            WM_LBUTTONUP => {
                let i = i32::from(lp.0 as i16) / slot;
                match i {
                    1..=4 => {
                        COLOR.set(i as usize - 1);
                        ERASER.set(false);
                    }
                    5..=7 => SIZE.set(i as usize - 5),
                    8 => ERASER.set(true),
                    9 => {
                        if let Some(pad) = PAD.get() {
                            clear(HWND(OVERLAY.get() as *mut _), pad);
                        }
                    }
                    10 => {
                        close();
                        return LRESULT(0);
                    }
                    _ => {}
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            WM_KEYDOWN if wp.0 == usize::from(VK_ESCAPE.0) => close(),
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    LRESULT(0)
}
