// The full lyrics page inside the Media tab
use crate::{
    fx, lyrics,
    media::{self, Control, DEFAULT_TINT},
    ui::{Fonts, rgba, rounded, utf16},
};
use std::{cell::Cell, time::Instant};
use windows::Win32::Graphics::{
    Direct2D::{Common::*, *},
    DirectWrite::*,
};

const PAD: f32 = 16.0;
const TOP: f32 = 124.0; // lyrics area
const BOTTOM: f32 = 240.0;
const MIDDLE: f32 = (TOP + BOTTOM) / 2.0; // where the current line sits
const ROW: f32 = 24.0;
const SCROLL_MS: f32 = 300.0;
const BROWSE_SECS: u64 = 4; // then it follows the song again
const INK_MAIN: u32 = 0xFFF6FA;
const INK_SUB: u32 = 0xC8C0D6;
const CHIP_BG: u32 = 0x302A3B;

thread_local! {
    static OPEN: Cell<bool> = const { Cell::new(false) };
    // (from, to, started), counted in lines
    static SCROLL: Cell<(f32, f32, Option<Instant>)> = const { Cell::new((0.0, 0.0, None)) };
    // the line the wheel moved to, and when
    static BROWSE: Cell<Option<(usize, Instant)>> = const { Cell::new(None) };
    static FRESH: Cell<bool> = const { Cell::new(true) }; // jump, don't glide
}

pub fn is_open() -> bool {
    OPEN.get()
}

pub fn open() {
    OPEN.set(true);
    FRESH.set(true);
    BROWSE.set(None);
}

fn duration() -> f32 {
    if crate::prefs::read(|p| p.animations) {
        SCROLL_MS
    } else {
        1.0
    }
}

fn position() -> f32 {
    let (from, to, start) = SCROLL.get();
    let t = start.map_or(1.0, |s| {
        (s.elapsed().as_secs_f32() * 1000.0 / duration()).min(1.0)
    });
    from + (to - from) * (1.0 - (1.0 - t).powi(3))
}

// Keeps the frame timer running while the lines glide
pub fn animating() -> bool {
    let start = SCROLL.get().2;
    start.is_some_and(|s| s.elapsed().as_secs_f32() * 1000.0 < duration())
}

fn browsed() -> Option<usize> {
    BROWSE
        .get()
        .filter(|(_, at)| at.elapsed().as_secs() < BROWSE_SECS)
        .map(|(line, _)| line)
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    let text = |s: &str, format: &IDWriteTextFormat, color: u32, opacity: f32, r: [f32; 4]| unsafe {
        brush.SetColor(&rgba(color, opacity * alpha));
        target.DrawText(
            &utf16(s),
            format,
            &D2D_RECT_F {
                left: r[0],
                top: r[1],
                right: r[2],
                bottom: r[3],
            },
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    };

    let guard = media::now();
    let tint = guard.as_ref().map_or(DEFAULT_TINT, |t| t.tint);
    let (left, right) = (PAD + 14.0, width - PAD - 14.0);

    unsafe {
        let card = rounded(PAD, 90.0, width - PAD * 2.0, 154.0, 16.0);
        brush.SetColor(&rgba(tint, 0.13 * alpha));
        target.FillRoundedRectangle(&card, brush);
        brush.SetColor(&rgba(tint, 0.34 * alpha));
        target.DrawRoundedRectangle(&card, brush, 1.0, None);
        brush.SetColor(&rgba(CHIP_BG, alpha));
        target.FillRoundedRectangle(&rounded(PAD + 8.0, 98.0, 62.0, 20.0, 10.0), brush);
    }
    text(
        "\u{2039} Back",
        &fonts.mini_label,
        INK_MAIN,
        1.0,
        [PAD + 8.0, 98.0, PAD + 70.0, 118.0],
    );

    fx::zone([PAD + 8.0, 98.0, 62.0, 20.0]).glow(target, brush, 10.0, alpha);
    let energy = fx::energy(guard.as_ref().is_some_and(|t| t.playing));

    let Some(track) = guard.as_ref() else {
        text(
            "Nothing is playing",
            &fonts.body,
            INK_SUB,
            1.0,
            [left, TOP, right, BOTTOM],
        );
        return;
    };
    text(
        &track.title,
        &fonts.tile_title,
        INK_SUB,
        1.0,
        [PAD + 82.0, 98.0, right, 118.0],
    );

    // asked before `with`, which keeps the lyrics locked
    let sung = lyrics::sung(track);
    let found = lyrics::with(track, |lines, current| {
        let wanted = browsed().or(current).unwrap_or(0) as f32;
        if FRESH.replace(false) {
            SCROLL.set((wanted, wanted, None));
        } else if SCROLL.get().1 != wanted {
            SCROLL.set((position(), wanted, Some(Instant::now())));
        }
        let scroll = position();

        unsafe {
            let area = D2D_RECT_F {
                left,
                top: TOP,
                right,
                bottom: BOTTOM,
            };
            target.PushAxisAlignedClip(&area, D2D1_ANTIALIAS_MODE_ALIASED);
        }
        for (i, (_, line)) in lines.iter().enumerate() {
            let offset = i as f32 - scroll;
            if offset.abs() > 3.0 {
                continue;
            }
            let y = MIDDLE + offset * ROW;
            let rect = [left, y - ROW / 2.0, right, y + ROW / 2.0];
            // only lines fully inside the area can be clicked
            if rect[1] >= TOP - 2.0 && rect[3] <= BOTTOM + 2.0 {
                let row = [left - 6.0, rect[1] + 1.0, right - left + 12.0, ROW - 2.0];
                fx::zone(row).glow(target, brush, 8.0, alpha);
            }
            if current == Some(i) {
                unsafe { brush.SetColor(&rgba(tint, alpha)) };
                let place = (left, rect[1], ROW);
                fx::wave_text(target, brush, &fonts.time, line, place, false, sung, energy);
            } else {
                // further away is fainter
                let fade = (0.75 - 0.22 * offset.abs()).max(0.2);
                text(line, &fonts.label, INK_MAIN, fade, rect);
            }
        }
        unsafe { target.PopAxisAlignedClip() };
    });
    if found.is_none() {
        text(
            "No synced lyrics for this song",
            &fonts.body,
            INK_SUB,
            1.0,
            [left, TOP, right, BOTTOM],
        );
    }
}

pub fn click(x: f32, y: f32) {
    if (PAD + 8.0..PAD + 70.0).contains(&x) && (96.0..120.0).contains(&y) {
        OPEN.set(false);
        return;
    }
    if !(TOP..BOTTOM).contains(&y) {
        return;
    }
    // click a line to jump there
    let line = (position() + (y - MIDDLE) / ROW).round();
    if line < 0.0 {
        return;
    }
    let start = media::now()
        .as_ref()
        .and_then(|t| lyrics::with(t, |lines, _| lines.get(line as usize).map(|l| l.0)))
        .flatten();
    if let Some(ms) = start {
        BROWSE.set(None);
        media::send(Control::Seek(ms));
    }
}

// Mouse wheel. False when the page is closed, so the wheel can do volume.
pub fn scroll(down: bool) -> bool {
    if !OPEN.get() {
        return false;
    }
    let count = media::now()
        .as_ref()
        .and_then(|t| lyrics::with(t, |lines, _| lines.len()))
        .unwrap_or(0);
    let now = position().round() as usize;
    let next = if down { now + 1 } else { now.saturating_sub(1) };
    BROWSE.set(Some((next.min(count.saturating_sub(1)), Instant::now())));
    true
}
