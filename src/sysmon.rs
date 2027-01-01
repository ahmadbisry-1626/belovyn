use crate::ui::{Fonts, rgba, rounded, utf16};
use std::{
    cell::RefCell,
    time::{Duration, Instant},
};
use sysinfo::{Disks, Networks, System};
use windows::Win32::Graphics::{
    Direct2D::{Common::*, *},
    DirectWrite::*,
};

const PAD: f32 = 16.0;
const GAP: f32 = 8.0;

// Palet konsisten dengan tab Tools
const ACCENT_CPU: u32 = 0x9DF3C4; // mint
const ACCENT_RAM: u32 = 0xA6DAFF; // baby blue
const ACCENT_NET: u32 = 0xFFB3D9; // bubblegum pink
const ACCENT_DISK: u32 = 0xFFE599; // butter yellow
const ACCENT_WARN: u32 = 0xF08A70; // coral saat > 85%
const INK_DARK: u32 = 0x1E1B24;
const INK_MAIN: u32 = 0xFFF6FA;
const INK_SUB: u32 = 0xC8C0D6;

const HIST_LEN: usize = 16;
const DISK_EVERY: Duration = Duration::from_secs(10);

struct Monitor {
    system: System,
    networks: Option<Networks>,
    disks: Option<Disks>,
    read_at: Instant,
    disks_at: Instant,
    down: f64, // bytes per second
    up: f64,
    cpu_hist: [f32; HIST_LEN], // 64-byte ring buffer, zero heap alloc
    hist_idx: usize,
}

thread_local!(static MONITOR: RefCell<Option<Monitor>> = const { RefCell::new(None) });

fn init_monitor() -> Monitor {
    Monitor {
        system: System::new(),
        networks: None,
        disks: None,
        read_at: Instant::now(),
        disks_at: Instant::now(),
        down: 0.0,
        up: 0.0,
        cpu_hist: [0.0; HIST_LEN],
        hist_idx: 0,
    }
}

fn push_cpu(m: &mut Monitor, cpu: f32) {
    m.cpu_hist[m.hist_idx] = cpu.clamp(0.0, 100.0);
    m.hist_idx = (m.hist_idx + 1) % HIST_LEN;
}

pub fn sample() {
    MONITOR.with_borrow_mut(|slot| {
        let m = slot.get_or_insert_with(init_monitor);
        m.system.refresh_cpu_usage();
        m.system.refresh_memory();

        let cpu = m.system.global_cpu_usage();
        push_cpu(m, cpu);

        let disks = m.disks.get_or_insert_with(Disks::new_with_refreshed_list);
        if m.disks_at.elapsed() >= DISK_EVERY {
            disks.refresh(true);
            m.disks_at = Instant::now();
        }

        let seconds = m.read_at.elapsed().as_secs_f64().max(0.5);
        m.read_at = Instant::now();
        let networks = m
            .networks
            .get_or_insert_with(Networks::new_with_refreshed_list);
        networks.refresh(true);
        m.down = networks.values().map(|n| n.received()).sum::<u64>() as f64 / seconds;
        m.up = networks.values().map(|n| n.transmitted()).sum::<u64>() as f64 / seconds;
    });
}

// Ringan: cuma refresh CPU & RAM untuk kartu hero di grid Tools
pub fn sample_quick() {
    MONITOR.with_borrow_mut(|slot| {
        let m = slot.get_or_insert_with(init_monitor);
        m.system.refresh_cpu_usage();
        m.system.refresh_memory();
        let cpu = m.system.global_cpu_usage();
        push_cpu(m, cpu);
    });
}

// Mengembalikan (cpu_percent, ram_percent) dalam rentang 0.0..=100.0
pub fn summary() -> (f32, f32) {
    let needs_init = MONITOR.with_borrow(|slot| slot.is_none());
    if needs_init {
        sample_quick();
    }
    MONITOR.with_borrow(|slot| {
        let Some(m) = slot else { return (0.0, 0.0) };
        let cpu = m.system.global_cpu_usage().clamp(0.0, 100.0);
        let ram = (m.system.used_memory() as f32 / m.system.total_memory().max(1) as f32 * 100.0)
            .clamp(0.0, 100.0);
        (cpu, ram)
    })
}

