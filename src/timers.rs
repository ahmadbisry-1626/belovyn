use crate::{
    fx, prefs,
    ui::{Fonts, rgba, rounded, utf16},
};
use std::{
    cell::{Cell, RefCell},
    f32::consts::TAU,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::HWND,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
        },
        Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC},
        System::SystemInformation::GetLocalTime,
        UI::WindowsAndMessaging::{KillTimer, SetTimer},
    },
    core::w,
};
use windows_numerics::{Matrix3x2, Vector2};

pub const ALARM: usize = 6; // countdown finished
pub const REFRESH: usize = 7; // the visible digits change
pub const BLUE: u32 = 0xA6DAFF; // timer
pub const BUTTER: u32 = 0xFFE599; // stopwatch
const MINT: u32 = 0x9DF3C4; // finished
const INK: u32 = 0xFFF6FA;
const DARK: u32 = 0x1E1B24;
const MUTED: u32 = 0x9A93A8;
const CHIP: u32 = 0x2B2635;
const PAD: f32 = 16.0;
const SIDE: f32 = 168.0; // left edge of the controls
const CX: f32 = PAD + 64.0; // dial center
const CY: f32 = 181.0;
const MAX_SECS: u64 = 99 * 60 + 59;
const PRESETS: [(u64, &str); 5] = [
    (30, "30s"),
    (60, "1m"),
    (300, "5m"),
    (600, "10m"),
    (1500, "25m"),
];
const STEPS: [(i64, &str); 4] = [(-60, "−1m"), (-10, "−10s"), (10, "+10s"), (60, "+1m")];

// Time banked so far, plus the running stretch
#[derive(Clone, Copy)]
struct Clock {
    banked: Duration,
    since: Option<Instant>,
}

impl Clock {
    const ZERO: Self = Self {
        banked: Duration::ZERO,
        since: None,
    };

    fn elapsed(self) -> Duration {
        self.banked + self.since.map_or(Duration::ZERO, |s| s.elapsed())
    }

    fn running(self) -> bool {
        self.since.is_some()
    }

    fn toggle(&mut self) {
        match self.since {
            Some(_) => {
                *self = Self {
                    banked: self.elapsed(),
                    since: None,
                }
            }
            None => self.since = Some(Instant::now()),
        }
    }
}

#[derive(Clone, Copy)]
enum Action {
    Mode(bool), // true = stopwatch
    Preset(u64),
    Step(i64),
    Edit,
    Start,
    Reset,
    Lap,
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Tab,
    Chip,
    Active,
    Primary,
}

struct Button {
    rect: [f32; 4],
    action: Action,
    icon: &'static str,
    label: &'static str,
    look: Look,
    enabled: bool,
}

thread_local! {
    static LENGTH: Cell<Duration> = const { Cell::new(Duration::from_secs(300)) };
    static COUNTDOWN: Cell<Clock> = const { Cell::new(Clock::ZERO) };
    static STOPWATCH: Cell<Clock> = const { Cell::new(Clock::ZERO) };
    static LAPS: RefCell<Vec<Duration>> = const { RefCell::new(Vec::new()) };
    static STOPWATCH_MODE: Cell<bool> = const { Cell::new(false) };
    static EDIT: Cell<Option<u32>> = const { Cell::new(None) }; // typed digits, mmss
    static DONE: Cell<bool> = const { Cell::new(false) };
    static WINDOW: Cell<isize> = const { Cell::new(0) };
}

pub fn start(hwnd: HWND) {
    WINDOW.set(hwnd.0 as isize);
}

fn window() -> HWND {
    HWND(WINDOW.get() as *mut _)
}

pub fn show_timer() {
    STOPWATCH_MODE.set(false);
}

pub fn editing() -> bool {
    EDIT.get().is_some()
}

fn set_length(secs: u64) {
    LENGTH.set(Duration::from_secs(secs.clamp(1, MAX_SECS)));
}

// Saves what was typed: "50" is 50 seconds, "130" is 1:30
pub fn finish() {
    if let Some(typed) = EDIT.take().filter(|&t| t > 0) {
        set_length(u64::from(typed / 100 * 60 + typed % 100));
        COUNTDOWN.set(Clock::ZERO);
        book_alarm();
    }
}

// The island closed
pub fn leave() {
    finish();
    DONE.set(false);
}

