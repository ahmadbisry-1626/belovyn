#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod banners;
mod calculator;
mod calendar;
mod clipboard;
mod draw;
mod eyedropper;
mod eyes;
mod fx;
mod lyrics;
mod lyrics_view;
mod media;
mod media_page;
mod notch;
mod notes;
mod notif_page;
mod notifs;
mod pen;
mod prefs;
mod settings;
mod shelf;
mod sysmon;
mod system;
mod timers;
mod tools;
mod tray;
mod ui;
mod volume;
mod weather;

use std::{cell::RefCell, time::Instant};
use windows::{
    Win32::{
        Foundation::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::WM_MOUSELEAVE,
            HiDpi::*,
            Input::KeyboardAndMouse::*,
            Shell::{DragAcceptFiles, HDROP},
            WindowsAndMessaging::*,
        },
    },
    core::{Result, w},
};

const FRAME: usize = 1;
const BLINK: usize = 2;
const CLOCK: usize = 3;
const TICK: usize = 4;
const HOTKEY: i32 = 1;
const OPEN_MS: f32 = 450.0;
const TAB_MS: f32 = 280.0;
const BLINK_MS: f32 = 200.0;
const LOOK_MS: f32 = 600.0;

// A value that eases toward a target
struct Tween {
    value: f32,
    from: f32,
    to: f32,
    start: Option<Instant>,
}

impl Tween {
    const ZERO: Self = Self {
        value: 0.0,
        from: 0.0,
        to: 0.0,
        start: None,
    };

    fn go(&mut self, to: f32) {
        (self.from, self.to, self.start) = (self.value, to, Some(Instant::now()));
    }

    fn step(&mut self, ms: f32, ease: fn(f32) -> f32) {
        let Some(start) = self.start else { return };
        let ms = if prefs::read(|p| p.animations) {
            ms
        } else {
            1.0
        };
        let t = (start.elapsed().as_secs_f32() * 1000.0 / ms).min(1.0);
        self.value = self.from + (self.to - self.from) * ease(t);
        if t >= 1.0 {
            (self.value, self.start) = (self.to, None);
        }
    }
}

fn overshoot(t: f32) -> f32 {
    let u = t - 1.0;
    1.0 + 2.2 * u * u * u + 1.2 * u * u
}

fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

struct App {
    canvas: draw::Canvas,
    open: Tween, // 0 = notch, 1 = expanded
    pill: Tween, // position of the tab highlight
    look: Tween, // how far the eyes glance sideways
    tab: usize,
    hover: Option<usize>,
    blink: Option<Instant>,
}

thread_local!(static APP: RefCell<Option<App>> = const { RefCell::new(None) });

fn with_app(f: impl FnOnce(&mut App)) {
    APP.with(|cell| {
        if let Ok(mut app) = cell.try_borrow_mut() {
            if let Some(app) = app.as_mut() {
                f(app);
            }
        }
    });
}

fn animate(hwnd: HWND) {
    unsafe { SetTimer(Some(hwnd), FRAME, 15, None) };
}

fn schedule_clock(hwnd: HWND) {
    unsafe { SetTimer(Some(hwnd), CLOCK, ui::ms_to_next_minute(), None) };
}

impl App {
    fn typing(&self, hwnd: HWND) -> bool {
        self.tab == 0 && self.open.to > 0.0 && tools::typing() && unsafe { GetFocus() } == hwnd
    }
    fn set_open(&mut self, hwnd: HWND, to: f32) {
        if self.open.to == to {
            return;
        }
        self.open.go(to);
        animate(hwnd);
        if to > 0.0 {
            schedule_clock(hwnd);
            unsafe { SetTimer(Some(hwnd), TICK, 1000, None) };
        } else {
            unsafe {
                let _ = KillTimer(Some(hwnd), TICK);
                let _ = KillTimer(Some(hwnd), CLOCK);
            }
        }
    }