fn speed(bytes: f64) -> String {
    if bytes >= 1_048_576.0 {
        format!("{:.1} MB/s", bytes / 1_048_576.0)
    } else {
        format!("{:.0} KB/s", bytes / 1024.0)
    }
}

fn gb(bytes: u64) -> f64 {
    bytes as f64 / 1_073_741_824.0
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    let draw_text = |s: &str, format: &IDWriteTextFormat, color: u32, rect: [f32; 4]| unsafe {
        let [left, top, right, bottom] = rect;
        brush.SetColor(&rgba(color, alpha));
        target.DrawText(
            &utf16(s),
            format,
            &D2D_RECT_F {
                left,
                top,
                right,
                bottom,
            },
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    };

    let draw_card = |x: f32, y: f32, w: f32, h: f32, accent: u32, r: f32| unsafe {
        let card = rounded(x, y, w, h, r);
        brush.SetColor(&rgba(accent, 0.11 * alpha));
        target.FillRoundedRectangle(&card, brush);
        brush.SetColor(&rgba(accent, 0.30 * alpha));
        target.DrawRoundedRectangle(&card, brush, 1.0, None);
    };

    let draw_badge = |bx: f32, by: f32, size: f32, accent: u32, glyph: &str| unsafe {
        brush.SetColor(&rgba(accent, 0.96 * alpha));
        target.FillRoundedRectangle(&rounded(bx, by, size, size, 8.0), brush);
        draw_text(
            glyph,
            &fonts.icon_centered,
            INK_DARK,
            [bx, by, bx + size, by + size],
        );
    };

    let draw_pill = |px: f32, py: f32, pw: f32, ph: f32, accent: u32, label: &str| unsafe {
        brush.SetColor(&rgba(accent, 0.22 * alpha));
        target.FillRoundedRectangle(&rounded(px, py, pw, ph, ph / 2.0), brush);
        draw_text(label, &fonts.mini_label, accent, [px, py, px + pw, py + ph]);
    };

    let draw_bar = |bx: f32, by: f32, bw: f32, bh: f32, part: f32, accent: u32| unsafe {
        let r = bh / 2.0;
        let clamped = part.clamp(0.0, 1.0);
        brush.SetColor(&rgba(0xFFFFFF, 0.10 * alpha));
        target.FillRoundedRectangle(&rounded(bx, by, bw, bh, r), brush);
        let fill_w = (bw * clamped).max(bh);
        let color = if clamped > 0.85 { ACCENT_WARN } else { accent };
        brush.SetColor(&rgba(color, 0.94 * alpha));
        target.FillRoundedRectangle(&rounded(bx, by, fill_w, bh, r), brush);
    };

    unsafe {
        // --- TOP STRIP (Back pill tetap di hitbox x < 90, y 86..108) ---
        brush.SetColor(&rgba(0x2B2635, alpha));
        target.FillRoundedRectangle(&rounded(PAD, 88.0, 62.0, 20.0, 10.0), brush);
        draw_text(
            "\u{2039} Back",
            &fonts.mini_label,
            INK_MAIN,
            [PAD, 88.0, PAD + 62.0, 108.0],
        );

        // Status pill kanan atas
        let lp_x = width - PAD - 56.0;
        brush.SetColor(&rgba(ACCENT_CPU, 0.16 * alpha));
        target.FillRoundedRectangle(&rounded(lp_x, 88.0, 56.0, 20.0, 10.0), brush);
        brush.SetColor(&rgba(ACCENT_CPU, alpha));
        target.FillRoundedRectangle(&rounded(lp_x + 9.0, 95.5, 5.0, 5.0, 2.5), brush);
        draw_text(
            "Live",
            &fonts.mini_label,
            ACCENT_CPU,
            [lp_x + 14.0, 88.0, lp_x + 52.0, 108.0],
        );
    }

    MONITOR.with_borrow(|slot| {
        let Some(m) = slot else { return };

        let cpu = m.system.global_cpu_usage().clamp(0.0, 100.0);
        let cpu_accent = if cpu > 85.0 { ACCENT_WARN } else { ACCENT_CPU };
        let used_mem = m.system.used_memory();
        let total_mem = m.system.total_memory().max(1);
        let ram_part = used_mem as f32 / total_mem as f32;
        let ram_pct = (ram_part * 100.0).clamp(0.0, 100.0);
        let ram_accent = if ram_part > 0.85 {
            ACCENT_WARN
        } else {
            ACCENT_RAM
        };

        // Geometry bento area: y = 114..244 (h = 130), equal left/right PAD = 16
        let top = 114.0;
        let area_h = 130.0;
        let row_h = 61.0; // 61*2 + 8 = 130
        let cpu_w = 168.0;
        let rx = PAD + cpu_w + GAP;
        let rw = width - PAD - rx; // 372 pada panel 580
        let half_w = (rw - GAP) / 2.0; // 182

        // --- 1. CPU HERO CARD (dengan 16-bar live sparkline) ---
        draw_card(PAD, top, cpu_w, area_h, cpu_accent, 16.0);
        draw_badge(PAD + 11.0, top + 11.0, 26.0, cpu_accent, "\u{E9D9}");
        draw_text(
            "CPU",
            &fonts.tile_title,
            INK_MAIN,
            [PAD + 44.0, top + 11.0, PAD + 110.0, top + 37.0],
        );
        draw_text(
            &format!("{cpu:.0}%"),
            &fonts.hero,
            INK_MAIN,
            [PAD + 12.0, top + 42.0, PAD + cpu_w - 12.0, top + 74.0],
        );

        // Mini sparkline 16 rounded bars
        let chart_x = PAD + 12.0;
        let chart_y = top + 82.0;
        let chart_w = cpu_w - 24.0;
        let chart_h = 36.0;
        let bar_gap = 2.5;
        let bar_w = (chart_w - bar_gap * (HIST_LEN as f32 - 1.0)) / HIST_LEN as f32;

        unsafe {
            for i in 0..HIST_LEN {
                let sample_val = m.cpu_hist[(m.hist_idx + i) % HIST_LEN];
                let frac = (sample_val / 100.0).clamp(0.08, 1.0);
                let bh = chart_h * frac;
                let bx = chart_x + (bar_w + bar_gap) * i as f32;
                let by = chart_y + chart_h - bh;
                let bar_color = if sample_val > 85.0 {
                    ACCENT_WARN
                } else {
                    ACCENT_CPU
                };
                // Makin baru makin terang
                let fade = 0.28 + 0.68 * (i as f32 / (HIST_LEN - 1) as f32);
                brush.SetColor(&rgba(bar_color, fade * alpha));
                target.FillRoundedRectangle(&rounded(bx, by, bar_w, bh, bar_w / 2.0), brush);
            }
        }

        // --- 2. MEMORY CARD (kanan atas) ---
        draw_card(rx, top, rw, row_h, ram_accent, 14.0);
        draw_badge(
            rx + 12.0,
            top + (row_h - 30.0) / 2.0,
            30.0,
            ram_accent,
            "\u{E950}",
        );
        let tx = rx + 51.0;
        let tr = rx + rw - 12.0;
        draw_text(
            "Memory",
            &fonts.tile_title,
            INK_MAIN,
            [tx, top + 11.0, tx + 62.0, top + 30.0],
        );
        draw_text(
            &format!("{:.1} / {:.1} GB", gb(used_mem), gb(total_mem)),
            &fonts.tile_sub,
            INK_SUB,
            [tx + 60.0, top + 12.0, tr - 50.0, top + 30.0],
        );
        draw_pill(
            tr - 42.0,
            top + 11.0,
            42.0,
            19.0,
            ram_accent,
            &format!("{ram_pct:.0}%"),
        );
        draw_bar(tx, top + 37.0, tr - tx, 8.0, ram_part, ram_accent);

        // --- 3. NETWORK CARD (kanan bawah kiri) ---
        let by = top + row_h + GAP;
        draw_card(rx, by, half_w, row_h, ACCENT_NET, 14.0);
        draw_badge(
            rx + 11.0,
            by + (row_h - 28.0) / 2.0,
            28.0,
            ACCENT_NET,
            "\u{E968}",
        );
        let ntx = rx + 47.0;
        let ntr = rx + half_w - 10.0;
        draw_text(
            "\u{2193}",
            &fonts.tile_title,
            ACCENT_CPU,
            [ntx, by + 11.0, ntx + 14.0, by + 30.0],
        );
        draw_text(
            &speed(m.down),
            &fonts.tile_title,
            INK_MAIN,
            [ntx + 14.0, by + 11.0, ntr, by + 30.0],
        );
        draw_text(
            "\u{2191}",
            &fonts.tile_title,
            ACCENT_NET,
            [ntx, by + 31.0, ntx + 14.0, by + 50.0],
        );
        draw_text(
            &speed(m.up),
            &fonts.tile_title,
            INK_MAIN,
            [ntx + 14.0, by + 31.0, ntr, by + 50.0],
        );

        // --- 4. STORAGE CARD (kanan bawah kanan) ---
        let sx = rx + half_w + GAP;
        let disks_slice: &[sysinfo::Disk] = m.disks.as_deref().unwrap_or(&[]);
        let disk_count = disks_slice.len().min(2);
        let first_part = disks_slice
            .first()
            .map(|d| {
                let total = d.total_space().max(1);
                total.saturating_sub(d.available_space()) as f32 / total as f32
            })
            .unwrap_or(0.0);
        let disk_accent = if first_part > 0.85 {
            ACCENT_WARN
        } else {
            ACCENT_DISK
        };
        draw_card(sx, by, half_w, row_h, disk_accent, 14.0);

        if disk_count <= 1 {
            draw_badge(
                sx + 11.0,
                by + (row_h - 28.0) / 2.0,
                28.0,
                disk_accent,
                "\u{EDA2}",
            );
            let stx = sx + 47.0;
            let str_r = sx + half_w - 10.0;
            if let Some(disk) = disks_slice.first() {
                let total = disk.total_space().max(1);
                let free = disk.available_space();
                let used = total.saturating_sub(free);
                let part = used as f32 / total as f32;
                let name = disk.mount_point().to_string_lossy();
                draw_text(
                    &name,
                    &fonts.tile_title,
                    INK_MAIN,
                    [stx, by + 10.0, stx + 44.0, by + 28.0],
                );
                draw_pill(
                    str_r - 38.0,
                    by + 10.0,
                    38.0,
                    17.0,
                    disk_accent,
                    &format!("{:.0}%", part * 100.0),
                );
                draw_bar(stx, by + 32.0, str_r - stx, 6.0, part, disk_accent);
                draw_text(
                    &format!("{:.0} GB left", gb(free)),
                    &fonts.tile_sub,
                    disk_accent,
                    [stx, by + 40.0, stx + 62.0, by + 55.0],
                );
                draw_text(
                    &format!("{:.0}/{:.0}G", gb(used), gb(total)),
                    &fonts.tile_sub,
                    INK_SUB,
                    [str_r - 52.0, by + 40.0, str_r, by + 55.0],
                );
            } else {
                draw_text(
                    "No disk",
                    &fonts.tile_sub,
                    INK_SUB,
                    [stx, by + 20.0, str_r, by + 40.0],
                );
            }
        } else {
            for (i, disk) in disks_slice.iter().take(2).enumerate() {
                let row_y = by + 10.0 + i as f32 * 23.0;
                let total = disk.total_space().max(1);
                let free = disk.available_space();
                let used = total.saturating_sub(free);
                let part = used as f32 / total as f32;
                let name = disk.mount_point().to_string_lossy();
                let d_color = if part > 0.85 {
                    ACCENT_WARN
                } else {
                    ACCENT_DISK
                };
                draw_text(
                    &name,
                    &fonts.tile_sub,
                    INK_MAIN,
                    [sx + 11.0, row_y, sx + 38.0, row_y + 12.0],
                );
                draw_text(
                    &format!("{:.0}G left", gb(free)),
                    &fonts.tile_sub,
                    d_color,
                    [sx + half_w - 58.0, row_y, sx + half_w - 10.0, row_y + 12.0],
                );
                draw_bar(sx + 11.0, row_y + 13.0, half_w - 22.0, 4.5, part, d_color);
            }
        }
    });
}