pub fn key(c: char) -> bool {
    let Some(typed) = EDIT.get() else {
        return false;
    };
    match c {
        '0'..='9' => EDIT.set(Some((typed * 10 + c as u32 - '0' as u32) % 10_000)),
        '\u{8}' => EDIT.set(Some(typed / 10)),
        '\r' => finish(),
        '\u{1b}' => EDIT.set(None),
        _ => return false,
    }
    true
}

// Wheel over the minutes or the seconds, while the timer is idle
pub fn scroll(down: bool) {
    let (x, y) = fx::mouse_pos();
    let over_dial = (x - CX).hypot(y - CY) < 62.0;
    if STOPWATCH_MODE.get() || !over_dial || !COUNTDOWN.get().elapsed().is_zero() {
        return;
    }
    finish();
    DONE.set(false);
    let step = if x < CX { 60 } else { 1 };
    let secs = LENGTH.get().as_secs();
    set_length(if down {
        secs.saturating_sub(step)
    } else {
        secs + step
    });
}

fn remaining() -> Duration {
    LENGTH.get().saturating_sub(COUNTDOWN.get().elapsed())
}

// One Windows timer for the finish, no ticking in the background
fn book_alarm() {
    unsafe {
        if COUNTDOWN.get().running() {
            SetTimer(
                Some(window()),
                ALARM,
                remaining().as_millis() as u32 + 1,
                None,
            );
        } else {
            let _ = KillTimer(Some(window()), ALARM);
        }
    }
}

pub fn alarm() {
    COUNTDOWN.set(Clock::ZERO);
    DONE.set(true);
    STOPWATCH_MODE.set(false);
    book_alarm();
    let length = clock_text(LENGTH.get().as_secs());
    crate::notifs::announce("Time's up", &format!("{length} timer finished"));
    unsafe {
        let _ = PlaySoundW(w!("SystemAsterisk"), None, SND_ALIAS | SND_ASYNC);
    }
}

