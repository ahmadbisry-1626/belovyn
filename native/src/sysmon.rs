use crate::ui::{Fonts, rgba, rounded, utf16};
use std::{cell::RefCell, time::Instant};
use sysinfo::{Disks, Networks, System};
use windows::Win32::Graphics::{
    Direct2D::{Common::*, *},
    DirectWrite::*,
};

const PAD: f32 = 16.0;

struct Monitor {
    system: System,
    networks: Networks,
    disks: Disks,
    read_at: Instant,
    down: f64, // bytes per second
    up: f64,
}

// Created the first time you open the page, sampled only while it's open
thread_local!(static MONITOR: RefCell<Option<Monitor>> = const { RefCell::new(None) });

pub fn sample() {
    MONITOR.with_borrow_mut(|slot| {
        let m = slot.get_or_insert_with(|| Monitor {
            system: System::new(),
            networks: Networks::new_with_refreshed_list(),
            disks: Disks::new_with_refreshed_list(),
            read_at: Instant::now(),
            down: 0.0,
            up: 0.0,
        });
        m.system.refresh_cpu_usage();
        m.system.refresh_memory();
        m.networks.refresh(true);
        m.disks.refresh(true);

        let seconds = m.read_at.elapsed().as_secs_f64().max(0.5);
        m.read_at = Instant::now();
        m.down = m.networks.values().map(|n| n.received()).sum::<u64>() as f64 / seconds;
        m.up = m.networks.values().map(|n| n.transmitted()).sum::<u64>() as f64 / seconds;
    });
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
    let text = |s: &str, color: u32, left: f32, top: f32, right: f32| unsafe {
        brush.SetColor(&rgba(color, alpha));
        target.DrawText(
            &utf16(s),
            &fonts.date,
            &D2D_RECT_F { left, top, right, bottom: top + 16.0 },
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    };
    let bar = |left: f32, top: f32, right: f32, part: f32| unsafe {
        let full = right - left;
        brush.SetColor(&rgba(0xffffff, 0.1 * alpha));
        target.FillRoundedRectangle(&rounded(left, top, full, 5.0, 2.5), brush);
        brush.SetColor(&rgba(if part > 0.85 { 0xf08a70 } else { 0x8bdfff }, alpha));
        target.FillRoundedRectangle(&rounded(left, top, full * part.clamp(0.0, 1.0), 5.0, 2.5), brush);
    };

    let right = width - PAD;
    text("‹ Back", 0x8bdfff, PAD, 90.0, 90.0);

    MONITOR.with_borrow(|slot| {
        let Some(m) = slot else { return };
        let (cpu, used, total) =
            (m.system.global_cpu_usage(), m.system.used_memory(), m.system.total_memory().max(1));

        text(&format!("CPU  {cpu:.0}%"), 0xdddddd, PAD, 108.0, right);
        bar(PAD, 126.0, right, cpu / 100.0);
        let memory = format!("Memory  {:.1} / {:.1} GB", gb(used), gb(total));
        text(&memory, 0xdddddd, PAD, 136.0, right);
        bar(PAD, 154.0, right, used as f32 / total as f32);
        let network = format!("Network  ↓ {}   ↑ {}", speed(m.down), speed(m.up));
        text(&network, 0xdddddd, PAD, 166.0, right);

        for (i, disk) in m.disks.iter().take(2).enumerate() {
            let y = 190.0 + 20.0 * i as f32;
            let size = disk.total_space().max(1);
            let used = size.saturating_sub(disk.available_space());
            let name = disk.mount_point().to_string_lossy();
            let label = format!("{name}  {:.0} / {:.0} GB", gb(used), gb(size));
            text(&label, 0x999999, PAD, y, PAD + 140.0);
            bar(PAD + 150.0, y + 6.0, right, used as f32 / size as f32);
        }
    });
}
