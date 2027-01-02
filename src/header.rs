// Expanded header extras: CPU/GPU pill left of the eyes, pin button beside the gear
use crate::{
    fx, gpu, sysmon, tools,
    ui::{Fonts, rgba, rounded, utf16},
};
use std::cell::Cell;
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
    static STATS: Cell<(f32, f32, Option<f32>)> = const { Cell::new((0.0, 0.0, None)) };
}

pub fn pinned() -> bool {
    PINNED.get()
}

pub fn toggle_pin() {
    PINNED.set(!PINNED.get());
}

fn stats_rect(width: f32) -> [f32; 4] {
    [width / 2.0 - 208.0, 8.0, 182.0, 28.0]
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
pub fn sample(hwnd: HWND, tab: usize, expanded: bool) -> bool {
    if !expanded || !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return false;
    }
    // the Tools pages may already be reading these, don't read twice
    if !(tab == 0 && tools::samples_cpu()) {
        sysmon::sample_quick();
    }
    let gpu = if tab == 0 && tools::system_open() {
        gpu::usage()
    } else {
        gpu::sample()
    };
    let (cpu, ram) = sysmon::summary();
    let next = (cpu.round(), ram.round(), gpu.map(f32::round));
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
    let text_w = |s: &[u16], format: &IDWriteTextFormat, color: u32, [x, y, w, h]: [f32; 4]| unsafe {
        brush.SetColor(&rgba(color, alpha));
        let area = D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        target.DrawText(
            s,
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
    crate::ui::surface(target, brush, zone.rect, 14.0, !crate::ui::glass(), alpha);
    zone.glow(target, brush, 14.0, alpha);
    let (cpu, ram, gpu) = STATS.get();
    const LABEL_CPU: windows::core::PCWSTR = windows::core::w!("CPU");
    const LABEL_RAM: windows::core::PCWSTR = windows::core::w!("RAM");
    const LABEL_GPU: windows::core::PCWSTR = windows::core::w!("GPU");
    const DASH: windows::core::PCWSTR = windows::core::w!("--");
    let (label_cpu, label_ram, label_gpu, dash) = unsafe {
        (
            LABEL_CPU.as_wide(),
            LABEL_RAM.as_wide(),
            LABEL_GPU.as_wide(),
            DASH.as_wide(),
        )
    };
    for (left, label, value) in [
        (x + 6.0, label_cpu, Some(cpu)),
        (x + 64.0, label_ram, Some(ram)),
        (x + 122.0, label_gpu, gpu),
    ] {
        let color = if value.is_some_and(|v| v > 85.0) {
            0xF08A70
        } else {
            0xFFF6FA
        };
        let mut buf = [0u16; 6];
        let shown: &[u16] = match value {
            Some(v) => format_pct(v, &mut buf),
            None => dash,
        };
        text_w(label, &fonts.mini_label, 0x9A93A8, [left, y, 22.0, h]);
        text_w(shown, &fonts.tile_title, color, [left + 25.0, y, 32.0, h]);
    }

    // pin button
    let rect = pin_rect(width);
    let on = pinned();
    if on {
        fill(rect, 13.0, 0xD4BBFF);
    } else {
        crate::ui::surface(target, brush, rect, 13.0, !crate::ui::glass(), alpha);
    }
    fx::zone(rect).glow(target, brush, 13.0, alpha);
    let (glyph, color) = if on {
        ("\u{E840}", 0x1E1B24)
    } else {
        ("\u{E718}", 0xC7BFD6)
    };
    text_w(&utf16(glyph), &fonts.icon_centered, color, rect);
}

fn format_pct(v: f32, buf: &mut [u16; 6]) -> &[u16] {
    let n = (v.round().clamp(0.0, 999.0)) as u16;
    let mut len = 0;
    if n >= 100 {
        buf[len] = b'0' as u16 + (n / 100);
        len += 1;
        buf[len] = b'0' as u16 + ((n / 10) % 10);
        len += 1;
    } else if n >= 10 {
        buf[len] = b'0' as u16 + (n / 10);
        len += 1;
    }
    buf[len] = b'0' as u16 + (n % 10);
    len += 1;
    buf[len] = b'%' as u16;
    len += 1;
    &buf[..len]
}
