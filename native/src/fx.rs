// Hover, press, pointer cursor and the music wave, shared by every page
use crate::ui::{rgba, rounded, utf16};
use std::{
    cell::{Cell, RefCell},
    sync::LazyLock,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM},
    Graphics::{Direct2D::*, DirectWrite::*},
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};
use windows_numerics::Vector2;

pub const ALIVE: usize = 10; // timer id for the wave
const FADE_MS: f32 = 140.0;
const WAVE_MS: f32 = 350.0; // flat to wavy and back

thread_local! {
    static MOUSE: Cell<(f32, f32)> = const { Cell::new((-1.0, -1.0)) };
    static DOWN: Cell<bool> = const { Cell::new(false) };
    static ZONES: RefCell<Vec<[f32; 4]>> = const { RefCell::new(Vec::new()) };
    static HOT: Cell<Option<([f32; 4], Instant)>> = const { Cell::new(None) };
    static PLAYING: Cell<Option<(bool, Instant)>> = const { Cell::new(None) };
}

static CLOCK: LazyLock<Instant> = LazyLock::new(Instant::now);

fn inside([x, y, w, h]: [f32; 4]) -> bool {
    let (mx, my) = MOUSE.get();
    (x..x + w).contains(&mx) && (y..y + h).contains(&my)
}

pub fn mouse_pos() -> (f32, f32) {
    MOUSE.get()
}

// Call before drawing: pages register their zones again every frame
pub fn begin_frame() {
    ZONES.with_borrow_mut(Vec::clear);
}

pub struct Hot {
    pub amount: f32,    // 0 = idle, 1 = fully hovered
    pub rect: [f32; 4], // grows a bit on hover, sinks on press
}

impl Hot {
    pub fn glow(
        &self,
        target: &ID2D1RenderTarget,
        brush: &ID2D1SolidColorBrush,
        radius: f32,
        alpha: f32,
    ) {
        if self.amount == 0.0 {
            return;
        }
        let [x, y, w, h] = self.rect;
        let shape = rounded(x, y, w, h, radius);
        unsafe {
            brush.SetColor(&rgba(0xFFFFFF, 0.09 * self.amount * alpha));
            target.FillRoundedRectangle(&shape, brush);
            brush.SetColor(&rgba(0xFFFFFF, 0.35 * self.amount * alpha));
            target.DrawRoundedRectangle(&shape, brush, 1.0, None);
        }
    }
}

// Marks something as clickable
pub fn zone(rect: [f32; 4]) -> Hot {
    ZONES.with_borrow_mut(|z| z.push(rect));
    let amount = match HOT.get() {
        Some((_, since)) if inside(rect) => {
            (since.elapsed().as_secs_f32() * 1000.0 / FADE_MS).min(1.0)
        }
        _ => 0.0,
    };
    let grow = if amount == 0.0 {
        0.0
    } else if DOWN.get() {
        -1.5
    } else {
        amount
    };
    let [x, y, w, h] = rect;
    Hot {
        amount,
        rect: [x - grow, y - grow, w + grow * 2.0, h + grow * 2.0],
    }
}

pub fn set_cursor() {
    let shape = if HOT.get().is_some() {
        IDC_HAND
    } else {
        IDC_ARROW
    };
    unsafe {
        if let Ok(cursor) = LoadCursorW(None, shape) {
            SetCursor(Some(cursor));
        }
    }
}

// Sees every mouse message first. True when the island should redraw.
pub fn mouse(hwnd: HWND, msg: u32, lp: LPARAM) -> bool {
    const LEAVE: u32 = 0x02A3; // WM_MOUSELEAVE
    let mut changed = false;
    match msg {
        WM_MOUSEMOVE => {
            let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
            MOUSE.set((
                f32::from(lp.0 as i16) / scale,
                f32::from((lp.0 >> 16) as i16) / scale,
            ));
        }
        LEAVE => {
            MOUSE.set((-1.0, -1.0));
            DOWN.set(false);
        }
        WM_LBUTTONDOWN | WM_LBUTTONUP => {
            DOWN.set(msg == WM_LBUTTONDOWN);
            changed = HOT.get().is_some();
        }
        _ => return false,
    }
    // the zone drawn last is the one on top
    let under = ZONES.with_borrow(|z| z.iter().rev().copied().find(|&r| inside(r)));
    if under != HOT.get().map(|h| h.0) {
        HOT.set(under.map(|r| (r, Instant::now())));
        changed = true;
    }
    // the seek bubble follows the pointer
    changed |= msg == WM_MOUSEMOVE && under.is_some();
    if msg == WM_MOUSEMOVE {
        set_cursor();
    }
    changed
}

