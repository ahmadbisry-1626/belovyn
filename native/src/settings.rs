use crate::{
    banners, prefs, system,
    ui::{Fonts, rgba, rounded, utf16},
};
use std::cell::{Cell, RefCell};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dwm::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::*,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::*, Input::KeyboardAndMouse::VK_ESCAPE, WindowsAndMessaging::*},
    },
    core::{Result, w},
};

pub const WM_SETTINGS: u32 = WM_APP + 22; // tells the island something changed
const WIDTH: f32 = 480.0;
const ROW: f32 = 30.0;
const SEGMENT: f32 = 66.0;
const RIGHT: f32 = WIDTH - 20.0;

struct Row {
    label: &'static str,
    options: Vec<String>, // empty = section header
    selected: usize,      // out of range = plain button
    set: fn(usize),
}

thread_local! {
    static OWNER: Cell<isize> = const { Cell::new(0) };
    static WINDOW: Cell<isize> = const { Cell::new(0) };
    static SCALE: Cell<f32> = const { Cell::new(1.0) };
    static PAINTER: RefCell<Option<(ID2D1DCRenderTarget, Fonts)>> = const { RefCell::new(None) };
}

pub fn start(owner: HWND) {
    OWNER.set(owner.0 as isize);
}

fn owner() -> HWND {
    HWND(OWNER.get() as *mut _)
}

fn row(label: &'static str, options: &[&str], selected: usize, set: fn(usize)) -> Row {
    Row {
        label,
        options: options.iter().map(|s| s.to_string()).collect(),
        selected,
        set,
    }
}

fn header(label: &'static str) -> Row {
    row(label, &[], 0, |_| {})
}

// The whole page: what's shown, what's picked and what a click does
fn rows() -> Vec<Row> {
    const OFF_ON: [&str; 2] = ["Off", "On"];
    const HOVER: [u32; 3] = [0, 150, 400];
    const OFFSET: [u32; 3] = [0, 10, 24];
    const ALERT: [u32; 3] = [3, 5, 8];
    let autostart = system::autostart();
    let screens = system::monitors().len();

    let mut list = prefs::read(|p| {
        let at = |values: [u32; 3], value| values.iter().position(|&v| v == value).unwrap_or(9);
        vec![
            header("General"),
            row("Launch at startup", &OFF_ON, autostart.into(), |i| {
                system::set_autostart(i == 1)
            }),
            row("Time format", &["24h", "12h"], p.hour12.into(), |i| {
                prefs::update(|p| p.hour12 = i == 1)
            }),
            row(
                "Week starts on",
                &["Mon", "Sun"],
                p.sunday_first.into(),
                |i| prefs::update(|p| p.sunday_first = i == 1),
            ),
            row(
                "Alert duration",
                &["3s", "5s", "8s"],
                at(ALERT, p.alert_secs),
                |i| prefs::update(|p| p.alert_secs = ALERT[i]),
            ),
            header("Island"),
            row(
                "Hide in fullscreen apps",
                &OFF_ON,
                p.fullscreen_hide.into(),
                |i| prefs::update(|p| p.fullscreen_hide = i == 1),
            ),
            row(
                "Hover delay",
                &["Instant", "Normal", "Slow"],
                at(HOVER, p.hover_ms),
                |i| prefs::update(|p| p.hover_ms = HOVER[i]),
            ),
            row(
                "Top offset",
                &["Flush", "Normal", "Low"],
                at(OFFSET, p.top_offset),
                |i| prefs::update(|p| p.top_offset = OFFSET[i]),
            ),
            row("Eyes", &["Lively", "Calm", "Still"], p.eyes as usize, |i| {
                prefs::update(|p| p.eyes = i as u32)
            }),
            row("Eye glow", &OFF_ON, p.glow.into(), |i| {
                prefs::update(|p| p.glow = i == 1)
            }),
            row("Animations", &OFF_ON, p.animations.into(), |i| {
                prefs::update(|p| p.animations = i == 1)
            }),
            row("Lyrics in the notch", &OFF_ON, p.lyrics.into(), |i| {
                prefs::update(|p| p.lyrics = i == 1)
            }),
        ]
    });

    let (hide, privacy, muted, screen) =
        prefs::read(|p| (p.hide_popups, p.privacy, p.muted.len(), p.screen));
    if screens > 1 {
        let mut options = vec!["Primary".to_string()];
        options.extend((1..=screens.min(3)).map(|n| n.to_string()));
        list.push(Row {
            label: "Screen",
            options,
            selected: screen as usize,
            set: |i| prefs::update(|p| p.screen = i as u32),
        });
    }
    list.extend([
        header("Notifications"),
        row("Hide Windows popups", &OFF_ON, hide.into(), |i| {
            prefs::update(|p| p.hide_popups = i == 1);
            banners::apply();
        }),
        row(
            "Privacy (hide message text)",
            &OFF_ON,
            privacy.into(),
            |i| prefs::update(|p| p.privacy = i == 1),
        ),
        Row {
            label: "Muted apps",
            options: vec![format!("Unmute {muted}")],
            selected: 9,
            set: |_| prefs::update(|p| p.muted.clear()),
        },
        header(""),
        row("Belovyn", &["Quit"], 9, |_| unsafe {
            let _ = PostMessageW(Some(owner()), WM_CLOSE, WPARAM(0), LPARAM(0));
        }),
    ]);
    list
}

fn options_left(row: &Row) -> f32 {
    RIGHT - SEGMENT * row.options.len() as f32
}

