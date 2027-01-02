use crate::ui::{rgba, rounded, utf16};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Instant,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dwm::DwmFlush,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::*,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{Result, w},
};
use windows_numerics::{Matrix3x2, Vector2};

// logical sizes
const BOX_W: f32 = 190.0;
const BOX_H: f32 = 220.0;
const RADIUS: f32 = 74.0;
const OFFSET: f32 = 20.0;
const FORMATS: [&str; 3] = ["HEX", "RGB", "HSL"];

// A frozen picture of every screen, a buffer against flicker, and the drawing tools
struct Shot {
    dc: HDC,
    back: HDC,
    bitmaps: [HBITMAP; 2],
    width: i32,
    height: i32,
    scale: f32,
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    big: IDWriteTextFormat,
    small: IDWriteTextFormat,
}

impl Drop for Shot {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteDC(self.back);
            for bitmap in self.bitmaps {
                let _ = DeleteObject(bitmap.into());
            }
        }
    }
}

thread_local! {
    static OWNER: Cell<isize> = const { Cell::new(0) };
    static OVERLAY: Cell<isize> = const { Cell::new(0) };
    static SHOT: RefCell<Option<Rc<Shot>>> = const { RefCell::new(None) };
    static CURSOR: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
    static CELLS: Cell<i32> = const { Cell::new(15) }; // pixels across, always odd
    static FORMAT: Cell<usize> = const { Cell::new(0) };
    static CLOSED: Cell<Option<Instant>> = const { Cell::new(None) };
}

// Windows may switch DND on by itself while our overlay covers the screen
pub fn overlay_recently() -> bool {
    OVERLAY.get() != 0 || CLOSED.get().is_some_and(|t| t.elapsed().as_secs() < 3)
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
            SHOT.take();
        }
    }
}

fn capture(left: i32, top: i32, width: i32, height: i32) -> Result<Shot> {
    unsafe {
        // the island stays on screen, it is only left out of the picture
        let _ = SetWindowDisplayAffinity(owner(), WDA_EXCLUDEFROMCAPTURE);
        let _ = DwmFlush();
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
        let _ = SetWindowDisplayAffinity(owner(), WDA_NONE);

        thread_local! {
            static D2D: std::cell::OnceCell<Option<ID2D1Factory>> = const { std::cell::OnceCell::new() };
            static DWRITE: std::cell::OnceCell<Option<IDWriteFactory>> = const { std::cell::OnceCell::new() };
        }
        let factory = D2D
            .with(|c| {
                c.get_or_init(|| D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok())
                    .clone()
            })
            .ok_or_else(windows::core::Error::from_win32)?;
        let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        })?;
        let brush = target.CreateSolidColorBrush(&rgba(0xFFFFFF, 1.0), None)?;

        let scale = GetDpiForWindow(owner()) as f32 / 96.0;
        let dwrite = DWRITE
            .with(|c| {
                c.get_or_init(|| DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok())
                    .clone()
            })
            .ok_or_else(windows::core::Error::from_win32)?;
        let format = |weight, size: f32| {
            dwrite.CreateTextFormat(
                w!("Segoe UI"),
                None::<&IDWriteFontCollection>,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size * scale,
                w!("en-us"),
            )
        };

        let shot = Shot {
            dc,
            back,
            bitmaps,
            width,
            height,
            scale,
            target,
            brush,
            big: format(DWRITE_FONT_WEIGHT_SEMI_BOLD, 14.0)?,
            small: format(DWRITE_FONT_WEIGHT_NORMAL, 10.5)?,
        };
        copied?;
        Ok(shot)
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
        SHOT.set(Some(Rc::new(capture(left, top, width, height)?)));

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
        let _ = UpdateWindow(overlay); // paint right away, no blank frame
        let _ = SetForegroundWindow(overlay);
    }
    Ok(())
}

