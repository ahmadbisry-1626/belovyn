use crate::{
    gpu,
    ui::{Fonts, rgba, rounded, utf16},
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::OsStr,
    time::{Duration, Instant},
};
use sysinfo::{Disks, Networks, ProcessRefreshKind, ProcessesToUpdate, System};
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
        sample_extra(&mut m.system);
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

    draw_extra(target, brush, fonts, width, alpha);
    if PROCS.get() {
        return;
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

// ---------- GPU + top RAM apps ----------
use crate::shelf::{Icon, load_icon};
use std::{path::PathBuf, sync::Mutex, thread};
use sysinfo::UpdateKind;
use windows::Win32::{
    Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
    System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
};
const EVERY_PROCS: Duration = Duration::from_secs(2);

struct App {
    name: String,
    bytes: u64,
    cpu: f32,
    count: u32,
}

static LOADED: Mutex<Vec<(String, Option<Icon>)>> = Mutex::new(Vec::new());
const COLORS: [u32; 5] = [0xA6DAFF, 0xC9B6FF, 0xFFB3D9, 0xFFE599, 0x9DF3C4];
const RAM: usize = 0;
const CPU: usize = 1;

#[derive(Default)]
struct Extra {
    top: [Vec<App>; 2],                          // by RAM, by CPU
    icons: HashMap<String, Option<ID2D1Bitmap>>, // None = loading or no icon
    private_buf: Vec<u8>,                        // reused NtQuerySystemInformation buffer
    prev_cpu: HashMap<u32, u64>,                 // previous UserTime + KernelTime (100ns units)
    prev_cpu_at: Option<Instant>,
    procs_at: Option<Instant>,
    samples: u32, // CPU usage needs two readings
}

thread_local! {
    static EXTRA: RefCell<Option<Extra>> = const { RefCell::new(None) };
    static PROCS: Cell<bool> = const { Cell::new(false) };
    static MODE: Cell<usize> = const { Cell::new(RAM) };
}

// Reads per-PID (Private Working Set bytes, UserTime + KernelTime in 100ns) via NtQuerySystemInformation.
#[cfg(target_arch = "x86_64")]
fn process_snapshot(buf: &mut Vec<u8>) -> Option<HashMap<u32, (u64, u64)>> {
    const SYSTEM_PROCESS_INFORMATION: u32 = 5;
    const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
    const OFF_NEXT: usize = 0x00;
    const OFF_PRIVATE_WS: usize = 0x08;
    const OFF_USER_TIME: usize = 0x28;
    const OFF_KERNEL_TIME: usize = 0x30;
    const OFF_PID: usize = 0x50;
    const MIN_ENTRY: usize = 0x58;

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQuerySystemInformation(
            class: u32,
            info: *mut u8,
            len: u32,
            return_len: *mut u32,
        ) -> i32;
    }

    if buf.len() < 128 * 1024 {
        buf.resize(128 * 1024, 0);
    }
    let mut needed = 0u32;
    let mut ok = false;
    for _ in 0..8 {
        let status = unsafe {
            NtQuerySystemInformation(
                SYSTEM_PROCESS_INFORMATION,
                buf.as_mut_ptr(),
                buf.len() as u32,
                &mut needed,
            )
        };
        if status == 0 {
            ok = true;
            break;
        }
        if status == STATUS_INFO_LENGTH_MISMATCH {
            let next = (needed as usize).max(buf.len() * 2) + 16 * 1024;
            buf.resize(next, 0);
            continue;
        }
        return None;
    }
    if !ok {
        return None;
    }

    let mut map = HashMap::new();
    let mut off = 0usize;
    while off + MIN_ENTRY <= buf.len() {
        let base = unsafe { buf.as_ptr().add(off) };
        let next = unsafe { (base.add(OFF_NEXT) as *const u32).read_unaligned() } as usize;
        let private_ws = unsafe { (base.add(OFF_PRIVATE_WS) as *const i64).read_unaligned() };
        let user_t = unsafe { (base.add(OFF_USER_TIME) as *const i64).read_unaligned() };
        let kernel_t = unsafe { (base.add(OFF_KERNEL_TIME) as *const i64).read_unaligned() };
        let pid = unsafe { (base.add(OFF_PID) as *const usize).read_unaligned() } as u32;
        if pid != 0 && private_ws >= 0 {
            let cpu_100ns = (user_t.max(0) as u64).saturating_add(kernel_t.max(0) as u64);
            map.insert(pid, (private_ws as u64, cpu_100ns));
        }
        if next == 0 {
            break;
        }
        off += next;
    }
    Some(map)
}

