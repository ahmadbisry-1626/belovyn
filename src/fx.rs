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
use windows_numerics::{Matrix3x2, Vector2};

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
    let grow = if amount > 0.0 && DOWN.get() {
        -1.5
    } else {
        0.0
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

// The highlighted lyric: a swell rolls through the letters as they are sung.
// x is the left edge, or the middle if centered. sung goes from 0 to 1.
#[allow(clippy::too_many_arguments)]
pub fn wave_text(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    format: &IDWriteTextFormat,
    line: &str,
    (x, top, height): (f32, f32, f32),
    centered: bool,
    sung: f32,
    energy: f32,
) {
    const SWELL: f32 = 0.14; // biggest letter is 14% larger
    const SPREAD: f32 = 3.0; // wider = gentler slope between letters
    const UNSUNG: f32 = 0.55; // how faint the letters still to come are

    struct CachedWave {
        line: String,
        height: u32,
        whole: IDWriteTextLayout,
        total: f32,
        join: bool,
        letters: Vec<(f32, IDWriteTextLayout)>,
    }

    thread_local! {
        static DW_FACTORY: RefCell<Option<IDWriteFactory>> = const { RefCell::new(None) };
        static WAVE_CACHE: RefCell<Option<CachedWave>> = const { RefCell::new(None) };
    }

    let factory = DW_FACTORY.with_borrow_mut(|slot| {
        if slot.is_none() {
            *slot =
                unsafe { DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED) }.ok();
        }
        slot.clone()
    });
    let Some(factory) = factory else { return };

    // without snapping to pixels, growing letters don't jitter
    let draw = |piece: &IDWriteTextLayout, left: f32, lift: f32| unsafe {
        let origin = Vector2 {
            X: left,
            Y: top + lift,
        };
        target.DrawTextLayout(origin, piece, brush, D2D1_DRAW_TEXT_OPTIONS_NO_SNAP);
    };

    let h_bits = height.to_bits();
    WAVE_CACHE.with_borrow_mut(|slot| {
        let hit = slot
            .as_ref()
            .is_some_and(|c| c.line == line && c.height == h_bits);
        if !hit {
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
            let Some(whole) = layout(&wide) else {
                *slot = None;
                return;
            };
            let mut size = DWRITE_TEXT_METRICS::default();
            if unsafe { whole.GetMetrics(&mut size) }.is_err() {
                *slot = None;
                return;
            }
            let total = size.widthIncludingTrailingWhitespace;
            // Arabic, Hindi, Thai and friends join their letters, so they stay whole
            let join = !line
                .chars()
                .all(|c| c < '\u{590}' || c >= '\u{2E80}' || c == '•');
            let mut letters = Vec::new();
            if !join {
                let start_of = |at: usize| {
                    let (mut px, mut py) = (0.0, 0.0);
                    let mut hit = DWRITE_HIT_TEST_METRICS::default();
                    unsafe {
                        let _ =
                            whole.HitTestTextPosition(at as u32, false, &mut px, &mut py, &mut hit);
                    }
                    px
                };
                let mut at = 0;
                for c in line.chars() {
                    let end = at + c.len_utf16();
                    let next = if end == wide.len() {
                        total
                    } else {
                        start_of(end)
                    };
                    if let Some(piece) = layout(&wide[at..end]) {
                        letters.push((next - start_of(at), piece));
                    }
                    at = end;
                }
            }
            *slot = Some(CachedWave {
                line: line.to_string(),
                height: h_bits,
                whole,
                total,
                join,
                letters,
            });
        }

        let Some(cached) = slot.as_ref() else { return };
        if cached.join {
            draw(
                &cached.whole,
                if centered { x - cached.total / 2.0 } else { x },
                0.0,
            );
            return;
        }

        // the crest starts just before the first letter and leaves after the last
        let count = cached.letters.len() as f32;
        let head = sung * (count + SPREAD * 4.0) - SPREAD * 2.0;

        // neighbours make room, so big letters never overlap
        let grown: f32 = cached
            .letters
            .iter()
            .enumerate()
            .map(|(i, (width, _))| {
                let near = (-((i as f32 - head) / SPREAD).powi(2)).exp();
                width * (1.0 + SWELL * energy * near)
            })
            .sum();
        let mut left = if centered { x - grown / 2.0 } else { x };
        let baseline = top + height * 0.65;

        for (i, (width, piece)) in cached.letters.iter().enumerate() {
            let near = (-((i as f32 - head) / SPREAD).powi(2)).exp();
            let scale = 1.0 + SWELL * energy * near;
            let middle = left + width * scale / 2.0;
            left += width * scale;
            let lit = (head - i as f32 + 0.5).clamp(0.0, 1.0);
            let start = middle - width / 2.0;
            unsafe {
                // scale the letter around its own feet
                target.SetTransform(&Matrix3x2 {
                    M11: scale,
                    M12: 0.0,
                    M21: 0.0,
                    M22: scale,
                    M31: middle * (1.0 - scale),
                    M32: baseline * (1.0 - scale),
                });
                // soft glow around the letters on the crest
                let glow = near * energy * 0.07;
                if glow > 0.02 {
                    brush.SetOpacity(glow);
                    for (dx, dy) in [(-1.2, 0.0), (1.2, 0.0), (0.0, -1.2), (0.0, 1.2)] {
                        draw(piece, start + dx, dy);
                    }
                }
                brush.SetOpacity(UNSUNG + (1.0 - UNSUNG) * lit);
            }
            draw(piece, start, 0.0);
        }
    });
    unsafe {
        brush.SetOpacity(1.0);
        target.SetTransform(&Matrix3x2::identity());
    }
}