// Where the magnifier goes: beside the cursor, flipped near an edge
fn loupe(shot: &Shot, (x, y): (i32, i32)) -> RECT {
    let px = |v: f32| (v * shot.scale).round() as i32;
    let (w, h, gap) = (px(BOX_W), px(BOX_H), px(OFFSET));
    let left = if x + gap + w > shot.width {
        x - gap - w
    } else {
        x + gap
    };
    let top = if y + gap + h > shot.height {
        y - gap - h
    } else {
        y + gap
    };
    RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

fn rgb(shot: &Shot, x: i32, y: i32) -> [u8; 3] {
    let raw = unsafe { GetPixel(shot.dc, x, y) }.0;
    if raw == u32::MAX {
        return [30, 27, 36]; // off screen
    }
    let [r, g, b, _] = raw.to_le_bytes();
    [r, g, b]
}

fn describe([r, g, b]: [u8; 3]) -> String {
    match FORMAT.get() {
        1 => format!("rgb({r}, {g}, {b})"),
        2 => {
            let [r, g, b] = [r, g, b].map(|c| f32::from(c) / 255.0);
            let (max, min) = (r.max(g).max(b), r.min(g).min(b));
            let (l, d) = ((max + min) / 2.0, max - min);
            let s = if d == 0.0 {
                0.0
            } else {
                d / (1.0 - (2.0 * l - 1.0).abs())
            };
            let h = if d == 0.0 {
                0.0
            } else if max == r {
                ((g - b) / d).rem_euclid(6.0)
            } else if max == g {
                (b - r) / d + 2.0
            } else {
                (r - g) / d + 4.0
            };
            format!("hsl({:.0}, {:.0}%, {:.0}%)", h * 60.0, s * 100.0, l * 100.0)
        }
        _ => format!("#{r:02X}{g:02X}{b:02X}"),
    }
}

unsafe fn draw_loupe(shot: &Shot, frame: &RECT) -> Result<()> {
    unsafe {
        let s = shot.scale;
        let (target, brush) = (&shot.target, &shot.brush);
        let (x, y) = CURSOR.get();
        let cells = CELLS.get();

        let mut pixels = Vec::with_capacity((cells * cells * 4) as usize);
        for row in 0..cells {
            for col in 0..cells {
                let [r, g, b] = rgb(shot, x + col - cells / 2, y + row - cells / 2);
                pixels.extend([b, g, r, 255]);
            }
        }

        target.BindDC(shot.back, frame)?;
        target.BeginDraw();
        target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

        let bitmap = target.CreateBitmap(
            D2D_SIZE_U {
                width: cells as u32,
                height: cells as u32,
            },
            Some(pixels.as_ptr().cast()),
            cells as u32 * 4,
            &D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: 96.0,
                dpiY: 96.0,
            },
        )?;
        let zoom = target.CreateBitmapBrush(
            &bitmap,
            Some(&D2D1_BITMAP_BRUSH_PROPERTIES {
                interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                ..Default::default()
            }),
            None,
        )?;

        let (cx, cy, r) = (BOX_W / 2.0 * s, (RADIUS + 6.0) * s, RADIUS * s);
        let cell = r * 2.0 / cells as f32;
        zoom.SetTransform(&Matrix3x2 {
            M11: cell,
            M12: 0.0,
            M21: 0.0,
            M22: cell,
            M31: cx - r,
            M32: cy - r,
        });
        let circle = |radius: f32| D2D1_ELLIPSE {
            point: Vector2 { X: cx, Y: cy },
            radiusX: radius,
            radiusY: radius,
        };
        target.FillEllipse(&circle(r), &zoom);

        // dark outer edge and white ring, readable on any background
        brush.SetColor(&rgba(0x1E1B24, 0.55));
        target.DrawEllipse(&circle(r + 4.0 * s), brush, 2.0 * s, None);
        brush.SetColor(&rgba(0xFFFFFF, 1.0));
        target.DrawEllipse(&circle(r + 1.5 * s), brush, 3.0 * s, None);

        // the pixel being picked
        let half = cell / 2.0;
        let mark = |grow: f32| D2D_RECT_F {
            left: cx - half - grow,
            top: cy - half - grow,
            right: cx + half + grow,
            bottom: cy + half + grow,
        };
        brush.SetColor(&rgba(0x1E1B24, 0.8));
        target.DrawRectangle(&mark(1.5 * s), brush, s, None);
        brush.SetColor(&rgba(0xFFFFFF, 1.0));
        target.DrawRectangle(&mark(0.5 * s), brush, s, None);

        // color card
        let top = cy + r + 14.0 * s;
        let card = rounded(12.0 * s, top, (BOX_W - 24.0) * s, 48.0 * s, 16.0 * s);
        brush.SetColor(&rgba(0x1E1B24, 1.0));
        target.FillRoundedRectangle(&card, brush);
        brush.SetColor(&rgba(0xD8BBFF, 0.3));
        target.DrawRoundedRectangle(&card, brush, s, None);

        let color = rgb(shot, x, y);
        let [red, green, blue] = color.map(u32::from);
        let swatch = D2D1_ELLIPSE {
            point: Vector2 {
                X: 34.0 * s,
                Y: top + 24.0 * s,
            },
            radiusX: 13.0 * s,
            radiusY: 13.0 * s,
        };
        brush.SetColor(&rgba(red << 16 | green << 8 | blue, 1.0));
        target.FillEllipse(&swatch, brush);
        brush.SetColor(&rgba(0xFFFFFF, 0.35));
        target.DrawEllipse(&swatch, brush, s, None);

        let line = |text: &str, format: &IDWriteTextFormat, color: u32, y: f32| {
            brush.SetColor(&rgba(color, 1.0));
            let area = D2D_RECT_F {
                left: 54.0 * s,
                top: top + y * s,
                right: (BOX_W - 14.0) * s,
                bottom: top + (y + 20.0) * s,
            };
            target.DrawText(
                &utf16(text),
                format,
                &area,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        };
        line(&describe(color), &shot.big, 0xFFF6FA, 6.0);
        let hint = format!("{}  \u{B7}  Tab to switch", FORMATS[FORMAT.get()]);
        line(&hint, &shot.small, 0x9A93A8, 25.0);

        target.EndDraw(None, None)
    }
}

unsafe fn paint(hwnd: HWND, shot: &Shot) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let frame = loupe(shot, CURSOR.get());
        let restore = |r: &RECT| {
            let _ = BitBlt(
                shot.back,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                Some(shot.dc),
                r.left,
                r.top,
                SRCCOPY,
            );
        };
        restore(&ps.rcPaint);
        restore(&frame);
        let _ = draw_loupe(shot, &frame);

        let area = ps.rcPaint;
        let _ = BitBlt(
            dc,
            area.left,
            area.top,
            area.right - area.left,
            area.bottom - area.top,
            Some(shot.back),
            area.left,
            area.top,
            SRCCOPY,
        );
        let _ = EndPaint(hwnd, &ps);
    }
}

