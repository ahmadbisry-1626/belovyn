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
const MAX_SECS: u64 = 99 * 60 + 59;
const PRESETS: [(u64, &str); 5] = [
    (30, "30s"),
    (60, "1m"),
    (300, "5m"),
    (600, "10m"),
    (1500, "25m"),
];
const STEPS: [(i64, &str); 4] = [(-60, "−1m"), (10, "+10s"), (60, "+1m"), (300, "+5m")];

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
        '\r' => {
            finish();
            let mut clock = COUNTDOWN.get();
            if !clock.running() {
                clock.toggle();
                COUNTDOWN.set(clock);
                book_alarm();
            }
        }
        '\u{1b}' => EDIT.set(None),
        _ => return false,
    }
    true
}

// Wheel over the minutes or the seconds, while the timer is idle
pub fn scroll(down: bool) {
    let (x, y) = fx::mouse_pos();
    let over_digits = (PAD + 20.0..PAD + 160.0).contains(&x) && (130.0..182.0).contains(&y);
    if STOPWATCH_MODE.get() || !over_digits || !COUNTDOWN.get().elapsed().is_zero() {
        return;
    }
    finish();
    DONE.set(false);
    let step = if x < PAD + 90.0 { 60 } else { 1 };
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

#[allow(clippy::too_many_arguments)]
pub fn ring_stroke(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    (cx, cy): (f32, f32),
    radius: f32,
    progress: f32,
    alpha: f32,
    color: u32,
    stroke: f32,
) {
    let p = progress.clamp(0.0, 1.0);
    let circle = D2D1_ELLIPSE {
        point: Vector2 { X: cx, Y: cy },
        radiusX: radius,
        radiusY: radius,
    };
    unsafe {
        // faint full track
        brush.SetColor(&rgba(color, 0.18 * alpha));
        target.DrawEllipse(&circle, brush, stroke, None);

        if p <= 0.001 {
            return;
        }
        brush.SetColor(&rgba(color, alpha));
        if p >= 0.999 {
            target.DrawEllipse(&circle, brush, stroke, None);
            return;
        }

        let Ok(factory) = target.GetFactory() else {
            return;
        };
        let Ok(path) = factory.CreatePathGeometry() else {
            return;
        };
        let Ok(sink) = path.Open() else {
            return;
        };
        let (sin, cos) = (p * TAU).sin_cos();
        let start = Vector2 {
            X: cx,
            Y: cy - radius,
        };
        let end = Vector2 {
            X: cx + radius * sin,
            Y: cy - radius * cos,
        };
        sink.BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: end,
            size: D2D_SIZE_F {
                width: radius,
                height: radius,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: if p > 0.5 {
                D2D1_ARC_SIZE_LARGE
            } else {
                D2D1_ARC_SIZE_SMALL
            },
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        if sink.Close().is_err() {
            return;
        }

        thread_local! {
            static CAP: std::cell::RefCell<Option<ID2D1StrokeStyle>> = const { std::cell::RefCell::new(None) };
        }
        CAP.with_borrow_mut(|slot| {
            if slot.is_none() {
                let props = D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    ..Default::default()
                };
                *slot = factory.CreateStrokeStyle(&props, None).ok();
            }
            target.DrawGeometry(&path, brush, stroke, slot.as_ref());
        });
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
    let clock = if stopwatch {
        STOPWATCH.get()
    } else {
        COUNTDOWN.get()
    };
    let used = !clock.elapsed().is_zero();
    let icon = match (clock.running(), used) {
        (true, _) => "\u{E769}",
        (false, false) if !stopwatch && DONE.get() => "\u{E72C}",
        _ => "\u{E768}",
    };

    let mut list = vec![
        button(
            [right - 168.0, 90.0, 70.0, 16.0],
            Action::Mode(false),
            "",
            "Timer",
            tab(!stopwatch),
            true,
        ),
        button(
            [right - 94.0, 90.0, 92.0, 16.0],
            Action::Mode(true),
            "",
            "Stopwatch",
            tab(stopwatch),
            true,
        ),
        button(
            [right - 72.0, 134.0, 56.0, 56.0],
            Action::Start,
            icon,
            "",
            Look::Primary,
            true,
        ),
    ];
    let second = [right - 124.0, 142.0, 40.0, 40.0];
    if stopwatch && clock.running() {
        list.push(button(
            second,
            Action::Lap,
            "\u{E7C1}",
            "",
            Look::Chip,
            true,
        ));
    } else if used {
        list.push(button(
            second,
            Action::Reset,
            "\u{E72C}",
            "",
            Look::Chip,
            true,
        ));
    }
    if stopwatch {
        return list;
    }

    // idle: pick a time. running or paused: adjust it
    let length = LENGTH.get().as_secs();
    let w = right - PAD;
    if used {
        let chip = (w - 6.0 * 3.0) / 4.0;
        for (i, &(secs, label)) in STEPS.iter().enumerate() {
            let rect = [PAD + (chip + 6.0) * i as f32, 216.0, chip, 28.0];
            let ok = if secs < 0 {
                countdown_secs() > secs.unsigned_abs()
            } else {
                length < MAX_SECS
            };
            list.push(button(rect, Action::Step(secs), "", label, Look::Chip, ok));
        }
    } else {
        let chip = (w - 6.0 * 4.0) / 5.0;
        for (i, &(secs, label)) in PRESETS.iter().enumerate() {
            let rect = [PAD + (chip + 6.0) * i as f32, 216.0, chip, 28.0];
            let look = if length == secs {
                Look::Active
            } else {
                Look::Chip
            };
            list.push(button(rect, Action::Preset(secs), "", label, look, true));
        }
    }
    // the big digits are the input
    for x in [PAD + 22.0, PAD + 98.0] {
        let rect = [x, 130.0, 60.0, 52.0];
        list.push(button(
            rect,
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
    let right = width - PAD;

    // header
    fill([PAD, 88.0, 62.0, 20.0], 10.0, CHIP, 1.0);
    text("‹ Back", &fonts.mini_label, INK, PAD + 31.0, 98.0, 1.0);
    fill([right - 170.0, 88.0, 170.0, 20.0], 10.0, CHIP, 1.0);

    // the card drains as time runs out
    let card = [PAD, 116.0, right - PAD, 92.0];
    fill(card, 22.0, CHIP, 0.65);
    let rem = remaining();
    let left = if done {
        1.0
    } else if stopwatch || !used {
        0.0
    } else {
        ((rem.as_secs_f64() / LENGTH.get().as_secs_f64() * 60.0).ceil() / 60.0) as f32
    };
    if left > 0.0 {
        unsafe {
            let clip = D2D_RECT_F {
                left: PAD,
                top: 116.0,
                right: PAD + (right - PAD) * left,
                bottom: 208.0,
            };
            target.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
            fill(card, 22.0, tint, 0.18);
            target.PopAxisAlignedClip();
        }
    }

    // digits
    let secs = if stopwatch {
        watch.elapsed().as_secs()
    } else {
        rem.as_millis().div_ceil(1000) as u64
    };
    let edit = EDIT.get();
    let shown = match edit {
        Some(t) if t > 0 => [t / 100, t % 100].map(u64::from),
        _ => [secs / 60, secs % 60],
    };
    let (mx, my) = fx::mouse_pos();
    for (value, x) in shown.into_iter().zip([PAD + 52.0, PAD + 128.0]) {
        let tile = [x - 30.0, 130.0, 60.0, 52.0];
        let hover = !stopwatch
            && !countdown.running()
            && (mx - x).abs() < 30.0
            && (my - 156.0).abs() < 26.0;
        if edit.is_some() {
            fill(tile, 14.0, BLUE, 0.2);
        } else if hover {
            fill(tile, 14.0, 0xFFFFFF, 0.08);
        }
        let color = if edit == Some(0) { MUTED } else { INK };
        text(&format!("{value:02}"), &fonts.body, color, x, 156.0, 3.6);
    }
    text(":", &fonts.body, MUTED, PAD + 90.0, 153.0, 3.0);

    let caption = if edit.is_some() {
        "press Enter to start".to_string()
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
        "click to type, scroll to adjust".to_string()
    };
    let color = if done { MINT } else { MUTED };
    text(&caption, &fonts.mini_label, color, PAD + 90.0, 194.0, 1.0);

    for b in buttons(width) {
        if matches!(b.action, Action::Edit) {
            if b.enabled {
                fx::zone(b.rect);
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
        fill([x, y, w, h], h / 2.0, bg, a);
        if let Some(hot) = hot {
            hot.glow(target, brush, h / 2.0, alpha);
        }
        let (mid, center) = (x + w / 2.0, y + h / 2.0);
        if b.icon.is_empty() {
            text(b.label, &fonts.body, ink, mid, center, 1.0);
        } else {
            let scale = if b.look == Look::Primary { 1.3 } else { 1.0 };
            text(b.icon, &fonts.icon_centered, ink, mid, center, scale);
        }
    }

    // a dot marks a clock still running on the other tab
    for (running, x) in [
        (countdown.running() && stopwatch, right - 165.0),
        (watch.running() && !stopwatch, right - 90.0),
    ] {
        if running {
            fill([x, 95.5, 5.0, 5.0], 2.5, MINT, 1.0);
        }
    }

    if stopwatch {
        LAPS.with_borrow(|laps| {
            if laps.is_empty() {
                let mid = width / 2.0;
                text(
                    "Laps show up here",
                    &fonts.mini_label,
                    MUTED,
                    mid,
                    230.0,
                    1.0,
                );
            }
            let chip = (right - PAD - 12.0) / 3.0;
            // newest three
            for (slot, i) in (0..laps.len()).rev().take(3).enumerate() {
                let x = PAD + (chip + 6.0) * slot as f32;
                let before = if i == 0 { Duration::ZERO } else { laps[i - 1] };
                let split = clock_text((laps[i] - before).as_secs());
                let label = format!("Lap {}   +{split}", i + 1);
                let a = if slot == 0 { 1.0 } else { 0.5 };
                fill([x, 216.0, chip, 28.0], 14.0, CHIP, a);
                let color = if slot == 0 { BUTTER } else { MUTED };
                text(&label, &fonts.body, color, x + chip / 2.0, 230.0, 1.0);
            }
        });
    }

    schedule();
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

// One clock as the Tools strip shows it
pub struct Face {
    pub stopwatch: bool,
    pub time: String,
    pub running: bool,
    pub part: f32, // timer: time left. stopwatch: progress through the minute
    pub caption: String,
}

// [timer, stopwatch], each only while it's in use
pub fn strip() -> [Option<Face>; 2] {
    let used = |c: Clock| c.running() || !c.elapsed().is_zero();
    let countdown = COUNTDOWN.get();
    let timer = used(countdown).then(|| Face {
        stopwatch: false,
        time: clock_text(countdown_secs()),
        running: countdown.running(),
        part: (remaining().as_secs_f32() / LENGTH.get().as_secs_f32()).clamp(0.0, 1.0),
        caption: if countdown.running() {
            ends_at()
        } else {
            "paused".into()
        },
    });
    let watch = STOPWATCH.get();
    let stopwatch = used(watch).then(|| {
        let secs = watch.elapsed().as_secs();
        let laps = LAPS.with_borrow(Vec::len);
        Face {
            stopwatch: true,
            time: clock_text(secs),
            running: watch.running(),
            part: (secs % 60) as f32 / 60.0,
            caption: match (watch.running(), laps) {
                (false, _) => "paused".into(),
                (true, 0) => "stopwatch".into(),
                (true, n) => format!("lap {}", n + 1),
            },
        }
    });
    [timer, stopwatch]
}

pub fn toggle(stopwatch: bool) {
    let slot = if stopwatch { &STOPWATCH } else { &COUNTDOWN };
    let mut clock = slot.get();
    clock.toggle();
    slot.set(clock);
    book_alarm();
}

pub fn set_mode(stopwatch: bool) {
    STOPWATCH_MODE.set(stopwatch);
}

// Redraw exactly when a visible digit changes; stops once nothing draws it
pub fn schedule() {
    if let Some(ms) = next_tick() {
        unsafe { SetTimer(Some(window()), REFRESH, ms, None) };
    }
}
