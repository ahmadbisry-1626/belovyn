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
use windows_numerics::Matrix3x2;

const PAD: f32 = 16.0;
const GAP: f32 = 8.0;
const TOP: f32 = 92.0;
const TILE_W: f32 = 84.66; // 6 tiles + 5 gaps = 548
const TILE_H: f32 = 100.0;
const BAR_Y: f32 = TOP + TILE_H + GAP;
const BAR_H: f32 = 44.0;

const SURFACE: u32 = 0x2B2635;
const INK: u32 = 0xFFF6FA;
const MUTED: u32 = 0x9A93A8;
const ACCENT_SYSTEM: u32 = 0x9DF3C4; // mint
const ACCENT_RAM: u32 = 0xA6DAFF; // baby blue
const ACCENT_WARN: u32 = 0xF08A70; // above 85%

const APPS: [(&str, &str, u32); 6] = [
    ("Clipboard", "\u{E77F}", 0xE5A000), // amber
    ("Notes", "\u{E70B}", 0xFA7060),     // coral
    ("Timer", "\u{E916}", 0x3B8CF5),     // blue
    ("Calc", "\u{E8EF}", 0x8B5CF6),      // violet
    ("Pick", "\u{EF3C}", 0xE8559B),      // pink
    ("Draw", "\u{E70F}", 0x14B8A6),      // teal
];

thread_local!(static OPEN: Cell<Option<usize>> = const { Cell::new(None) });

// 0 = system bar, 1..=6 = app tiles
fn tile_rect(index: usize) -> (f32, f32, f32, f32) {
    match index {
        0 => (PAD, BAR_Y, 548.0, BAR_H),
        1..=6 => (
            PAD + (TILE_W + GAP) * (index - 1) as f32,
            TOP,
            TILE_W,
            TILE_H,
        ),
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

    let fill = |[x, y, w, h]: [f32; 4], radius: f32, color: u32, a: f32| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
        target.FillRoundedRectangle(&rounded(x, y, w, h, radius), brush);
    };
    let text = |s: &str, format: &IDWriteTextFormat, color: u32, [x, y, w, h]: [f32; 4]| unsafe {
        brush.SetColor(&rgba(color, alpha));
        let area = D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        target.DrawText(
            &utf16(s),
            format,
            &area,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    };

    // apps
    for (i, (label, glyph, accent)) in APPS.into_iter().enumerate() {
        let (x, y, w, h) = tile_rect(i + 1);
        let zone = fx::zone([x, y, w, h]);
        let hot = zone.amount > 0.0;
        fill(zone.rect, 18.0, SURFACE, if hot { 1.0 } else { 0.6 });
        // hairline edge, like your reference
        let [zx, zy, zw, zh] = zone.rect;
        unsafe {
            brush.SetColor(&rgba(0xFFFFFF, if hot { 0.16 } else { 0.07 } * alpha));
            target.DrawRoundedRectangle(&rounded(zx, zy, zw, zh, 18.0), brush, 1.0, None);
        }

        // solid badge that lifts a little on hover
        let lift = 3.0 * zone.amount;
        let badge = [x + (w - 44.0) / 2.0, y + 17.0 - lift, 44.0, 44.0];
        fill(badge, 22.0, accent, 1.0);

        let (cx, cy) = (badge[0] + 22.0, badge[1] + 22.0);
        unsafe {
            target.SetTransform(&Matrix3x2 {
                M11: 1.4,
                M12: 0.0,
                M21: 0.0,
                M22: 1.4,
                M31: cx * -0.4,
                M32: cy * -0.4,
            });
        }
        text(glyph, &fonts.icon_centered, 0xFFFFFF, badge);
        unsafe { target.SetTransform(&Matrix3x2::identity()) };

        let color = if hot { INK } else { 0xD6CFE2 };
        text(label, &fonts.body, color, [x, y + 70.0, w, 20.0]);
    }

    // system bar
    let (x, y, w, h) = tile_rect(0);
    let zone = fx::zone([x, y, w, h]);
    let hot = zone.amount > 0.0;
    fill(zone.rect, 16.0, SURFACE, if hot { 1.0 } else { 0.6 });

    let (cpu, ram) = sysmon::summary();
    let half = (w - 28.0) / 2.0;
    for (i, (name, pct, accent)) in [("CPU", cpu, ACCENT_SYSTEM), ("RAM", ram, ACCENT_RAM)]
        .into_iter()
        .enumerate()
    {
        let sx = x + half * i as f32;
        let bar = half - 100.0;
        let color = if pct > 85.0 { ACCENT_WARN } else { accent };
        text(name, &fonts.mini_label, MUTED, [sx + 12.0, y, 34.0, h]);
        fill([sx + 52.0, y + 19.0, bar, 6.0], 3.0, 0xFFFFFF, 0.1);
        let filled = (bar * (pct / 100.0).clamp(0.0, 1.0)).max(6.0);
        fill([sx + 52.0, y + 19.0, filled, 6.0], 3.0, color, 1.0);
        text(
            &format!("{pct:.0}%"),
            &fonts.body,
            INK,
            [sx + 56.0 + bar, y, 42.0, h],
        );
    }
    let chevron = if hot { INK } else { MUTED };
    text(
        "\u{E76C}",
        &fonts.icon_centered,
        chevron,
        [x + w - 28.0, y, 20.0, h],
    );
}

pub fn click(lp: LPARAM, scale: f32, width: f32) {
    let x = f32::from(lp.0 as i16) / scale;
    let y = f32::from((lp.0 >> 16) as i16) / scale;

    if OPEN.get().is_some() {
        if x < 90.0 && (86.0..108.0).contains(&y) {
            if OPEN.get() == Some(0) {
                if sysmon::back() {
                    return;
                }
                sysmon::close();
            }
            timers::finish();
            notes::finish();
            OPEN.set(None);
        } else {
            match OPEN.get() {
                Some(0) => sysmon::click(x, y, width),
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

pub fn samples_cpu() -> bool {
    matches!(OPEN.get(), None | Some(0))
}

pub fn show_monitor() {
    OPEN.set(Some(0));
    sysmon::sample();
}

pub fn system_open() -> bool {
    OPEN.get() == Some(0)
}
pub fn notes_open() -> bool {
    OPEN.get() == Some(2)
}

pub fn clipboard_open() -> bool {
    OPEN.get() == Some(1)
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