fn pick(shot: &Shot) {
    let (x, y) = CURSOR.get();
    let value = describe(rgb(shot, x, y));
    crate::clipboard::copy(&value);
    crate::notifs::announce(&value, "Color copied");
    unsafe {
        let _ = PostMessageW(Some(owner()), crate::notifs::WM_NOTIF, WPARAM(0), LPARAM(0));
    }
}

fn redraw(hwnd: HWND, shot: &Shot) {
    unsafe {
        let _ = InvalidateRect(Some(hwnd), Some(&loupe(shot, CURSOR.get())), false);
    }
}

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let shot = SHOT.with_borrow(Clone::clone);
    unsafe {
        match (msg, shot) {
            (WM_PAINT, Some(shot)) => paint(hwnd, &shot),
            (WM_MOUSEMOVE, Some(shot)) => {
                // repaint only where the magnifier was and where it goes
                redraw(hwnd, &shot);
                CURSOR.set((i32::from(lp.0 as i16), i32::from((lp.0 >> 16) as i16)));
                redraw(hwnd, &shot);
            }
            (WM_MOUSEWHEEL, Some(shot)) => {
                let step = if ((wp.0 >> 16) as i16) > 0 { -2 } else { 2 };
                CELLS.set((CELLS.get() + step).clamp(7, 31));
                redraw(hwnd, &shot);
            }
            (WM_KEYDOWN, Some(shot)) => {
                let (dx, dy) = match VIRTUAL_KEY(wp.0 as u16) {
                    VK_LEFT => (-1, 0),
                    VK_RIGHT => (1, 0),
                    VK_UP => (0, -1),
                    VK_DOWN => (0, 1),
                    VK_TAB => {
                        FORMAT.set((FORMAT.get() + 1) % FORMATS.len());
                        redraw(hwnd, &shot);
                        (0, 0)
                    }
                    VK_RETURN => {
                        pick(&shot);
                        let _ = DestroyWindow(hwnd);
                        (0, 0)
                    }
                    VK_ESCAPE => {
                        let _ = DestroyWindow(hwnd);
                        (0, 0)
                    }
                    _ => (0, 0),
                };
                let mut at = POINT::default();
                if (dx, dy) != (0, 0) && GetCursorPos(&mut at).is_ok() {
                    let _ = SetCursorPos(at.x + dx, at.y + dy);
                }
            }
            (WM_LBUTTONUP, Some(shot)) => {
                pick(&shot);
                let _ = DestroyWindow(hwnd);
            }
            (WM_RBUTTONUP, _) => {
                let _ = DestroyWindow(hwnd);
            }
            // Alt+Tab away cancels, so the overlay can't get stuck
            (WM_ACTIVATE, _) if wp.0 & 0xffff == 0 => {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            (WM_DESTROY, _) => {
                CLOSED.set(Some(Instant::now()));
                OVERLAY.set(0);
                SHOT.take();
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    LRESULT(0)
}