#[cfg(not(target_arch = "x86_64"))]
fn process_snapshot(_buf: &mut Vec<u8>) -> Option<HashMap<u32, (u64, u64)>> {
    None
}

fn sample_extra(system: &mut System) {
    gpu::sample();
    EXTRA.with_borrow_mut(|slot| {
        let e = slot.get_or_insert_with(Extra::default);
        if e.samples >= 2 && e.procs_at.is_some_and(|at| at.elapsed() < EVERY_PROCS) {
            return;
        }
        let now = Instant::now();
        e.procs_at = Some(now);
        e.samples = e.samples.saturating_add(1);
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .with_memory()
                .with_cpu()
                .with_exe(UpdateKind::OnlyIfNotSet),
        );
        // sysinfo counts 100% per core, Task Manager 100% for the whole CPU
        let cores = thread::available_parallelism().map_or(1, |n| n.get()) as f64;
        let snapshot = process_snapshot(&mut e.private_buf);
        let elapsed_secs = e
            .prev_cpu_at
            .map(|t| now.duration_since(t).as_secs_f64())
            .filter(|&s| s > 0.01);
        let cpu_denom = elapsed_secs.map(|s| s * 100_000.0 * cores);

        // group by name, so Chrome shows once
        let mut apps: HashMap<&OsStr, (u64, f32, u32, Option<&std::path::Path>)> = HashMap::new();
        for (pid, p) in system.processes() {
            let id = pid.as_u32();
            if id == 0 {
                continue; // the idle process
            }
            let app = apps.entry(p.name()).or_default();
            if let Some((private_ws, cpu_100ns)) = snapshot.as_ref().and_then(|s| s.get(&id).copied())
            {
                app.0 += private_ws;
                if let (Some(denom), Some(prev)) = (cpu_denom, e.prev_cpu.get(&id).copied()) {
                    let delta = cpu_100ns.saturating_sub(prev) as f64;
                    app.1 += (delta / denom) as f32;
                }
            } else {
                app.0 += p.memory();
                app.1 += p.cpu_usage() / cores as f32;
            }
            app.2 += 1;
            app.3 = app.3.or(p.exe());
        }
        if let Some(snap) = snapshot {
            e.prev_cpu.clear();
            e.prev_cpu.extend(snap.into_iter().map(|(id, (_, cpu))| (id, cpu)));
            e.prev_cpu_at = Some(now);
        }
        let mut apps: Vec<_> = apps.into_iter().collect();

        let mut wanted: Vec<(String, PathBuf)> = Vec::new();
        for mode in [RAM, CPU] {
            if mode == RAM {
                apps.sort_unstable_by_key(|a| std::cmp::Reverse(a.1.0));
            } else {
                apps.sort_unstable_by(|a, b| b.1.1.total_cmp(&a.1.1));
            }
            e.top[mode].clear();
            for &(name, (bytes, cpu, count, path)) in apps.iter().take(5) {
                let mut name = name.to_string_lossy().trim_end_matches(".exe").to_string();
                if name.as_bytes().first().is_some_and(u8::is_ascii_lowercase) {
                    if let Some(first) = name.get_mut(0..1) {
                        first.make_ascii_uppercase();
                    }
                }
                if let Some(path) = path
                    && !e.icons.contains_key(&name)
                {
                    e.icons.insert(name.clone(), None);
                    wanted.push((name.clone(), path.to_path_buf()));
                }
                e.top[mode].push(App {
                    name,
                    bytes,
                    cpu,
                    count,
                });
            }
        }
        load_icons(wanted);
    });
}

// Off the UI thread, because reading an icon can hit the disk
fn load_icons(wanted: Vec<(String, PathBuf)>) {
    if wanted.is_empty() {
        return;
    }
    thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        for (name, path) in wanted {
            let icon = load_icon(&path.to_string_lossy()).ok();
            LOADED
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((name, icon));
        }
        unsafe { CoUninitialize() };
    });
}

fn bitmap(target: &ID2D1RenderTarget, icon: Icon) -> Option<ID2D1Bitmap> {
    let properties = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    let size = D2D_SIZE_U {
        width: icon.width,
        height: icon.height,
    };
    let pixels = icon.pixels.as_ptr().cast();
    unsafe { target.CreateBitmap(size, Some(pixels), icon.width * 4, &properties) }.ok()
}


// Frees the process list and GPU handles when the monitor is closed
pub fn close() {
    PROCS.set(false);
    EXTRA.take();
}

// Back button: true if it only left the Top apps page
pub fn back() -> bool {
    PROCS.replace(false)
}