// 0 = paused (flat), 1 = playing (waving), eased in between
pub fn energy(playing: bool) -> f32 {
    let now = Instant::now();
    let since = match PLAYING.get() {
        Some((was, since)) if was == playing => since,
        last => {
            // the very first look has nothing to fade from
            let settled = now.checked_sub(Duration::from_secs(1)).unwrap_or(now);
            let since = if last.is_some() { now } else { settled };
            PLAYING.set(Some((playing, since)));
            since
        }
    };
    let t = (since.elapsed().as_secs_f32() * 1000.0 / WAVE_MS).min(1.0);
    if !crate::prefs::read(|p| p.animations) {
        0.0
    } else if playing {
        t
    } else {
        1.0 - t
    }
}

pub fn seconds() -> f32 {
    CLOCK.elapsed().as_secs_f32()
}

// Short fades that need the fast frame timer
pub fn animating() -> bool {
    let recent = |at: Instant, ms: f32| at.elapsed().as_secs_f32() * 1000.0 < ms;
    HOT.get().is_some_and(|h| recent(h.1, FADE_MS))
        || PLAYING.get().is_some_and(|p| recent(p.1, WAVE_MS))
}

// A slower timer for the never ending wave, only while you can see it
pub fn keep_alive(hwnd: HWND, on: bool) {
    unsafe {
        if on && IsWindowVisible(hwnd).as_bool() {
            SetTimer(Some(hwnd), ALIVE, 33, None);
        } else {
            let _ = KillTimer(Some(hwnd), ALIVE);
        }
    }
}

// Text whose letters ride a wave. x is the left edge, or the middle if centered.
#[allow(clippy::too_many_arguments)]
pub fn wave_text(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    format: &IDWriteTextFormat,
    line: &str,
    (x, top, height): (f32, f32, f32),
    centered: bool,
    energy: f32,
) {
    let Ok(factory) =
        (unsafe { DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED) })
    else {
        return;
    };
    // left aligned, whatever the format says
    let layout = |part: &[u16]| unsafe {
        let layout = factory
            .CreateTextLayout(part, format, 4000.0, height)
            .ok()?;
        layout
            .SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING)
            .ok()?;
        Some(layout)
    };
    let wide = utf16(line);
    let Some(whole) = layout(&wide) else { return };
    let mut size = DWRITE_TEXT_METRICS::default();
    if unsafe { whole.GetMetrics(&mut size) }.is_err() {
        return;
    }
    let start = if centered { x - size.width / 2.0 } else { x };
    // Arabic, Hindi, Thai and friends join their letters, so they stay whole
    let split = line.chars().all(|c| c < '\u{590}' || c >= '\u{2E80}');
    let draw = |part: &[u16], left: f32, lift: f32| {
        if let Some(piece) = layout(part) {
            let origin = Vector2 {
                X: left,
                Y: top + lift,
            };
            unsafe {
                target.DrawTextLayout(origin, &piece, brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
        }
    };
    if !split || energy == 0.0 {
        draw(&wide, start, 0.0);
        return;
    }
    let mut at = 0;
    for (i, c) in line.chars().enumerate() {
        let len = c.len_utf16();
        let (mut px, mut py) = (0.0, 0.0);
        let mut hit = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            let _ = whole.HitTestTextPosition(at as u32, false, &mut px, &mut py, &mut hit);
        }
        let lift = (seconds() * 7.0 - i as f32 * 0.55).sin() * 2.2 * energy;
        draw(&wide[at..at + len], start + px, lift);
        at += len;
    }
}
