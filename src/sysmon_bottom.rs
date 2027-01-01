// ---------- GPU + top RAM apps ----------
const EVERY_PROCS: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Extra {
    gpu: Option<Gpu>,
    system: System,
    top: Vec<(String, u64)>, // app name, bytes
    procs_at: Option<Instant>,
}

thread_local! {
    static EXTRA: RefCell<Option<Extra>> = const { RefCell::new(None) };
    static PROCS: Cell<bool> = const { Cell::new(false) };
}

fn sample_extra() {
    EXTRA.with_borrow_mut(|slot| {
        let e = slot.get_or_insert_with(|| Extra {
            gpu: Gpu::new(),
            ..Default::default()
        });
        if let Some(gpu) = &mut e.gpu {
            gpu.sample();
        }
        if e.procs_at.is_some_and(|at| at.elapsed() < EVERY_PROCS) {
            return;
        }
        e.procs_at = Some(Instant::now());
        e.system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_memory(),
        );
        // group by name, so Chrome shows once
        let mut apps: HashMap<&OsStr, u64> = HashMap::new();
        for p in e.system.processes().values() {
            *apps.entry(p.name()).or_default() += p.memory();
        }
        let mut apps: Vec<_> = apps.into_iter().collect();
        apps.sort_unstable_by_key(|a| std::cmp::Reverse(a.1));
        e.top = apps
            .into_iter()
            .take(5)
            .map(|(name, bytes)| {
                let name = name.to_string_lossy();
                (name.trim_end_matches(".exe").to_string(), bytes)
            })
            .collect();
    });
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
    if !PROCS.get() && (PREVIEW_X..width - PAD).contains(&x) && (252.0..334.0).contains(&y) {
        PROCS.set(true);
    }
}

const PREVIEW_X: f32 = PAD + 220.0 + GAP;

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
    let right = width - PAD;

    EXTRA.with_borrow(|slot| {
        let Some(e) = slot else { return };

        if PROCS.get() {
            text(
                "Top RAM apps",
                &fonts.tile_title,
                INK_MAIN,
                [PAD + 74.0, 89.0, right, 108.0],
            );
            let max = e.top.first().map_or(1, |a| a.1.max(1)) as f32;
            for (i, (name, bytes)) in e.top.iter().enumerate() {
                let y = 118.0 + i as f32 * 43.0;
                fill([PAD, y, right - PAD, 36.0], 12.0, ACCENT_RAM, 0.11);
                text(
                    name,
                    &fonts.tile_title,
                    INK_MAIN,
                    [PAD + 14.0, y + 9.0, PAD + 180.0, y + 28.0],
                );
                let (bx, bw) = (PAD + 192.0, right - PAD - 286.0);
                fill([bx, y + 15.0, bw, 6.0], 3.0, 0xFFFFFF, 0.1);
                fill(
                    [bx, y + 15.0, (bw * *bytes as f32 / max).max(6.0), 6.0],
                    3.0,
                    ACCENT_RAM,
                    0.94,
                );
                let size = format!("{:.2} GB", gb(*bytes));
                text(
                    &size,
                    &fonts.tile_sub,
                    INK_SUB,
                    [right - 74.0, y + 10.0, right - 10.0, y + 28.0],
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
        match &e.gpu {
            Some(gpu) => {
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
            }
            None => text(
                "Not available",
                &fonts.tile_sub,
                INK_SUB,
                [PAD + 12.0, 286.0, PAD + 208.0, 304.0],
            ),
        }

        // top 3 preview, click for all 5
        let zone = crate::fx::zone([PREVIEW_X, 252.0, right - PREVIEW_X, 82.0]);
        fill(zone.rect, 16.0, ACCENT_RAM, 0.11 + 0.07 * zone.amount);
        text(
            "Top RAM apps  \u{203A}",
            &fonts.tile_title,
            INK_MAIN,
            [PREVIEW_X + 14.0, 258.0, right, 276.0],
        );
        for (i, (name, bytes)) in e.top.iter().take(3).enumerate() {
            let y = 279.0 + i as f32 * 17.0;
            text(
                name,
                &fonts.tile_sub,
                INK_MAIN,
                [PREVIEW_X + 14.0, y, right - 80.0, y + 16.0],
            );
            let size = format!("{:.2} GB", gb(*bytes));
            text(
                &size,
                &fonts.tile_sub,
                INK_SUB,
                [right - 70.0, y, right - 10.0, y + 16.0],
            );
        }
    });
}
