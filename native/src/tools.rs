use crate::{
    calculator, clipboard, eyedropper, notes, pen, sysmon, timers,
    ui::{Fonts, rgba, rounded, utf16},
};
use std::cell::Cell;
use windows::Win32::{
    Foundation::LPARAM,
    Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
    },
};

const PAD: f32 = 16.0;
const GAP: f32 = 8.0;
const TOP: f32 = 92.0;
const TILE_H: f32 = 66.0;
const COLUMNS: usize = 4;

// label, Segoe MDL2 glyph, ready yet
const TOOLS: [(&str, &str, bool); 7] = [
    ("System", "\u{E9D9}", true),
    ("Clipboard", "\u{E77F}", true),
    ("Notes", "\u{E70B}", true),
    ("Timer", "\u{E916}", true),
    ("Calculator", "\u{E8EF}", true),
    ("Eyedropper", "\u{EF3C}", true),
    ("Draw", "\u{E70F}", true),
];

thread_local!(static OPEN: Cell<Option<usize>> = const { Cell::new(None) });

fn tile(index: usize, width: f32) -> (f32, f32, f32) {
    let w = (width - PAD * 2.0 - GAP * (COLUMNS - 1) as f32) / COLUMNS as f32;
    let x = PAD + (w + GAP) * (index % COLUMNS) as f32;
    let y = TOP + (TILE_H + GAP) * (index / COLUMNS) as f32;
    (x, y, w)
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    match OPEN.get() {
        Some(0) => return sysmon::draw(target, brush, fonts, width, alpha),
        Some(1) => return clipboard::draw(target, brush, fonts, width, alpha),
        Some(2) => return notes::draw(target, brush, fonts, width, alpha),
        Some(3) => return timers::draw(target, brush, fonts, width, alpha),
        Some(4) => return calculator::draw(target, brush, fonts, width, alpha),
        _ => {}
    }
    for (i, (label, glyph, ready)) in TOOLS.iter().enumerate() {
        let (x, y, w) = tile(i, width);
        let color = if *ready { 0x8bdfff } else { 0x555555 };
        unsafe {
            brush.SetColor(&rgba(0xffffff, 0.05 * alpha));
            target.FillRoundedRectangle(&rounded(x, y, w, TILE_H, 12.0), brush);
            brush.SetColor(&rgba(color, alpha));
            let text = |s: &str, format: &IDWriteTextFormat, rect: D2D_RECT_F| {
                target.DrawText(
                    &utf16(s),
                    format,
                    &rect,
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            };
            let icon_x = x + w / 2.0 - 6.0;
            let icon = D2D_RECT_F {
                left: icon_x,
                top: y + 12.0,
                right: icon_x + 16.0,
                bottom: y + 36.0,
            };
            text(glyph, &fonts.icon, icon);
            let name = D2D_RECT_F {
                left: x,
                top: y + 38.0,
                right: x + w,
                bottom: y + 58.0,
            };
            text(label, &fonts.body, name);
        }
    }
}

pub fn click(lp: LPARAM, scale: f32, width: f32) {
    let x = f32::from(lp.0 as i16) / scale;
    let y = f32::from((lp.0 >> 16) as i16) / scale;

    if OPEN.get().is_some() {
        // back button
        if x < 90.0 && (86.0..108.0).contains(&y) {
            OPEN.set(None);
        } else {
            match OPEN.get() {
                Some(1) => clipboard::click(x, y, width),
                Some(2) => notes::click(x, y, width),
                Some(3) => timers::click(x, y, width),
                Some(4) => calculator::click(x, y, width),
                _ => {}
            }
        }
        return;
    }
    let hit = (0..TOOLS.len()).find(|&i| {
        let (left, top, w) = tile(i, width);
        TOOLS[i].2 && (left..left + w).contains(&x) && (top..top + TILE_H).contains(&y)
    });
    if let Some(i) = hit {
        match i {
            5 => return eyedropper::start(),
            6 => return pen::start(),
            _ => {}
        }
        OPEN.set(Some(i));
        if i == 0 {
            sysmon::sample();
        }
    }
}

pub fn scroll(down: bool) {
    match OPEN.get() {
        Some(1) => clipboard::scroll(down),
        Some(2) => notes::scroll(down),
        _ => {}
    }
}

// Once a second while expanded. True if the screen needs a redraw.
pub fn tick() -> bool {
    let monitoring = OPEN.get() == Some(0);
    if monitoring {
        sysmon::sample();
    }
    monitoring
}
