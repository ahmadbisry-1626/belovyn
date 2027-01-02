#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod banners;
mod calculator;
mod calendar;
mod clipboard;
mod controls;
mod dragdrop;
mod draw;
mod eyedropper;
mod eyes;
mod fx;
mod gpu;
mod header;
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
mod screen_page;
mod screenshot;
mod screentime;
mod settings;
mod shelf;
mod strip;
mod sysmon;
mod system;
mod timers;
mod todo;
mod toggles;
mod tools;
mod tray;
mod ui;
mod update;
mod volume;
mod weather;

use std::{cell::RefCell, time::Instant};
use windows::{
    Win32::{
        Foundation::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::WM_MOUSELEAVE, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, Result, w},
};

const FRAME: usize = 1;
const BLINK: usize = 2;
const CLOCK: usize = 3;
const TICK: usize = 4;
const HOTKEY: i32 = 1;
const OPEN_MS: f32 = 450.0;
const TAB_MS: f32 = 280.0;
const BLINK_MS: f32 = 380.0;
const LOOK_MS: f32 = 600.0;
const OPEN_SETTINGS: usize = 0x5E77; // timer id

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
    wide: Tween, // 1 = the panel is stretched for the Calendar
    tall: Tween, // 1 = the panel is stretched downward for Alerts
    tab: usize,
    hover: Option<usize>,
    blink: Option<Instant>,
    dismissed: Option<Instant>,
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
        let wants_keys = match self.tab {
            0 => tools::typing(),
            4 => calendar::editing(),
            5 => weather::editing(),
            7 => todo::editing(),
            _ => false,
        };
        wants_keys && self.open.to > 0.0 && unsafe { GetFocus() } == hwnd
    }

    fn width(&self) -> f32 {
        draw::width(self.open.value, self.wide.value)
    }

    fn set_tab(&mut self, hwnd: HWND, tab: usize) {
        calendar::finish();
        weather::finish();
        timers::finish();
        notes::finish();
        todo::finish();
        if tab != 0 {
            sysmon::close();
            tools::reset();
        }
        self.tab = tab;
        if tab == 8 {
            controls::sample(hwnd);
        }
        self.pill.go(ui::slot(tab) as f32);
        notif_page::settle();
        self.fit(hwnd);
        animate(hwnd);
        self.frame(hwnd);
    }
    fn fit(&mut self, hwnd: HWND) {
        let notes = self.tab == 0 && tools::notes_open();
        let wide = if matches!(self.tab, 3..=6) { 1.0 } else { 0.0 };
        let clip = self.tab == 0 && tools::clipboard_open();
        let system = self.tab == 0 && tools::system_open();
        let tall = if notes || clip || system || matches!(self.tab, 2 | 6 | 7) {
            1.0
        } else {
            0.0
        };
        if self.wide.to != wide {
            self.wide.go(wide);
            animate(hwnd);
        }
        if self.tall.to != tall {
            self.tall.go(tall);
            animate(hwnd);
        }
    }
    fn set_open(&mut self, hwnd: HWND, to: f32) {
        if self.open.to == to {
            return;
        }
        if to == 0.0 {
            calendar::finish();
            weather::finish();
            timers::leave();
            let is_task = notifs::state()
                .alert()
                .is_some_and(|(i, _)| i.id == 0 && i.title.starts_with("Due"));
            if !is_task {
                notifs::acknowledge();
            }
            notes::finish();
            todo::finish();
            sysmon::close();
            gpu::close();
            tools::reset();
            self.fit(hwnd);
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
        ui::tab_at(x, y, self.width(), self.pill.value)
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
        self.tall.step(TAB_MS, ease_out);
        self.wide.step(TAB_MS, ease_out);
        self.look.step(LOOK_MS, ease_out);

        if self
            .blink
            .is_some_and(|b| b.elapsed().as_secs_f32() * 1000.0 >= BLINK_MS)
        {
            self.blink = None;
        }

        self.render(hwnd);

        let tweening = [&self.open, &self.pill, &self.wide, &self.tall, &self.look]
            .iter()
            .any(|t| t.start.is_some());
        let moving = tweening
            || notch::animating()
            || lyrics_view::animating()
            || calendar::animating()
            || (self.open.value > 0.0 && self.tab == 3 && shelf::animating())
            || (self.open.value > 0.0 && self.tab == 7 && todo::animating())
            || notif_page::animating()
            || notes::animating()
            || tools::animating()
            || fx::animating();

        if !moving && self.blink.is_none() {
            unsafe {
                let _ = KillTimer(Some(hwnd), FRAME);
            }
        }
    }

    fn render(&mut self, hwnd: HWND) {
        if system::screen_off() {
            return;
        }
        let eye = self.blink.map_or(1.0, |b| {
            eyes::blink_curve(b.elapsed().as_secs_f32() * 1000.0 / BLINK_MS)
        });
        let view = ui::View {
            open: self.open.value,
            eye,
            look: self.look.value,
            pill: self.pill.value,
            tall: self.tall.value,
            wide: self.wide.value,
            tab: self.tab,
            hover: self.hover,
        };
        if let Err(e) = self.canvas.render(hwnd, &view) {
            eprintln!("render failed: {e}");
        }
        // the wave keeps moving while music plays on the Media tab
        let wave = view.open > 0.0
            && matches!(view.tab, 1 | 8)
            && media::now().as_ref().is_some_and(|t| t.playing);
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
    let fx_changed = fx::mouse(hwnd, msg, lp);
    if fx_changed && msg != WM_LBUTTONUP {
        with_app(|app| app.render(hwnd));
    }
    match msg {
        WM_TIMER if wp.0 == weather::CARET_TIMER => with_app(|app| {
            if weather::caret_blink() {
                app.render(hwnd);
            }
        }),
        WM_KEYDOWN => with_app(|app| {
            if app.tab == 7 && app.typing(hwnd) && todo::keydown(wp.0 as u32) {
                todo::wake(hwnd);
                app.render(hwnd);
            }
            if app.tab == 5 && app.typing(hwnd) && weather::keydown(wp.0 as u32) {
                app.render(hwnd);
            }
            if app.tab == 0 && app.typing(hwnd) && tools::keydown(wp.0 as u32) {
                app.render(hwnd);
                if notes::animating() {
                    animate(hwnd);
                }
            }
        }),
        WM_SETCURSOR => {
            fx::set_cursor();
            return LRESULT(1);
        }
        WM_TIMER if wp.0 == fx::ALIVE => with_app(|app| app.render(hwnd)),
        WM_MOUSEMOVE => with_app(|app| {
            track_leave(hwnd);
            // ignore the cursor while the island is still shrinking away from it
            let closing = app
                .dismissed
                .is_some_and(|t| t.elapsed().as_secs_f32() * 1000.0 < OPEN_MS + 150.0);
            if !closing && system::hover(hwnd, app.open.to > 0.0) {
                app.set_open(hwnd, 1.0);
            }
            app.set_hover(hwnd, app.tab_at(lp));
            if wp.0 & 1 != 0 && app.tab == 8 {
                let y = f32::from((lp.0 >> 16) as i16) / app.canvas.scale();
                if controls::drag(y) {
                    app.render(hwnd);
                }
            }
            // wp & 1: the left button is held, so this is a drag
            if wp.0 & 1 != 0
                && app.tab == 1
                && media_page::drag(lp, app.canvas.scale(), app.width())
            {
                app.render(hwnd);
            }
            if wp.0 & 1 != 0 && app.tab == 0 && tools::notes_open() {
                let s = app.canvas.scale();
                let x = f32::from(lp.0 as i16) / s;
                let y = f32::from((lp.0 >> 16) as i16) / s;
                if notes::drag(x, y) {
                    app.render(hwnd);
                }
            }
            if wp.0 & 1 != 0 && app.tab == 3 {
                let x = f32::from(lp.0 as i16) / app.canvas.scale();
                if shelf::drag(x, app.width()) {
                    animate(hwnd);
                    app.render(hwnd);
                }
            }
        }),
        WM_LBUTTONDOWN => with_app(|app| {
            if app.tab == 8 && app.open.value >= 0.9 {
                let s = app.canvas.scale();
                let x = f32::from(lp.0 as i16) / s;
                let y = f32::from((lp.0 >> 16) as i16) / s;
                if controls::press(x, y) {
                    app.render(hwnd);
                }
            }
            if app.tab == 1
                && app.open.value >= 0.9
                && media_page::press(lp, app.canvas.scale(), app.width())
            {
                app.render(hwnd);
            }
            if app.tab == 0 && app.open.value >= 0.9 && tools::notes_open() {
                let s = app.canvas.scale();
                let x = f32::from(lp.0 as i16) / s;
                let y = f32::from((lp.0 >> 16) as i16) / s;
                if notes::press(x, y, app.width()) {
                    app.render(hwnd);
                }
            }
            if app.tab == 3 && app.open.value >= 0.9 {
                let s = app.canvas.scale();
                let x = f32::from(lp.0 as i16) / s;
                let y = f32::from((lp.0 >> 16) as i16) / s;
                shelf::press(x, y, app.width());
            }
        }),
        WM_MOUSELEAVE => with_app(|app| {
            shelf::release();
            // a drag and drop can fire a fake leave while the cursor is still on the island
            let mut cursor = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut cursor);
            }
            if unsafe { WindowFromPoint(cursor) } == hwnd {
                media_page::release(); // dragged off the island: keep that spot
                controls::release();
                return;
            }
            system::stop_hover(hwnd);
            app.set_hover(hwnd, None);
            if !app.typing(hwnd) && !header::pinned() {
                app.set_open(hwnd, 0.0);
            }
        }),
        WM_CHAR => with_app(|app| {
            let typed = char::from_u32(wp.0 as u32);
            let handle = match app.tab {
                4 => calendar::key,
                5 => weather::key,
                7 => todo::key,
                _ => tools::key,
            };
            if app.typing(hwnd) && typed.is_some_and(handle) {
                eyes::typed(matches!(wp.0, 0x08 | 0x7F));
                todo::wake(hwnd);
                app.render(hwnd);
                if notes::animating() {
                    animate(hwnd);
                }
            }
        }),
        // clicked somewhere else while typing: close the panel
        WM_KILLFOCUS => with_app(|app| {
            calendar::finish();
            weather::finish();
            todo::finish();
            let (mut cursor, mut area) = (POINT::default(), RECT::default());
            unsafe {
                let _ = GetCursorPos(&mut cursor);
                let _ = GetWindowRect(hwnd, &mut area);
            }
            let inside = (area.left..area.right).contains(&cursor.x)
                && (area.top..area.bottom).contains(&cursor.y);
            if !inside && !header::pinned() {
                app.set_open(hwnd, 0.0);
            }
        }),
        WM_LBUTTONUP => {
            let mut handled = false;
            with_app(|app| {
                let scale = app.canvas.scale();
                let (x, y) = (
                    f32::from(lp.0 as i16) / scale,
                    f32::from((lp.0 >> 16) as i16) / scale,
                );
                if shelf::release() {
                    app.render(hwnd);
                    handled = true;
                } else if controls::release() {
                    app.render(hwnd);
                    handled = true;
                } else if media_page::release() {
                    app.render(hwnd);
                    handled = true;
                } else if app.open.value >= 0.9 && header::pin_hit(x, y, app.width()) {
                    header::toggle_pin();
                    app.render(hwnd);
                    handled = true;
                } else if app.open.value >= 0.9 && header::stats_hit(x, y, app.width()) {
                    tools::show_monitor();
                    app.set_tab(hwnd, 0);
                    handled = true;
                } else if app.open.value >= 0.9 && ui::gear_at(x, y, app.width()) {
                    // shrink to the notch before settings takes over
                    system::stop_hover(hwnd);
                    app.set_hover(hwnd, None);
                    app.dismissed = Some(Instant::now());
                    app.set_open(hwnd, 0.0);
                    unsafe { SetTimer(Some(hwnd), OPEN_SETTINGS, OPEN_MS as u32, None) };
                    handled = true;
                } else if app.open.value >= 0.9
                    && app.tab != 2
                    && notif_page::peek_hit(x, y, app.width())
                {
                    let task = notifs::state()
                        .alert()
                        .is_some_and(|(i, _)| i.id == 0 && i.title.starts_with("Due"));
                    let own = notifs::acknowledge();
                    if task {
                        app.set_tab(hwnd, 7);
                    } else if own {
                        tools::show_timer();
                        app.set_tab(hwnd, 0);
                    } else {
                        app.set_tab(hwnd, 2);
                    }
                    handled = true;
                } else if let Some(tab) = app.tab_at(lp) {
                    app.set_tab(hwnd, tab);
                    handled = true;
                } else if app.tab == 8 && app.open.value >= 0.9 {
                    controls::click(x, y, app.width());
                    app.fit(hwnd);
                    app.render(hwnd);
                    handled = true;
                } else if app.tab == 1 && app.open.value >= 0.9 {
                    media_page::click(lp, app.canvas.scale(), app.width());
                    app.render(hwnd);
                    handled = true;
                } else if app.tab == 2 && app.open.value >= 0.9 {
                    notif_page::click(lp, app.canvas.scale(), app.width());
                    app.render(hwnd);
                    if notif_page::animating() {
                        animate(hwnd);
                    }
                    handled = true;
                } else if app.tab == 0 && app.open.value >= 0.9 {
                    tools::click(lp, app.canvas.scale(), app.width());
                    if strip::take_todo() {
                        app.set_tab(hwnd, 7);
                    }
                    // the island never takes focus by itself, so ask for the keyboard
                    if tools::typing() {
                        unsafe {
                            let _ = SetForegroundWindow(hwnd);
                            let _ = SetFocus(Some(hwnd));
                        }
                    }
                    app.fit(hwnd);
                    if notes::animating() || tools::animating() {
                        animate(hwnd);
                    }
                    app.render(hwnd);
                    if screenshot::pending() {
                        // collapse first, capture once it's closed
                        system::stop_hover(hwnd);
                        app.set_hover(hwnd, None);
                        app.dismissed = Some(Instant::now());
                        app.set_open(hwnd, 0.0);
                        unsafe {
                            SetTimer(Some(hwnd), screenshot::TIMER, OPEN_MS as u32 + 20, None)
                        };
                    }
                    handled = true;
                } else if app.tab == 3 && app.open.value >= 0.9 {
                    shelf::click(lp, app.canvas.scale(), app.width());
                    app.render(hwnd);
                    handled = true;
                } else if app.tab == 4 && app.open.value >= 0.9 {
                    calendar::click(lp, app.canvas.scale(), app.width());
                    if calendar::editing() {
                        unsafe {
                            let _ = SetForegroundWindow(hwnd);
                            let _ = SetFocus(Some(hwnd));
                        }
                    }
                    app.render(hwnd);
                    if calendar::animating() {
                        animate(hwnd);
                    }
                    handled = true;
                } else if app.tab == 7 && app.open.value >= 0.9 {
                    todo::click(x, y, app.width());
                    if todo::editing() {
                        unsafe {
                            let _ = SetForegroundWindow(hwnd);
                            let _ = SetFocus(Some(hwnd));
                        }
                    }
                    todo::wake(hwnd);
                    app.render(hwnd);
                    if todo::animating() {
                        animate(hwnd);
                    }
                    handled = true;
                } else if app.tab == 6 && app.open.value >= 0.9 {
                    screen_page::click(x, y);
                    app.render(hwnd);
                    handled = true;
                } else if app.tab == 5 && app.open.value >= 0.9 {
                    weather::click(lp, app.canvas.scale(), app.width());
                    if weather::editing() {
                        unsafe {
                            let _ = SetForegroundWindow(hwnd);
                            let _ = SetFocus(Some(hwnd));
                        }
                    }
                    app.render(hwnd);
                    handled = true;
                }
            });
            if fx_changed && !handled {
                with_app(|app| app.render(hwnd));
            }
        }

        // files dragged over the island: open on the Shelf right away
        dragdrop::WM_DRAG => with_app(|app| {
            match wp.0 {
                dragdrop::ENTER => {
                    system::stop_hover(hwnd);
                    eyes::drag(true);
                    if app.tab != 3 {
                        app.set_tab(hwnd, 3);
                    }
                    app.set_open(hwnd, 1.0);
                }
                dragdrop::LEAVE => {
                    eyes::drag(false);
                    if !header::pinned() {
                        app.set_open(hwnd, 0.0);
                    }
                }
                _ => eyes::gulp(), // dropped: the next mouse move starts leave tracking
            }
            animate(hwnd);
            app.render(hwnd);
        }),
        shelf::WM_SHELF => {
            shelf::drain_icons();
            with_app(|app| {
                if app.tab == 3 && app.open.value > 0.0 {
                    app.render(hwnd);
                }
            });
        }
        media::WM_MEDIA
        | notes::WM_NOTES
        | weather::WM_WEATHER
        | screen_page::WM_ICONS
        | controls::WM_CONTROLS => with_app(|app| app.render(hwnd)),
        notifs::WM_NOTIF => with_app(|app| {
            app.render(hwnd);
            if app.tab == 2 && app.open.value > 0.0 && notif_page::animating() {
                animate(hwnd);
            }
        }),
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
                    6 => screen_page::scroll(down),
                    7 => todo::scroll(down),
                    8 => controls::scroll(app.width(), down),
                    _ => return,
                }
                app.render(hwnd);
                if app.tab == 7 && todo::animating() {
                    animate(hwnd);
                }
            }
        }),
        WM_CLIPBOARDUPDATE => {
            clipboard::capture();
            eyes::wink();
            animate(hwnd);
            with_app(|app| app.render(hwnd));
        }
        WM_TIMER if wp.0 == notch::LYRIC => with_app(|app| app.render(hwnd)),
        WM_TIMER if wp.0 == timers::ALARM => with_app(|app| {
            timers::alarm();
            eyes::cheer();
            app.render(hwnd);
        }),
        WM_TIMER if wp.0 == timers::REFRESH => with_app(|app| {
            unsafe {
                let _ = KillTimer(Some(hwnd), timers::REFRESH);
            }
            app.render(hwnd);
        }),
        WM_TIMER if wp.0 == screentime::TIMER => {
            screentime::sample();
            with_app(|app| {
                if app.tab == 6 && app.open.value > 0.0 {
                    app.render(hwnd);
                }
            });
        }
        WM_TIMER if wp.0 == TICK => with_app(|app| {
            let tools_changed = app.tab == 0 && tools::tick();
            let expanded = app.open.value > 0.1 || app.open.to > 0.0;
            let stats_changed = header::sample(hwnd, app.tab, expanded);
            let controls_changed = app.tab == 8 && expanded && controls::sample(hwnd);
            // Media redraws every second for the progress bar and volume keys
            if tools_changed
                || stats_changed
                || controls_changed
                || app.tab == 1
                || (app.tab != 2 && notif_page::peeking())
            {
                app.render(hwnd);
            }
        }),
        WM_TIMER if wp.0 == FRAME => with_app(|app| app.frame(hwnd)),
        WM_TIMER if wp.0 == controls::MIC_TIMER => {
            system::check_fullscreen(hwnd);
            with_app(|app| {
                if controls::watch() {
                    app.render(hwnd);
                }
            });
        }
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
        WM_TIMER if wp.0 == notes::CARET => with_app(|app| {
            if app.tab == 0 && tools::notes_open() && app.typing(hwnd) {
                notes::blink();
                app.render(hwnd);
            } else {
                unsafe {
                    let _ = KillTimer(Some(hwnd), notes::CARET);
                }
            }
        }),
        WM_TIMER if wp.0 == notes::SAVE => with_app(|app| {
            unsafe {
                let _ = KillTimer(Some(hwnd), notes::SAVE);
            }
            if notes::flush() && app.tab == 0 && tools::notes_open() {
                app.render(hwnd);
            }
        }),
        WM_TIMER if wp.0 == screenshot::TIMER => screenshot::run(),
        screenshot::WM_SHOT => with_app(|app| {
            screenshot::notify(wp, lp);
            eyes::wink();
            animate(hwnd);
            app.render(hwnd);
        }),
        WM_TIMER if wp.0 == OPEN_SETTINGS => {
            unsafe {
                let _ = KillTimer(Some(hwnd), OPEN_SETTINGS);
            }
            settings::open();
        }
        WM_TIMER if wp.0 == todo::CARET => with_app(|app| {
            if app.tab == 7 && app.typing(hwnd) {
                todo::blink();
                app.render(hwnd);
            } else {
                unsafe {
                    let _ = KillTimer(Some(hwnd), todo::CARET);
                }
            }
        }),
        WM_TIMER if wp.0 == todo::REMIND => with_app(|app| {
            if todo::remind() {
                eyes::wink();
            }
            app.render(hwnd);
        }),

        // drawn twice: moving to another screen can change the DPI
        settings::WM_SETTINGS => with_app(|app| {
            app.look = Tween::ZERO;
            system::apply(hwnd);
            app.render(hwnd);
            app.render(hwnd);
        }),
        system::WM_APPBAR => system::appbar_event(hwnd, wp, lp),
        WM_POWERBROADCAST => {
            if system::display_event(wp, lp) {
                with_app(|app| app.render(hwnd));
            }
            return LRESULT(1);
        }
        WM_TIMER if wp.0 == tray::RETRY => tray::add(hwnd),
        _ if msg == tray::taskbar_created() => tray::add(hwnd),
        tray::WM_TRAY => match tray::on_event(hwnd, lp) {
            Some(tray::Action::Toggle) => system::toggle(hwnd),
            Some(tray::Action::Settings) => settings::open(),
            Some(tray::Action::Quit) => unsafe {
                let _ = DestroyWindow(hwnd);
            },
            None => {}
        },
        // shutdown or logoff: give Windows its popups back
        WM_ENDSESSION if wp.0 != 0 => shutdown(),
        WM_DESTROY => unsafe {
            settings::close();
            let _ = notes::flush();
            shutdown();
            system::unwatch_fullscreen(hwnd);
            tray::remove(hwnd);
            PostQuitMessage(0);
        },
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

