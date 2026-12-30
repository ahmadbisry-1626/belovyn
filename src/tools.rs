use crate::{
    calculator, clipboard, eyedropper, fx, notes, pen, sysmon, timers,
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
const AREA_H: f32 = 152.0; // 260 - 92 (top) - 16 (bottom pad)

// Kiri hero System (176x152), kanan 3x2 kartu horizontal (116x72)
// Total lebar: 16 + 176 + 8 + (116*3 + 8*2) + 16 = 580 pas
const SYS_W: f32 = 176.0;
const CARD_W: f32 = 116.0;
const CARD_H: f32 = 72.0; // 72*2 + 8 = 152 pas
const BADGE: f32 = 30.0;

const ACCENT_SYSTEM: u32 = 0x9DF3C4; // mint
const ACCENT_CLIP: u32 = 0xFFE599; // butter yellow
const ACCENT_NOTES: u32 = 0xFFC4A3; // soft peach
const ACCENT_TIMER: u32 = 0xA6DAFF; // baby blue
const ACCENT_CALC: u32 = 0xD4BBFF; // soft lavender
const ACCENT_DROP: u32 = 0xFFB3D9; // bubblegum pink
const ACCENT_DRAW: u32 = 0xA8EDE2; // soft aqua
const ACCENT_WARN: u32 = 0xF08A70; // coral saat > 85%

thread_local!(static OPEN: Cell<Option<usize>> = const { Cell::new(None) });

fn tile_rect(index: usize) -> (f32, f32, f32, f32) {
    let gx = PAD + SYS_W + GAP;
    let col = |c: usize| gx + (CARD_W + GAP) * c as f32;
    let row = |r: usize| TOP + (CARD_H + GAP) * r as f32;

    match index {
        0 => (PAD, TOP, SYS_W, AREA_H),        // System (hero kiri)
        1 => (col(0), row(0), CARD_W, CARD_H), // Clipboard
        2 => (col(1), row(0), CARD_W, CARD_H), // Notes
        3 => (col(2), row(0), CARD_W, CARD_H), // Timer
        4 => (col(0), row(1), CARD_W, CARD_H), // Calc
        5 => (col(1), row(1), CARD_W, CARD_H), // Pick (Eyedropper)
        6 => (col(2), row(1), CARD_W, CARD_H), // Draw
        _ => (0.0, 0.0, 0.0, 0.0),
    }
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    if let Some(page) = OPEN.get() {
        match page {
            0 => sysmon::draw(target, brush, fonts, width, alpha),
            1 => clipboard::draw(target, brush, fonts, width, alpha),
            2 => notes::draw(target, brush, fonts, width, alpha),
            3 => timers::draw(target, brush, fonts, width, alpha),
            _ => calculator::draw(target, brush, fonts, width, alpha),
        }
        // every tool page has its Back button here
        fx::zone([PAD, 88.0, 62.0, 20.0]).glow(target, brush, 10.0, alpha);
        return;
    }

    let draw_text = |s: &str, format: &IDWriteTextFormat, rect: D2D_RECT_F| unsafe {
        target.DrawText(
            &utf16(s),
            format,
            &rect,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    };

    let draw_card = |x: f32, y: f32, w: f32, h: f32, accent: u32, r: f32| unsafe {
        let card = rounded(x, y, w, h, r);
        brush.SetColor(&rgba(accent, 0.12 * alpha));
        target.FillRoundedRectangle(&card, brush);
        brush.SetColor(&rgba(accent, 0.34 * alpha));
        target.DrawRoundedRectangle(&card, brush, 1.0, None);
    };

    let draw_bar = |bx: f32, by: f32, bw: f32, bh: f32, pct: f32, accent: u32| unsafe {
        let r = bh / 2.0;
        brush.SetColor(&rgba(0xFFFFFF, 0.11 * alpha));
        target.FillRoundedRectangle(&rounded(bx, by, bw, bh, r), brush);
        let fill_w = (bw * (pct / 100.0).clamp(0.0, 1.0)).max(bh);
        let color = if pct > 85.0 { ACCENT_WARN } else { accent };
        brush.SetColor(&rgba(color, 0.94 * alpha));
        target.FillRoundedRectangle(&rounded(bx, by, fill_w, bh, r), brush);
    };

    unsafe {
        // --- 0. SYSTEM HERO (LIVE CPU & RAM) ---
        let (x, y, w, h) = tile_rect(0);
        let (cpu, ram) = sysmon::summary();
        draw_card(x, y, w, h, ACCENT_SYSTEM, 16.0);

        // Icon badge kiri atas
        let bx = x + 12.0;
        let by = y + 12.0;
        brush.SetColor(&rgba(ACCENT_SYSTEM, 0.96 * alpha));
        target.FillRoundedRectangle(&rounded(bx, by, BADGE, BADGE, 9.0), brush);
        brush.SetColor(&rgba(0x1E1B24, alpha));
        draw_text(
            "\u{E9D9}",
            &fonts.icon_centered,
            D2D_RECT_F {
                left: bx,
                top: by,
                right: bx + BADGE,
                bottom: by + BADGE,
            },
        );

        // Pill "Live" kanan atas + titik indikator
        let px = x + w - 58.0;
        let py = y + 17.0;
        brush.SetColor(&rgba(ACCENT_SYSTEM, 0.2 * alpha));
        target.FillRoundedRectangle(&rounded(px, py, 46.0, 20.0, 10.0), brush);
        brush.SetColor(&rgba(ACCENT_SYSTEM, alpha));
        target.FillRoundedRectangle(&rounded(px + 8.0, py + 7.5, 5.0, 5.0, 2.5), brush);
        draw_text(
            "Live",
            &fonts.tile_sub,
            D2D_RECT_F {
                left: px + 16.0,
                top: py,
                right: px + 44.0,
                bottom: py + 20.0,
            },
        );

        // Angka CPU besar + label
        let cpu_str = format!("{cpu:.0}%");
        brush.SetColor(&rgba(0xFFF6FA, alpha));
        draw_text(
            &cpu_str,
            &fonts.hero,
            D2D_RECT_F {
                left: x + 12.0,
                top: y + 52.0,
                right: x + 98.0,
                bottom: y + 86.0,
            },
        );
        brush.SetColor(&rgba(0xC8C0D6, alpha));
        draw_text(
            "CPU",
            &fonts.tile_sub,
            D2D_RECT_F {
                left: x + 94.0,
                top: y + 63.0,
                right: x + w - 12.0,
                bottom: y + 82.0,
            },
        );
        draw_bar(x + 12.0, y + 89.0, w - 24.0, 6.0, cpu, ACCENT_SYSTEM);

        // Baris RAM live + bar kedua
        brush.SetColor(&rgba(0xC8C0D6, alpha));
        draw_text(
            "RAM",
            &fonts.tile_sub,
            D2D_RECT_F {
                left: x + 12.0,
                top: y + 106.0,
                right: x + 64.0,
                bottom: y + 122.0,
            },
        );
        let ram_str = format!("{ram:.0}%");
        brush.SetColor(&rgba(0xFFF6FA, alpha));
        draw_text(
            &ram_str,
            &fonts.tile_sub,
            D2D_RECT_F {
                left: x + w - 42.0,
                top: y + 106.0,
                right: x + w - 12.0,
                bottom: y + 122.0,
            },
        );
        draw_bar(x + 12.0, y + 126.0, w - 24.0, 5.0, ram, ACCENT_TIMER);

        // --- 1..=6. COMPACT 3x2 BENTO GRID ---
        let items = [
            (1usize, "Clipboard", "History", "\u{E77F}", ACCENT_CLIP),
            (2usize, "Notes", "Quick pad", "\u{E70B}", ACCENT_NOTES),
            (3usize, "Timer", "Focus", "\u{E916}", ACCENT_TIMER),
            (4usize, "Calc", "Math", "\u{E8EF}", ACCENT_CALC),
            (5usize, "Pick", "Color hex", "\u{EF3C}", ACCENT_DROP),
            (6usize, "Draw", "Sketch", "\u{E70F}", ACCENT_DRAW),
        ];

        for (idx, label, sub, glyph, accent) in items {
            let (x, y, w, h) = tile_rect(idx);
            draw_card(x, y, w, h, accent, 14.0);

            let bx = x + 9.0;
            let by = y + (h - BADGE) / 2.0;
            brush.SetColor(&rgba(accent, 0.96 * alpha));
            target.FillRoundedRectangle(&rounded(bx, by, BADGE, BADGE, 9.0), brush);
            brush.SetColor(&rgba(0x1E1B24, alpha));
            draw_text(
                glyph,
                &fonts.icon_centered,
                D2D_RECT_F {
                    left: bx,
                    top: by,
                    right: bx + BADGE,
                    bottom: by + BADGE,
                },
            );

            let tx = bx + BADGE + 8.0;
            let tr = x + w - 6.0;
            brush.SetColor(&rgba(0xFFF6FA, alpha));
            draw_text(
                label,
                &fonts.tile_title,
                D2D_RECT_F {
                    left: tx,
                    top: y + 18.0,
                    right: tr,
                    bottom: y + 36.0,
                },
            );
            brush.SetColor(&rgba(0xC8C0D6, alpha));
            draw_text(
                sub,
                &fonts.tile_sub,
                D2D_RECT_F {
                    left: tx,
                    top: y + 36.0,
                    right: tr,
                    bottom: y + 52.0,
                },
            );
        }

        for i in 0..7 {
            let (x, y, w, h) = tile_rect(i);
            let radius = if i == 0 { 16.0 } else { 14.0 };
            fx::zone([x, y, w, h]).glow(target, brush, radius, alpha);
        }
    }
}

pub fn click(lp: LPARAM, scale: f32, width: f32) {
    let x = f32::from(lp.0 as i16) / scale;
    let y = f32::from((lp.0 >> 16) as i16) / scale;

    if OPEN.get().is_some() {
        if x < 90.0 && (86.0..108.0).contains(&y) {
            timers::finish();
            notes::finish();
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

    let hit = (0..7).find(|&i| {
        let (left, top, w, h) = tile_rect(i);
        (left..left + w).contains(&x) && (top..top + h).contains(&y)
    });

    if let Some(i) = hit {
        match i {
            5 => return eyedropper::start(),
            6 => return pen::start(),
            _ => {}
        }
        OPEN.set(Some(i));
        if i == 2 {
            notes::enter();
        }
        if i == 0 {
            sysmon::sample();
        }
    }
}

pub fn typing() -> bool {
    matches!(OPEN.get(), Some(2 | 4)) || (OPEN.get() == Some(3) && timers::editing())
}

pub fn key(c: char) -> bool {
    match OPEN.get() {
        Some(2) => notes::key(c),
        Some(3) => timers::key(c),
        _ => calculator::key(c),
    }
}

pub fn notes_open() -> bool {
    OPEN.get() == Some(2)
}

pub fn keydown(vk: u32) -> bool {
    notes_open() && notes::keydown(vk)
}

pub fn show_timer() {
    OPEN.set(Some(3));
    timers::show_timer();
}

pub fn scroll(down: bool) {
    match OPEN.get() {
        Some(1) => clipboard::scroll(down),
        Some(2) => notes::scroll(down),
        Some(3) => timers::scroll(down),
        _ => {}
    }
}

pub fn tick() -> bool {
    match OPEN.get() {
        Some(0) => {
            sysmon::sample();
            true
        }
        None => {
            sysmon::sample_quick();
            true
        }
        _ => false,
    }
}