pub fn click(x: f32, y: f32, width: f32) {
    let right = width - PAD;
    let [left, top, w, h] = toggle_rect(PROCS.get(), right);
    if (left..left + w).contains(&x) && (top..top + h).contains(&y) {
        MODE.set(if x < left + w / 2.0 { RAM } else { CPU });
    } else if !PROCS.get() && (PREVIEW_X..right).contains(&x) && (252.0..334.0).contains(&y) {
        PROCS.set(true);
    }
}

const PREVIEW_X: f32 = PAD + 220.0 + GAP;

// in the header of the full page (beside "Live"), or of the preview card
fn toggle_rect(page: bool, right: f32) -> [f32; 4] {
    if page {
        [right - 152.0, 88.0, 88.0, 20.0]
    } else {
        [right - 98.0, 256.0, 88.0, 20.0]
    }
}

fn draw_extra(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    let text = |s: &str, format: &IDWriteTextFormat, color: u32, [l, t, r, b]: [f32; 4]| unsafe {
        brush.SetColor(&rgba(color, alpha));
        let area = D2D_RECT_F {
            left: l,
            top: t,
            right: r,
            bottom: b,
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
    let fill = |[x, y, w, h]: [f32; 4], radius: f32, color: u32, a: f32| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
        target.FillRoundedRectangle(&rounded(x, y, w, h, radius), brush);
    };
    // app icon, or its first letter when Windows won't give one
    let icon = |e: &Extra, name: &str, color: u32, x: f32, y: f32, size: f32| {
        if let Some(Some(image)) = e.icons.get(name) {
            let area = D2D_RECT_F {
                left: x,
                top: y,
                right: x + size,
                bottom: y + size,
            };
            unsafe {
                target.DrawBitmap(
                    image,
                    Some(&area),
                    alpha,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                )
            };
        } else {
            fill([x, y, size, size], size * 0.3, color, 0.9);
            let first = name.get(0..1).unwrap_or("?");
            text(
                first,
                &fonts.mini_label,
                0x1E1B24,
                [x, y, x + size, y + size],
            );
        }
    };
    let short = |name: &str, max: usize| match name.char_indices().nth(max) {
        Some((at, _)) => format!("{}\u{2026}", &name[..at]),
        None => name.to_string(),
    };
    let right = width - PAD;
    let page = PROCS.get();
    let mode = MODE.get();
    let title = if mode == RAM {
        "Top RAM apps"
    } else {
        "Top CPU apps"
    };
    let toggle = || {
        let rect @ [x, y, w, h] = toggle_rect(page, right);
        crate::fx::zone(rect);
        fill(rect, h / 2.0, 0xFFFFFF, 0.08);
        let half = w / 2.0;
        fill(
            [x + half * mode as f32 + 2.0, y + 2.0, half - 4.0, h - 4.0],
            8.0,
            ACCENT_RAM,
            0.95,
        );
        for (i, label) in ["RAM", "CPU"].into_iter().enumerate() {
            let color = if i == mode { 0x1E1B24 } else { INK_SUB };
            let left = x + half * i as f32;
            text(
                label,
                &fonts.mini_label,
                color,
                [left, y, left + half, y + h],
            );
        }
    };

    EXTRA.with_borrow_mut(|slot| {
        let Some(e) = slot else { return };
        for (name, loaded) in LOADED.lock().unwrap_or_else(|e| e.into_inner()).drain(..) {
            e.icons.insert(name, loaded.and_then(|i| bitmap(target, i)));
        }
        let ready = e.samples >= 2;
        let value = |app: &App| {
            if mode == RAM {
                format!("{:.0} MB", app.bytes as f64 / 1_048_576.0)
            } else if ready {
                format!("{:.1}%", app.cpu)
            } else {
                "--".into()
            }
        };

        if page {
            text(
                title,
                &fonts.tile_title,
                INK_MAIN,
                [PAD + 74.0, 89.0, right - 160.0, 108.0],
            );
            toggle();
            let (used, total, cpu) = MONITOR.with_borrow(|m| {
                m.as_ref().map_or((0, 1, 0.0), |m| {
                    let s = &m.system;
                    (
                        s.used_memory(),
                        s.total_memory().max(1),
                        s.global_cpu_usage(),
                    )
                })
            });
            let full = right - PAD;
            let part = |bytes: u64, cpu: f32| {
                let p = if mode == RAM {
                    bytes as f32 / total as f32
                } else {
                    cpu / 100.0
                };
                p.clamp(0.0, 1.0)
            };

            // usage map: one colour per app, grey for everything else in use
            fill([PAD, 118.0, full, 10.0], 5.0, 0xFFFFFF, 0.07);
            fill(
                [PAD, 118.0, full * part(used, cpu), 10.0],
                5.0,
                0xFFFFFF,
                0.16,
            );
            let mut x = PAD;
            for (app, color) in e.top[mode].iter().zip(COLORS) {
                let w = (full * part(app.bytes, app.cpu)).min(right - x);
                if w > 0.5 {
                    fill([x, 118.0, (w - 2.0).max(2.0), 10.0], 3.0, color, 1.0);
                    x += w;
                }
            }
            let caption = if mode == RAM {
                format!("{:.1} of {:.1} GB in use", gb(used), gb(total))
            } else {
                format!("{cpu:.0}% of CPU in use")
            };
            text(
                &caption,
                &fonts.tile_sub,
                INK_SUB,
                [PAD, 132.0, right, 147.0],
            );

            for (i, app) in e.top[mode].iter().enumerate() {
                let y = 150.0 + i as f32 * 39.0;
                fill([PAD, y, full, 36.0], 12.0, 0xFFFFFF, 0.04);
                fill([PAD + 8.0, y + 10.0, 3.0, 16.0], 1.5, COLORS[i], 1.0);
                icon(e, &app.name, COLORS[i], PAD + 20.0, y + 6.0, 24.0);
                let name = short(&app.name, 28);
                text(
                    &name,
                    &fonts.tile_title,
                    INK_MAIN,
                    [PAD + 54.0, y + 9.0, right - 200.0, y + 28.0],
                );
                let count = match app.count {
                    1 => "1 process".into(),
                    n => format!("{n} processes"),
                };
                text(
                    &count,
                    &fonts.tile_sub,
                    INK_SUB,
                    [right - 190.0, y + 11.0, right - 100.0, y + 28.0],
                );
                text(
                    &value(app),
                    &fonts.tile_title,
                    COLORS[i],
                    [right - 74.0, y + 9.0, right - 8.0, y + 28.0],
                );
            }
            return;
        }

        // GPU card
        fill([PAD, 252.0, 220.0, 82.0], 16.0, ACCENT_DISK, 0.11);
        text(
            "GPU",
            &fonts.tile_title,
            INK_MAIN,
            [PAD + 12.0, 260.0, PAD + 60.0, 278.0],
        );
        let has_gpu = gpu::with(|gpu| {
            let usage = gpu.usage.map_or("--".into(), |u| format!("{u:.0}%"));
            text(
                &usage,
                &fonts.hero,
                INK_MAIN,
                [PAD + 12.0, 280.0, PAD + 130.0, 312.0],
            );
            if let Some(t) = gpu.temp {
                let temp = format!("{t:.0}\u{B0}C");
                text(
                    &temp,
                    &fonts.tile_title,
                    ACCENT_DISK,
                    [PAD + 162.0, 260.0, PAD + 210.0, 278.0],
                );
            }
            text(
                &gpu.name,
                &fonts.tile_sub,
                INK_SUB,
                [PAD + 12.0, 314.0, PAD + 208.0, 330.0],
            );
        });
        if has_gpu.is_none() {
            text(
                "Not available",
                &fonts.tile_sub,
                INK_SUB,
                [PAD + 12.0, 286.0, PAD + 208.0, 304.0],
            );
        }

        // top 3 preview, click for all 5
        let zone = crate::fx::zone([PREVIEW_X, 252.0, right - PREVIEW_X, 82.0]);
        fill(zone.rect, 16.0, ACCENT_RAM, 0.11 + 0.07 * zone.amount);
        let heading = format!("{title}  \u{203A}");
        text(
            &heading,
            &fonts.tile_title,
            INK_MAIN,
            [PREVIEW_X + 14.0, 258.0, right - 104.0, 276.0],
        );
        toggle();
        let column = (right - PREVIEW_X - 12.0) / 3.0;
        for (i, app) in e.top[mode].iter().take(3).enumerate() {
            let x = PREVIEW_X + 6.0 + column * i as f32;
            icon(e, &app.name, COLORS[i], x + 8.0, 288.0, 30.0);
            let name = short(&app.name, 8);
            text(
                &name,
                &fonts.tile_sub,
                INK_MAIN,
                [x + 44.0, 288.0, x + column, 303.0],
            );
            text(
                &value(app),
                &fonts.tile_sub,
                COLORS[i],
                [x + 44.0, 304.0, x + column, 319.0],
            );
        }
    });
}