fn shutdown() {
    screentime::save();
    banners::restore_all();
}

// Ctrl+C or a closed terminal never reaches WM_DESTROY
unsafe extern "system" fn on_console_close(_: u32) -> windows::core::BOOL {
    shutdown();
    false.into() // let Windows end the process as usual
}

fn main() -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        if FindWindowW(w!("Belovyn"), PCWSTR::null()).is_ok() {
            return Ok(());
        }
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
            tall: Tween::ZERO,
            wide: Tween::ZERO,
            tab: 0,
            hover: None,
            blink: None,
            dismissed: None,
        };
        app.render(hwnd);
        APP.with(|cell| *cell.borrow_mut() = Some(app));
        media::start(hwnd);
        clipboard::start(hwnd);
        timers::start(hwnd);
        notes::start(hwnd);
        shelf::start(hwnd);
        weather::start(hwnd);
        todo::start(hwnd);
        dragdrop::register(hwnd)?;
        eyedropper::init(hwnd);
        screenshot::init(hwnd);
        let _ =
            windows::Win32::System::Console::SetConsoleCtrlHandler(Some(on_console_close), true);
        banners::apply();
        notifs::start(hwnd);
        screentime::start(hwnd);
        controls::watch_start(hwnd);
        screen_page::start(hwnd);
        sysmon::sample_quick();

        settings::start(hwnd);
        update::check();
        system::watch_fullscreen(hwnd);
        system::watch_display(hwnd);
        system::apply(hwnd);
        tray::add(hwnd);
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