    // Window pixels to the tab under them
    fn tab_at(&self, lp: LPARAM) -> Option<usize> {
        if self.open.value < 0.9 {
            return None;
        }
        let scale = self.canvas.scale();
        let x = f32::from(lp.0 as i16) / scale;
        let y = f32::from((lp.0 >> 16) as i16) / scale;
        ui::tab_at(x, y, draw::width(self.open.value))
    }

    fn set_hover(&mut self, hwnd: HWND, hover: Option<usize>) {
        if self.hover != hover {
            self.hover = hover;
            self.render(hwnd);
        }
    }

    // Advances running animations. The frame timer stops when nothing moves.
    fn frame(&mut self, hwnd: HWND) {
        self.open.step(OPEN_MS, overshoot);
        self.pill.step(TAB_MS, ease_out);
        self.look.step(LOOK_MS, ease_out);

        if self
            .blink
            .is_some_and(|b| b.elapsed().as_secs_f32() * 1000.0 >= BLINK_MS)
        {
            self.blink = None;
        }

        self.render(hwnd);

        let tweening = [&self.open, &self.pill, &self.look]
            .iter()
            .any(|t| t.start.is_some());
        let moving = tweening || notch::animating() || lyrics_view::animating() || fx::animating();

        if !moving && self.blink.is_none() {
            unsafe {
                let _ = KillTimer(Some(hwnd), FRAME);
            }
        }
    }

    fn render(&mut self, hwnd: HWND) {
        let eye = match self.blink {
            Some(b) => {
                let t = (b.elapsed().as_secs_f32() * 1000.0 / BLINK_MS).min(1.0);
                1.0 - 0.92 * (t * std::f32::consts::PI).sin()
            }
            None => 1.0,
        };
        let view = ui::View {
            open: self.open.value,
            eye,
            look: self.look.value,
            pill: self.pill.value,
            tab: self.tab,
            hover: self.hover,
        };
        if let Err(e) = self.canvas.render(hwnd, &view) {
            eprintln!("render failed: {e}");
        }
        if lyrics_view::animating() || fx::animating() {
            animate(hwnd);
        }
        // the wave keeps moving while music plays on the Media tab
        let wave =
            view.open > 0.0 && view.tab == 1 && media::now().as_ref().is_some_and(|t| t.playing);
        fx::keep_alive(hwnd, wave);
    }
}