fn draw(target: &ID2D1DCRenderTarget, fonts: &Fonts, height: f32) -> Result<()> {
    unsafe {
        let brush = target.CreateSolidColorBrush(&rgba(0x111111, 1.0), None)?;
        let fill = |rect: D2D1_ROUNDED_RECT, color: u32, opacity: f32| {
            brush.SetColor(&rgba(color, opacity));
            target.FillRoundedRectangle(&rect, &brush);
        };
        let text = |s: &str, format: &IDWriteTextFormat, color: u32, rect: [f32; 4]| {
            let [left, top, right, bottom] = rect;
            brush.SetColor(&rgba(color, 1.0));
            target.DrawText(
                &utf16(s),
                format,
                &D2D_RECT_F {
                    left,
                    top,
                    right,
                    bottom,
                },
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        };
        fill(rounded(0.0, 0.0, WIDTH, height, 0.0), 0x111111, 1.0);

        let mut y = 8.0;
        for row in rows() {
            if row.options.is_empty() {
                text(row.label, &fonts.time, 0x8bdfff, [20.0, y, RIGHT, y + ROW]);
            } else {
                text(row.label, &fonts.label, 0xdddddd, [20.0, y, RIGHT, y + ROW]);
                let left = options_left(&row);
                let width = RIGHT - left;
                fill(
                    rounded(left, y + 3.0, width, ROW - 6.0, 8.0),
                    0xffffff,
                    0.06,
                );
                for (i, option) in row.options.iter().enumerate() {
                    let x = left + SEGMENT * i as f32;
                    if i == row.selected {
                        fill(
                            rounded(x + 2.0, y + 5.0, SEGMENT - 4.0, ROW - 10.0, 6.0),
                            0x8bdfff,
                            0.18,
                        );
                    }
                    let color = if i == row.selected {
                        0x8bdfff
                    } else {
                        0x999999
                    };
                    text(option, &fonts.body, color, [x, y, x + SEGMENT, y + ROW]);
                }
            }
            y += ROW;
        }
    }
    Ok(())
}

fn paint(hwnd: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut area = RECT::default();
        let _ = GetClientRect(hwnd, &mut area);
        PAINTER.with_borrow(|painter| {
            let Some((target, fonts)) = painter else {
                return;
            };
            let scale = SCALE.get();
            if target.BindDC(dc, &area).is_ok() {
                target.SetDpi(96.0 * scale, 96.0 * scale);
                target.BeginDraw();
                if let Err(e) = draw(target, fonts, area.bottom as f32 / scale) {
                    eprintln!("settings draw failed: {e}");
                }
                let _ = target.EndDraw(None, None);
            }
        });
        let _ = EndPaint(hwnd, &ps);
    }
}

fn click(hwnd: HWND, x: f32, y: f32) {
    let index = ((y - 8.0) / ROW).floor();
    if index < 0.0 {
        return;
    }
    let Some(row) = rows().into_iter().nth(index as usize) else {
        return;
    };
    let left = options_left(&row);
    if row.options.is_empty() || !(left..RIGHT).contains(&x) {
        return;
    }
    (row.set)(((x - left) / SEGMENT) as usize);
    unsafe {
        let _ = PostMessageW(Some(owner()), WM_SETTINGS, WPARAM(0), LPARAM(0));
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => paint(hwnd),
        WM_ERASEBKGND => return LRESULT(1),
        WM_LBUTTONUP => {
            let scale = SCALE.get();
            let x = f32::from(lp.0 as i16) / scale;
            let y = f32::from((lp.0 >> 16) as i16) / scale;
            click(hwnd, x, y);
        }
        WM_KEYDOWN if wp.0 == usize::from(VK_ESCAPE.0) => unsafe {
            let _ = DestroyWindow(hwnd);
        },
        WM_DESTROY => WINDOW.set(0),
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

fn painter() -> Result<(ID2D1DCRenderTarget, Fonts)> {
    unsafe {
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            ..Default::default()
        };
        Ok((factory.CreateDCRenderTarget(&props)?, Fonts::new()?))
    }
}

fn create() -> Result<()> {
    if PAINTER.with_borrow(|p| p.is_none()) {
        let painter = painter()?;
        PAINTER.set(Some(painter));
    }
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: crate::tray::app_icon(),
            lpszClassName: w!("BelovynSettings"),
            ..Default::default()
        };
        RegisterClassW(&class); // fails harmlessly the second time

        let height = rows().len() as f32 * ROW + 16.0;
        let mut work = RECT::default();
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&raw mut work).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )?;
        // shrink a little if the page wouldn't fit the screen
        let dpi = GetDpiForSystem();
        let room = (work.bottom - work.top) as f32 / (height + 48.0);
        let scale = (dpi as f32 / 96.0).min(room);
        SCALE.set(scale);

        let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let mut frame = RECT {
            left: 0,
            top: 0,
            right: (WIDTH * scale).round() as i32,
            bottom: (height * scale).round() as i32,
        };
        AdjustWindowRectExForDpi(&mut frame, style, false, WINDOW_EX_STYLE::default(), dpi)?;
        let (w, h) = (frame.right - frame.left, frame.bottom - frame.top);
        let window = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class.lpszClassName,
            w!("Belovyn Settings"),
            style,
            (work.left + work.right - w) / 2,
            (work.top + work.bottom - h) / 2,
            w,
            h,
            None,
            None,
            Some(instance),
            None,
        )?;
        WINDOW.set(window.0 as isize);
        let dark = windows::core::BOOL(1);
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark).cast(),
            size_of::<windows::core::BOOL>() as u32,
        );
    }
    Ok(())
}

// Opens the page, or brings it to the front if it's already open
pub fn open() {
    if WINDOW.get() == 0 {
        if let Err(e) = create() {
            eprintln!("settings failed: {e}");
            return;
        }
    }
    let window = HWND(WINDOW.get() as *mut _);
    unsafe {
        let _ = ShowWindow(window, SW_RESTORE);
        let _ = SetForegroundWindow(window);
    }
}