fn clock_text(secs: u64) -> String {
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

fn countdown_secs() -> u64 {
    remaining().as_millis().div_ceil(1000) as u64
}

// Wall clock time the countdown will end
fn ends_at() -> String {
    let now = unsafe { GetLocalTime() };
    let secs = u64::from(now.wHour) * 3600 + u64::from(now.wMinute) * 60 + u64::from(now.wSecond);
    let end = (secs + countdown_secs()) / 60 % 1440;
    let (hour, minute) = (end / 60, end % 60);
    if prefs::read(|p| p.hour12) {
        let half = if hour < 12 { "AM" } else { "PM" };
        format!("ends {}:{minute:02} {half}", (hour + 11) % 12 + 1)
    } else {
        format!("ends {hour:02}:{minute:02}")
    }
}

// Milliseconds until either a visible digit changes or a single dial bar drops
pub fn next_tick() -> Option<u32> {
    let down = COUNTDOWN.get().running().then(|| {
        let rem = remaining();
        let digit_ms = rem.subsec_millis() + 1;
        let total_ms = LENGTH.get().as_secs_f64() * 1000.0;
        let rem_ms = rem.as_secs_f64() * 1000.0;
        let bar_ms = if total_ms > 0.0 && rem_ms > 0.0 {
            let step_ms = total_ms / 60.0;
            let lit = (rem_ms / step_ms).ceil();
            let drop_at = (lit - 1.0).max(0.0) * step_ms;
            ((rem_ms - drop_at).ceil() as u32).max(16)
        } else {
            digit_ms
        };
        digit_ms.min(bar_ms)
    });
    let watch = STOPWATCH.get();
    let up = watch
        .running()
        .then(|| 1000 - watch.elapsed().subsec_millis());
    [down, up].into_iter().flatten().min()
}

// What the collapsed island shows
pub struct Live {
    pub timer: Option<(String, f32)>, // text, ring progress
    pub stopwatch: Option<String>,
}

pub fn live() -> Option<Live> {
    let timer = COUNTDOWN.get().running().then(|| {
        let left = remaining().as_secs_f32() / LENGTH.get().as_secs_f32();
        (clock_text(countdown_secs()), left)
    });
    let watch = STOPWATCH.get();
    let stopwatch = watch
        .running()
        .then(|| clock_text(watch.elapsed().as_secs()));
    (timer.is_some() || stopwatch.is_some()).then_some(Live { timer, stopwatch })
}

// A track with an arc on top, starting at 12 o'clock (for the notch)
pub fn ring(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    (cx, cy): (f32, f32),
    radius: f32,
    progress: f32,
    alpha: f32,
) {
    // twelve dots are cheap and stay crisp at this size
    let lit = (progress * 12.0).ceil() as usize;
    for i in 0..12 {
        let (sin, cos) = (i as f32 / 12.0 * TAU).sin_cos();
        let dot = D2D1_ELLIPSE {
            point: Vector2 {
                X: cx + radius * sin,
                Y: cy - radius * cos,
            },
            radiusX: 1.6,
            radiusY: 1.6,
        };
        unsafe {
            brush.SetColor(&rgba(BLUE, if i < lit { alpha } else { 0.2 * alpha }));
            target.FillEllipse(&dot, brush);
        }
    }
}

// Shared by drawing and clicking, so they can't drift apart
fn buttons(width: f32) -> Vec<Button> {
    let button = |rect, action, icon, label, look, enabled| Button {
        rect,
        action,
        icon,
        label,
        look,
        enabled,
    };
    let stopwatch = STOPWATCH_MODE.get();
    let tab = |on: bool| if on { Look::Active } else { Look::Tab };
    let right = width - PAD;
    let mut list = Vec::with_capacity(16);
    list.push(button(
        [right - 158.0, 90.0, 66.0, 16.0],
        Action::Mode(false),
        "",
        "Timer",
        tab(!stopwatch),
        true,
    ));
    list.push(button(
        [right - 90.0, 90.0, 88.0, 16.0],
        Action::Mode(true),
        "",
        "Stopwatch",
        tab(stopwatch),
        true,
    ));

    let w = right - SIDE;
    let clock = if stopwatch {
        STOPWATCH.get()
    } else {
        COUNTDOWN.get()
    };
    let used = !clock.elapsed().is_zero();
    let (icon, label) = match (clock.running(), used) {
        (true, _) => ("\u{E769}", "Pause"),
        (false, true) => ("\u{E768}", "Resume"),
        _ if !stopwatch && DONE.get() => ("\u{E72C}", "Repeat"),
        _ => ("\u{E768}", "Start"),
    };
    let second = [SIDE, 202.0, 110.0, 40.0];
    let main = [SIDE + 118.0, 202.0, w - 118.0, 40.0];
    list.push(button(
        main,
        Action::Start,
        icon,
        label,
        Look::Primary,
        true,
    ));
    if stopwatch && clock.running() {
        list.push(button(
            second,
            Action::Lap,
            "\u{E7C1}",
            "Lap",
            Look::Chip,
            true,
        ));
    } else {
        list.push(button(
            second,
            Action::Reset,
            "\u{E72C}",
            "Reset",
            Look::Chip,
            used,
        ));
    }
    if stopwatch {
        return list;
    }

    let length = LENGTH.get().as_secs();
    let chip = (w - 6.0 * 4.0) / 5.0;
    for (i, &(secs, label)) in PRESETS.iter().enumerate() {
        let rect = [SIDE + (chip + 6.0) * i as f32, 120.0, chip, 32.0];
        let look = if length == secs {
            Look::Active
        } else {
            Look::Chip
        };
        // a running timer can't be replaced by accident
        list.push(button(
            rect,
            Action::Preset(secs),
            "",
            label,
            look,
            !clock.running(),
        ));
    }
    let step = (w - 6.0 * 3.0) / 4.0;
    for (i, &(secs, label)) in STEPS.iter().enumerate() {
        let rect = [SIDE + (step + 6.0) * i as f32, 158.0, step, 32.0];
        let ok = if secs < 0 {
            countdown_secs() > secs.unsigned_abs()
        } else {
            length < MAX_SECS
        };
        list.push(button(rect, Action::Step(secs), "", label, Look::Chip, ok));
    }
    // the minutes and seconds in the dial are the input
    for x in [CX - 38.0, CX + 1.0] {
        list.push(button(
            [x, CY - 20.0, 37.0, 30.0],
            Action::Edit,
            "",
            "",
            Look::Tab,
            !clock.running(),
        ));
    }
    list
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    // you're looking at it, so the "Time's up" alert has done its job
    if alpha > 0.99 {
        crate::notifs::acknowledge();
    }

    let fill = |[x, y, w, h]: [f32; 4], radius: f32, color: u32, a: f32| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
        target.FillRoundedRectangle(&rounded(x, y, w, h, radius), brush);
    };
    // centered text, scaled around its own middle
    let text = |s: &str, format: &IDWriteTextFormat, color: u32, x: f32, y: f32, scale: f32| unsafe {
        brush.SetColor(&rgba(color, alpha));
        target.SetTransform(&Matrix3x2 {
            M11: scale,
            M12: 0.0,
            M21: 0.0,
            M22: scale,
            M31: x * (1.0 - scale),
            M32: y * (1.0 - scale),
        });
        let area = D2D_RECT_F {
            left: x - 90.0,
            top: y - 10.0,
            right: x + 90.0,
            bottom: y + 10.0,
        };
        target.DrawText(
            &utf16(s),
            format,
            &area,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
            DWRITE_MEASURING_MODE_NATURAL,
        );
        target.SetTransform(&Matrix3x2::identity());
    };

    let stopwatch = STOPWATCH_MODE.get();
    let countdown = COUNTDOWN.get();
    let watch = STOPWATCH.get();
    let clock = if stopwatch { watch } else { countdown };
    let done = !stopwatch && DONE.get();
    let tint = if stopwatch {
        BUTTER
    } else if done {
        MINT
    } else {
        BLUE
    };
    let used = !clock.elapsed().is_zero();

    // header: Back and title on the left, mode switch on the right
    let right = width - PAD;
    fill([PAD, 88.0, 62.0, 20.0], 10.0, CHIP, 1.0);
    text("‹ Back", &fonts.mini_label, INK, PAD + 31.0, 98.0, 1.0);
    text(
        if stopwatch { "Stopwatch" } else { "Timer" },
        &fonts.body,
        INK,
        PAD + 104.0,
        98.0,
        1.0,
    );
    fill([right - 160.0, 88.0, 160.0, 20.0], 10.0, CHIP, 1.0);

    // dial: 60 ticks that drain (timer) or sweep (stopwatch)
    let rem = remaining();
    let secs = if stopwatch {
        watch.elapsed().as_secs()
    } else {
        rem.as_millis().div_ceil(1000) as u64
    };
    let lit = if stopwatch {
        if used { secs % 60 + 1 } else { 0 }
    } else {
        (rem.as_secs_f64() / LENGTH.get().as_secs_f64() * 60.0).ceil() as u64
    };
    let mut was_lit = None;
    for i in 0..60u64 {
        let (sin, cos) = (i as f32 / 60.0 * TAU).sin_cos();
        let is_lit = i < lit || done;
        let head = clock.running() && i + 1 == lit;
        let inner = if head { 50.0 } else { 55.0 };
        let point = |r: f32| Vector2 {
            X: CX + r * sin,
            Y: CY - r * cos,
        };
        unsafe {
            if was_lit != Some(is_lit) {
                if is_lit {
                    brush.SetColor(&rgba(tint, alpha));
                } else {
                    brush.SetColor(&rgba(0xFFFFFF, 0.1 * alpha));
                }
                was_lit = Some(is_lit);
            }
            target.DrawLine(
                point(inner),
                point(62.0),
                brush,
                if head { 3.0 } else { 2.0 },
                None,
            );
        }
    }

    // digits, with minutes and seconds as separate targets
    let edit = EDIT.get();
    let shown = match edit {
        Some(t) if t > 0 => [t / 100, t % 100].map(u64::from),
        _ => [secs / 60, secs % 60],
    };
    let (mx, my) = fx::mouse_pos();
    for (value, x) in shown.into_iter().zip([CX - 19.5, CX + 19.5]) {
        let tile = [x - 18.0, CY - 20.0, 36.0, 30.0];
        let hover = !stopwatch
            && !countdown.running()
            && (mx - x).abs() < 18.0
            && (my - CY + 5.0).abs() < 15.0;
        if edit.is_some() {
            fill(tile, 8.0, BLUE, 0.2);
        } else if hover {
            fill(tile, 8.0, 0xFFFFFF, 0.08);
        }
        let color = if edit == Some(0) { MUTED } else { INK };
        text(&format!("{value:02}"), &fonts.body, color, x, CY - 5.0, 2.2);
    }
    text(":", &fonts.body, MUTED, CX, CY - 7.0, 2.2);
    let caption = if edit.is_some() {
        "type, then Enter".to_string()
    } else if done {
        "time's up".to_string()
    } else if clock.running() {
        if stopwatch {
            "running".to_string()
        } else {
            ends_at()
        }
    } else if used {
        "paused".to_string()
    } else if stopwatch {
        "ready".to_string()
    } else {
        "click to type".to_string()
    };
    text(
        &caption,
        &fonts.mini_label,
        if done { MINT } else { MUTED },
        CX,
        CY + 22.0,
        1.0,
    );

    for b in buttons(width) {
        if matches!(b.action, Action::Edit) {
            if b.enabled {
                fx::zone(b.rect); // hand cursor and hover redraw
            }
            continue;
        }
        let hot = b.enabled.then(|| fx::zone(b.rect));
        let [x, y, w, h] = hot.as_ref().map_or(b.rect, |h| h.rect);
        let (bg, a, ink) = match b.look {
            _ if !b.enabled => (0xFFFFFF, 0.025, 0x5E586B),
            Look::Tab => (CHIP, 0.0, MUTED),
            Look::Chip => (CHIP, 1.0, INK),
            Look::Active => (tint, 0.2, tint),
            Look::Primary => (tint, 1.0, DARK),
        };
        let radius = if h < 24.0 { h / 2.0 } else { 12.0 };
        fill([x, y, w, h], radius, bg, a);
        if let Some(hot) = hot {
            hot.glow(target, brush, radius, alpha);
        }
        let (mid, center) = (x + w / 2.0, y + h / 2.0);
        if b.icon.is_empty() {
            text(b.label, &fonts.body, ink, mid, center, 1.0);
        } else {
            text(b.icon, &fonts.icon_centered, ink, mid - 26.0, center, 1.0);
            text(b.label, &fonts.body, ink, mid + 8.0, center, 1.0);
        }
    }

    // a dot marks a clock still running on the other tab
    for (running, x) in [
        (countdown.running(), right - 154.0),
        (watch.running(), right - 86.0),
    ] {
        if running {
            fill([x, 95.5, 5.0, 5.0], 2.5, MINT, 1.0);
        }
    }

    if stopwatch {
        LAPS.with_borrow(|laps| {
            let mid = (SIDE + right) / 2.0;
            if laps.is_empty() {
                fill([SIDE, 120.0, right - SIDE, 72.0], 12.0, CHIP, 0.5);
                text(
                    "Press Lap to record splits",
                    &fonts.body,
                    MUTED,
                    mid,
                    156.0,
                    1.0,
                );
            }
            // newest three
            for (row, i) in (0..laps.len()).rev().take(3).enumerate() {
                let y = 120.0 + 25.0 * row as f32;
                fill(
                    [SIDE, y, right - SIDE, 22.0],
                    8.0,
                    CHIP,
                    if row == 0 { 1.0 } else { 0.5 },
                );
                let before = if i == 0 { Duration::ZERO } else { laps[i - 1] };
                let split = format!("+{}", clock_text((laps[i] - before).as_secs()));
                text(
                    &format!("Lap {}", i + 1),
                    &fonts.body,
                    MUTED,
                    SIDE + 36.0,
                    y + 11.0,
                    1.0,
                );
                text(&split, &fonts.body, BUTTER, mid, y + 11.0, 1.0);
                text(
                    &clock_text(laps[i].as_secs()),
                    &fonts.body,
                    INK,
                    right - 36.0,
                    y + 11.0,
                    1.0,
                );
            }
        });
    }

    // redraw exactly when a digit changes; the chain stops once this page is hidden
    if let Some(ms) = next_tick() {
        unsafe { SetTimer(Some(window()), REFRESH, ms, None) };
    }
}