// Asks Windows for a WM_MOUSELEAVE, which closes the panel
fn track_leave(hwnd: HWND) {
    let mut track = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    unsafe {
        let _ = TrackMouseEvent(&mut track);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // hover, press and cursor feedback for the whole island
    if fx::mouse(hwnd, msg, lp) {
        with_app(|app| app.render(hwnd));
    }
    match msg {
        WM_SETCURSOR => {
            fx::set_cursor();
            return LRESULT(1);
        }
        WM_TIMER if wp.0 == fx::ALIVE => with_app(|app| app.render(hwnd)),
        WM_MOUSEMOVE => with_app(|app| {
            track_leave(hwnd);
            if system::hover(hwnd, app.open.to > 0.0) {
                app.set_open(hwnd, 1.0);
            }
            app.set_hover(hwnd, app.tab_at(lp));
            // wp & 1: the left button is held, so this is a drag
            if wp.0 & 1 != 0
                && app.tab == 1
                && media_page::drag(lp, app.canvas.scale(), draw::width(app.open.value))
            {
                app.render(hwnd);
            }
        }),
        WM_LBUTTONDOWN => with_app(|app| {
            if app.tab == 1
                && app.open.value >= 0.9
                && media_page::press(lp, app.canvas.scale(), draw::width(app.open.value))
            {
                app.render(hwnd);
            }
        }),
        WM_MOUSELEAVE => with_app(|app| {
            system::stop_hover(hwnd);
            app.set_hover(hwnd, None);
            if !app.typing(hwnd) {
                app.set_open(hwnd, 0.0);
            }
        }),
        WM_CHAR => with_app(|app| {
            let typed = char::from_u32(wp.0 as u32);
            if app.typing(hwnd) && typed.is_some_and(calculator::key) {
                app.render(hwnd);
            }
        }),
        // clicked somewhere else while typing: close the panel
        WM_KILLFOCUS => with_app(|app| {
            let (mut cursor, mut area) = (POINT::default(), RECT::default());
            unsafe {
                let _ = GetCursorPos(&mut cursor);
                let _ = GetWindowRect(hwnd, &mut area);
            }
            let inside = (area.left..area.right).contains(&cursor.x)
                && (area.top..area.bottom).contains(&cursor.y);
            if !inside {
                app.set_open(hwnd, 0.0);
            }
        }),
        WM_LBUTTONUP => with_app(|app| {
            let scale = app.canvas.scale();
            let (x, y) = (
                f32::from(lp.0 as i16) / scale,
                f32::from((lp.0 >> 16) as i16) / scale,
            );
            if app.open.value >= 0.9 && ui::gear_at(x, y, draw::width(app.open.value)) {
                settings::open();
            } else if let Some(tab) = app.tab_at(lp) {
                app.tab = tab;
                app.pill.go(tab as f32);
                animate(hwnd);
            } else if app.tab == 1 && app.open.value >= 0.9 {
                media_page::click(lp, app.canvas.scale(), draw::width(app.open.value));
                app.render(hwnd);
            } else if app.tab == 2 && app.open.value >= 0.9 {
                notif_page::click(lp, app.canvas.scale(), draw::width(app.open.value));
                app.render(hwnd);
            } else if app.tab == 0 && app.open.value >= 0.9 {
                tools::click(lp, app.canvas.scale(), draw::width(app.open.value));
                // the island never takes focus by itself, so ask for the keyboard
                if tools::typing() {
                    unsafe {
                        let _ = SetForegroundWindow(hwnd);
                        let _ = SetFocus(Some(hwnd));
                    }
                }
                app.render(hwnd);
            } else if app.tab == 3 && app.open.value >= 0.9 {
                shelf::click(lp, app.canvas.scale(), draw::width(app.open.value));
                app.render(hwnd);
            } else if app.tab == 4 && app.open.value >= 0.9 {
                calendar::click(lp, app.canvas.scale(), draw::width(app.open.value));
                app.render(hwnd);
            } else if app.tab == 5 && app.open.value >= 0.9 {
                weather::click(lp, app.canvas.scale(), draw::width(app.open.value));
                app.render(hwnd);
            }
        }),

        // files dropped on the island: pin them and show the Shelf
        WM_DROPFILES => {
            shelf::add(HDROP(wp.0 as *mut _));
            with_app(|app| {
                app.tab = 3;
                app.pill.go(3.0);
                app.set_open(hwnd, 1.0);
                track_leave(hwnd);
                animate(hwnd);
                app.render(hwnd);
            });
        }
        // song changed, or the next lyric line is due
        media::WM_MEDIA | notifs::WM_NOTIF | notes::WM_NOTES | weather::WM_WEATHER => {
            with_app(|app| app.render(hwnd))
        }
        WM_MOUSEWHEEL => with_app(|app| {
            if app.open.value >= 0.9 {
                let down = ((wp.0 >> 16) as i16) < 0;
                match app.tab {
                    0 => tools::scroll(down),
                    1 => {
                        if !lyrics_view::scroll(down) {
                            volume::step(down);
                        }
                    }
                    2 => notif_page::scroll(down),
                    3 => shelf::scroll(down),
                    4 => calendar::scroll(down),
                    _ => return,
                }
                app.render(hwnd);
            }
        }),
        WM_CLIPBOARDUPDATE => {
            clipboard::capture();
            with_app(|app| {
                if app.tab == 0 && app.open.value > 0.0 {
                    app.render(hwnd);
                }
            });
        }
        WM_TIMER if wp.0 == notch::LYRIC => with_app(|app| app.render(hwnd)),
        WM_TIMER if wp.0 == timers::ALARM => with_app(|app| {
            timers::alarm();
            app.render(hwnd);
        }),
        WM_TIMER if wp.0 == timers::REFRESH => with_app(|app| {
            unsafe {
                let _ = KillTimer(Some(hwnd), timers::REFRESH);
            }
            app.render(hwnd);
        }),
        WM_TIMER if wp.0 == TICK => with_app(|app| {
            // Media redraws every second for the progress bar and volume keys
            if app.tab == 1 || (app.tab == 0 && tools::tick()) {
                app.render(hwnd);
            }
        }),
        WM_TIMER if wp.0 == FRAME => with_app(|app| app.frame(hwnd)),
        WM_TIMER if wp.0 == eyes::TIMER => with_app(|app| {
            if eyes::tick(hwnd, app.open.value > 0.0) {
                app.render(hwnd);
            }
        }),
        WM_TIMER if wp.0 == BLINK => with_app(|app| {
            app.blink = Some(Instant::now());
            animate(hwnd);
        }),
        WM_TIMER if wp.0 == CLOCK => with_app(|app| {
            app.render(hwnd);
            schedule_clock(hwnd);
        }),
        WM_DISPLAYCHANGE | WM_DPICHANGED => with_app(|app| app.render(hwnd)),
        WM_HOTKEY => system::toggle(hwnd),
        WM_TIMER if wp.0 == system::LOOK => with_app(|app| {
            app.look.go(system::glance(hwnd));
            animate(hwnd);
        }),
        WM_TIMER if wp.0 == system::HOVER => with_app(|app| {
            system::stop_hover(hwnd);
            app.set_open(hwnd, 1.0);
        }),
        // drawn twice: moving to another screen can change the DPI
        settings::WM_SETTINGS => with_app(|app| {
            app.look = Tween::ZERO;
            system::apply(hwnd);
            app.render(hwnd);
            app.render(hwnd);
        }),
        system::WM_APPBAR => system::appbar_event(hwnd, wp, lp),
        tray::WM_TRAY => match tray::on_event(hwnd, lp) {
            Some(tray::Action::Toggle) => system::toggle(hwnd),
            Some(tray::Action::Settings) => settings::open(),
            Some(tray::Action::Quit) => unsafe {
                let _ = DestroyWindow(hwnd);
            },
            None => {}
        },
        // shutdown or logoff: give Windows its popups back
        WM_ENDSESSION if wp.0 != 0 => banners::restore_all(),
        WM_DESTROY => unsafe {
            banners::restore_all();
            system::unwatch_fullscreen(hwnd);
            tray::remove(hwnd);
            PostQuitMessage(0);
        },
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

fn main() -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("Belovyn"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.lpszClassName,
            w!("Belovyn"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?;

        let mut app = App {
            canvas: draw::Canvas::new()?,
            open: Tween::ZERO,
            pill: Tween::ZERO,
            look: Tween::ZERO,
            tab: 0,
            hover: None,
            blink: None,
        };
        app.render(hwnd);
        APP.with(|cell| *cell.borrow_mut() = Some(app));
        media::start(hwnd);
        clipboard::start(hwnd);
        timers::start(hwnd);
        notes::start(hwnd);
        shelf::start();
        weather::start(hwnd);
        DragAcceptFiles(hwnd, true);
        eyedropper::init(hwnd);
        banners::apply();
        notifs::start(hwnd);

        settings::start(hwnd);
        system::watch_fullscreen(hwnd);
        system::apply(hwnd);
        tray::add(hwnd)?;
        // Ctrl+Alt+B. Fails quietly if another app owns it.
        let _ = RegisterHotKey(Some(hwnd), HOTKEY, MOD_CONTROL | MOD_ALT, u32::from(b'B'));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}
