// Expanded header extras: CPU/GPU pill left of the eyes, pin button beside the gear
use crate::{
    fx,
    gpu::Gpu,
    sysmon, tools,
    ui::{Fonts, rgba, rounded, utf16},
};
use std::cell::{Cell, RefCell};
use windows::Win32::{
    Foundation::HWND,
    Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
    },
    UI::WindowsAndMessaging::IsWindowVisible,
};

thread_local! {
    static PINNED: Cell<bool> = const { Cell::new(false) };
    static GPU: RefCell<Option<Option<Gpu>>> = const { RefCell::new(None) };
    static STATS: Cell<(f32, Option<f32>)> = const { Cell::new((0.0, None)) };
}

pub fn pinned() -> bool {
    PINNED.get()
}

pub fn toggle_pin() {
    PINNED.set(!PINNED.get());
}

fn stats_rect(width: f32) -> [f32; 4] {
    [width / 2.0 - 190.0, 8.0, 146.0, 28.0]
}

fn pin_rect(width: f32) -> [f32; 4] {
    [width - 74.0, 9.0, 26.0, 26.0]
}

fn contains([x, y, w, h]: [f32; 4], px: f32, py: f32) -> bool {
    (x..x + w).contains(&px) && (y..y + h).contains(&py)
}

pub fn pin_hit(x: f32, y: f32, width: f32) -> bool {
    contains(pin_rect(width), x, y)
}

pub fn stats_hit(x: f32, y: f32, width: f32) -> bool {
    contains(stats_rect(width), x, y)
}

// Runs on the 1s tick. True when the numbers on screen changed.
pub fn sample(hwnd: HWND, tab: usize) -> bool {
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return false;
    }
    // the Tools pages may already be reading these, don't read twice
    if !(tab == 0 && tools::samples_cpu()) {
        sysmon::sample_quick();
    }
    let gpu = if tab == 0 && tools::system_open() {
        sysmon::gpu_usage()
    } else {
        GPU.with_borrow_mut(|slot| {
            let gpu = slot.get_or_insert_with(Gpu::new).as_mut()?;
            gpu.sample();
            gpu.usage
        })
    };
    let next = (sysmon::summary().0.round(), gpu.map(f32::round));
    STATS.replace(next) != next
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    let fill = |[x, y, w, h]: [f32; 4], radius: f32, color: u32| unsafe {
        brush.SetColor(&rgba(color, alpha));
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
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    };

    // stats pill
    let rect @ [x, y, _, h] = stats_rect(width);
    let zone = fx::zone(rect);
    fill(zone.rect, 14.0, 0x2B2635);
    zone.glow(target, brush, 14.0, alpha);
    let (cpu, gpu) = STATS.get();
    for (left, label, value) in [(x + 8.0, "CPU", Some(cpu)), (x + 76.0, "GPU", gpu)] {
        let color = if value.is_some_and(|v| v > 85.0) {
            0xF08A70
        } else {
            0xFFF6FA
        };
        let shown = value.map_or("--".into(), |v| format!("{v:.0}%"));
        text(label, &fonts.mini_label, 0x9A93A8, [left, y, 26.0, h]);
        text(&shown, &fonts.tile_title, color, [left + 30.0, y, 36.0, h]);
    }

    // pin button
    let rect = pin_rect(width);
    let on = pinned();
    fill(rect, 13.0, if on { 0xD4BBFF } else { 0x2B2635 });
    fx::zone(rect).glow(target, brush, 13.0, alpha);
    let (glyph, color) = if on {
        ("\u{E840}", 0x1E1B24)
    } else {
        ("\u{E718}", 0xC7BFD6)
    };
    text(glyph, &fonts.icon_centered, color, rect);
}