pub fn click(x: f32, y: f32, width: f32) {
    let hit = buttons(width).into_iter().find(|b| {
        let [l, t, w, h] = b.rect;
        b.enabled && (l..l + w).contains(&x) && (t..t + h).contains(&y)
    });
    let Some(hit) = hit else { return finish() };
    if let Action::Edit = hit.action {
        DONE.set(false);
        EDIT.set(Some(0));
        return;
    }
    finish();
    DONE.set(false);
    let stopwatch = STOPWATCH_MODE.get();
    let slot = if stopwatch { &STOPWATCH } else { &COUNTDOWN };
    match hit.action {
        Action::Mode(mode) => STOPWATCH_MODE.set(mode),
        Action::Preset(secs) => {
            set_length(secs);
            COUNTDOWN.set(Clock::ZERO);
        }
        // adjusting keeps the time already spent
        Action::Step(secs) => set_length(LENGTH.get().as_secs().saturating_add_signed(secs)),
        Action::Start => {
            let mut clock = slot.get();
            clock.toggle();
            slot.set(clock);
        }
        Action::Reset => {
            slot.set(Clock::ZERO);
            if stopwatch {
                LAPS.with_borrow_mut(Vec::clear);
            }
        }
        Action::Lap => LAPS.with_borrow_mut(|laps| {
            if laps.len() < 99 {
                laps.push(STOPWATCH.get().elapsed());
            }
        }),
        Action::Edit => {}
    }
    book_alarm();
}
