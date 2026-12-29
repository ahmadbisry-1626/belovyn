use crate::{
    calculator::button,
    ui::{Fonts, rgba, utf16},
};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HWND,
    Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
    },
    UI::WindowsAndMessaging::{KillTimer, SetTimer},
};
use windows_numerics::Matrix3x2;

pub const ALARM: usize = 6; // countdown finished
pub const REFRESH: usize = 7; // the visible digits change
const PAD: f32 = 16.0;
const MINUTE: Duration = Duration::from_secs(60);
const PRESETS: [u32; 4] = [1, 5, 10, 25];

// Time banked so far, plus the running stretch
#[derive(Clone, Copy)]
struct Clock {
    banked: Duration,
    since: Option<Instant>,
}

impl Clock {
    const ZERO: Self = Self { banked: Duration::ZERO, since: None };

    fn elapsed(self) -> Duration {
        self.banked + self.since.map_or(Duration::ZERO, |s| s.elapsed())
    }

    fn toggle(&mut self) {
        match self.since {
            Some(_) => *self = Self { banked: self.elapsed(), since: None },
            None => self.since = Some(Instant::now()),
        }
    }
}

thread_local! {
    static LENGTH: Cell<Duration> = const { Cell::new(Duration::from_secs(300)) };
    static COUNTDOWN: Cell<Clock> = const { Cell::new(Clock::ZERO) };
    static STOPWATCH: Cell<Clock> = const { Cell::new(Clock::ZERO) };
    static WINDOW: Cell<isize> = const { Cell::new(0) };
}

pub fn start(hwnd: HWND) {
    WINDOW.set(hwnd.0 as isize);
}

fn window() -> HWND {
    HWND(WINDOW.get() as *mut _)
}

fn remaining() -> Duration {
    LENGTH.get().saturating_sub(COUNTDOWN.get().elapsed())
}

// One Windows timer for the finish, no ticking in the background
fn book_alarm() {
    unsafe {
        if COUNTDOWN.get().since.is_some() {
            SetTimer(Some(window()), ALARM, remaining().as_millis() as u32 + 1, None);
        } else {
            let _ = KillTimer(Some(window()), ALARM);
        }
    }
}

pub fn alarm() {
    COUNTDOWN.set(Clock::ZERO);
    book_alarm();
    let minutes = LENGTH.get().as_secs() / 60;
    crate::notifs::announce("Time's up", &format!("{minutes} min timer finished"));
}

fn format(seconds: u64) -> String {
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

// (area, label, highlighted), shared by drawing and clicking
fn buttons(width: f32) -> Vec<([f32; 4], String, bool)> {
    let half = (width - PAD * 2.0 - 16.0) / 2.0;
    let quarter = (half - 12.0) / 4.0;
    let at = |i: usize, y: f32| [PAD + (quarter + 4.0) * i as f32, y, quarter, 24.0];
    let toggle = |clock: Clock| if clock.since.is_some() { "Pause" } else { "Start" }.to_string();
    let right = PAD + half + 16.0;
    let wide = (half - 4.0) / 2.0;

    let mut list = vec![
        (at(0, 172.0), "−1m".to_string(), false),
        (at(1, 172.0), toggle(COUNTDOWN.get()), true),
        (at(2, 172.0), "+1m".to_string(), false),
        (at(3, 172.0), "Reset".to_string(), false),
    ];
    list.extend(PRESETS.iter().enumerate().map(|(i, m)| (at(i, 200.0), format!("{m}m"), false)));
    list.push(([right, 172.0, wide, 24.0], toggle(STOPWATCH.get()), true));
    list.push(([right + wide + 4.0, 172.0, wide, 24.0], "Reset".to_string(), false));
    list
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    let half = (width - PAD * 2.0 - 16.0) / 2.0;
    let text = |s: &str, color: u32, center: f32, y: f32, scale: f32| unsafe {
        brush.SetColor(&rgba(color, alpha));
        // scale around the text's own center to get big digits
        target.SetTransform(&Matrix3x2 {
            M11: scale,
            M12: 0.0,
            M21: 0.0,
            M22: scale,
            M31: center * (1.0 - scale),
            M32: y * (1.0 - scale),
        });
        target.DrawText(
            &utf16(s),
            &fonts.body,
            &D2D_RECT_F { left: center - 60.0, top: y - 10.0, right: center + 60.0, bottom: y + 10.0 },
            brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
            DWRITE_MEASURING_MODE_NATURAL,
        );
        target.SetTransform(&Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 0.0, M32: 0.0 });
    };

    let (left, right) = (PAD + half / 2.0, width - PAD - half / 2.0);
    let countdown = remaining();
    let stopwatch = STOPWATCH.get().elapsed();
    text("‹ Back", 0x8bdfff, PAD + 20.0, 98.0, 0.85);
    text("Timer", 0x888888, left, 116.0, 1.0);
    text(&format(countdown.as_millis().div_ceil(1000) as u64), 0xffffff, left, 146.0, 2.2);
    text("Stopwatch", 0x888888, right, 116.0, 1.0);
    text(&format(stopwatch.as_secs()), 0xffffff, right, 146.0, 2.2);
    for (area, label, accent) in buttons(width) {
        button(target, brush, fonts, area, &label, accent, alpha);
    }

    // redraw exactly when a digit changes; the chain stops once this page is hidden
    let down = COUNTDOWN.get().since.map(|_| countdown.subsec_millis() + 1);
    let up = STOPWATCH.get().since.map(|_| 1000 - stopwatch.subsec_millis());
    if let Some(ms) = [down, up].into_iter().flatten().min() {
        unsafe { SetTimer(Some(window()), REFRESH, ms, None) };
    }
}

pub fn click(x: f32, y: f32, width: f32) {
    let hit = buttons(width)
        .iter()
        .position(|([l, t, w, h], ..)| (*l..l + w).contains(&x) && (*t..t + h).contains(&y));
    let Some(i) = hit else { return };
    let length = LENGTH.get();
    let set = |new: Duration| {
        LENGTH.set(new);
        COUNTDOWN.set(Clock::ZERO);
    };
    let mut countdown = COUNTDOWN.get();
    let mut stopwatch = STOPWATCH.get();
    match i {
        0 => set(length.saturating_sub(MINUTE).max(MINUTE)),
        1 => {
            countdown.toggle();
            COUNTDOWN.set(countdown);
        }
        2 => set((length + MINUTE).min(MINUTE * 99)),
        3 => set(length),
        4..=7 => set(MINUTE * PRESETS[i - 4]),
        8 => {
            stopwatch.toggle();
            STOPWATCH.set(stopwatch);
        }
        _ => STOPWATCH.set(Clock::ZERO),
    }
    book_alarm();
}
