use crate::{
    animate, controls, lyrics, media, media_page, notifs, timers,
    ui::{Fonts, rgba, rounded, utf16},
};
use std::{
    cell::{Cell, RefCell},
    sync::Arc,
    time::Instant,
};
use windows::Win32::{
    Foundation::HWND,
    Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
    },
    UI::WindowsAndMessaging::{IsWindowVisible, KillTimer, SetTimer},
};
use windows_numerics::Vector2;

pub const LYRIC: usize = 5; // timer id
const IDLE: f32 = 155.0;
const MIN: f32 = 180.0;
const MAX: f32 = 420.0;
const LOW: f32 = 45.0; // idle and timers
const HIGH: f32 = 54.0; // two lines
const TEXT_X: f32 = 54.0;
const CHROME: f32 = 111.0; // cover, eyes and padding around the text
const RESIZE_MS: f32 = 380.0;
const SWAP_MS: f32 = 260.0;
const FILL_DELAY: f32 = 0.25; // let the notch open first
const FILL_S: f32 = 0.9;

fn filling() -> bool {
    controls::connected()
        .and_then(|c| c.filled_at)
        .is_some_and(|t| t.elapsed().as_secs_f32() < FILL_DELAY + FILL_S)
}

type Size = (f32, f32);

// (from, to, started) of the collapsed size
thread_local! {
    static SIZE: Cell<(Size, Size, Option<Instant>)> =
        const { Cell::new(((IDLE, LOW), (IDLE, LOW), None)) };
    static SWAP: RefCell<(String, Option<Instant>)> = const { RefCell::new((String::new(), None)) };
    static MEASURED: RefCell<(String, f32)> = const { RefCell::new((String::new(), 0.0)) };
}

fn progress(start: Option<Instant>, length: f32) -> f32 {
    let ms = if crate::prefs::read(|p| p.animations) {
        length
    } else {
        1.0
    };
    start.map_or(1.0, |s| (s.elapsed().as_secs_f32() * 1000.0 / ms).min(1.0))
}

fn current() -> Size {
    let (from, to, start) = SIZE.get();
    let u = progress(start, RESIZE_MS) - 1.0;
    let spring = 1.0 + 2.2 * u * u * u + 1.2 * u * u;
    (
        from.0 + (to.0 - from.0) * spring,
        from.1 + (to.1 - from.1) * spring,
    )
}

pub fn width() -> f32 {
    current().0
}

pub fn height() -> f32 {
    current().1
}

fn swap_progress() -> f32 {
    progress(SWAP.with_borrow(|s| s.1), SWAP_MS)
}

pub fn animating() -> bool {
    progress(SIZE.get().2, RESIZE_MS) < 1.0 || swap_progress() < 1.0 || filling()
}

// 0 = idle eyes only, 1 = showing something
fn mix() -> f32 {
    ((width() - IDLE) / (MIN - IDLE)).clamp(0.0, 1.0)
}

// What the collapsed notch shows: a new notification wins over the song
struct Content {
    top: String,
    bottom: String,
    image: Option<Arc<Vec<u8>>>,
    alert: bool,
}

fn content(with_image: bool) -> Option<Content> {
    if let Some((item, _)) = notifs::state().alert() {
        let (top, bottom) = if item.id != 0 && crate::prefs::read(|p| p.privacy) {
            (item.app.to_string(), "New notification".to_string())
        } else if item.body.is_empty() {
            (item.app.to_string(), item.title.to_string())
        } else {
            let body = item.body.lines().next().unwrap_or_default();
            (item.title.to_string(), body.to_string())
        };
        let image = item.icon.clone().filter(|_| with_image);
        return Some(Content {
            top,
            bottom,
            image,
            alert: true,
        });
    }
    let guard = media::now();
    let track = guard.as_ref().filter(|t| t.playing)?;
    let lyric = lyrics::line(track).filter(|_| crate::prefs::read(|p| p.lyrics));
    let (top, bottom) = match lyric {
        Some(line) => (track.title.clone(), line),
        None => ("Now playing".to_string(), track.title.clone()),
    };
    Some(Content {
        top,
        bottom,
        image: track.art.clone().filter(|_| with_image),
        alert: false,
    })
}

// one line, ending in "…" when it doesn't fit (cached by text, format, width, height)
fn line(
    fonts: &Fonts,
    text: &str,
    format: &IDWriteTextFormat,
    w: f32,
    h: f32,
) -> Option<IDWriteTextLayout> {
    type LineKey = (String, usize, u32, u32);
    thread_local! {
        static LINES: RefCell<std::collections::HashMap<LineKey, IDWriteTextLayout>> =
            RefCell::new(std::collections::HashMap::new());
    }
    let w_clamped = w.max(1.0);
    let key = (
        text.to_string(),
        format as *const _ as usize,
        w_clamped.to_bits(),
        h.to_bits(),
    );
    LINES.with_borrow_mut(|cache| {
        if let Some(found) = cache.get(&key) {
            return Some(found.clone());
        }
        let made = unsafe {
            let layout = fonts
                .dwrite
                .CreateTextLayout(&utf16(text), format, w_clamped, h)
                .ok()?;
            let _ = layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            let sign = fonts.dwrite.CreateEllipsisTrimmingSign(format).ok()?;
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                ..Default::default()
            };
            let _ = layout.SetTrimming(&trimming, &sign);
            layout
        };
        if cache.len() > 24 {
            cache.clear();
        }
        cache.insert(key, made.clone());
        Some(made)
    })
}

// width of the longer line
fn measure(fonts: &Fonts, content: &Content) -> f32 {
    let key = format!("{}\n{}", content.top, content.bottom);
    MEASURED.with_borrow_mut(|(cached, width)| {
        if *cached != key {
            let of = |text: &str, format: &IDWriteTextFormat| {
                let mut m = DWRITE_TEXT_METRICS::default();
                if let Some(layout) = line(fonts, text, format, 2000.0, 20.0) {
                    unsafe {
                        let _ = layout.GetMetrics(&mut m);
                    }
                }
                m.width
            };
            *width = of(&content.top, &fonts.tile_title).max(of(&content.bottom, &fonts.label));
            *cached = key;
        }
        *width
    })
}

// Called before each frame: picks the size and books the next lyric line
pub fn prepare(hwnd: HWND, fonts: &Fonts) -> f32 {
    let quiet = notifs::state().alert().is_none();
    let device = controls::connected().filter(|_| quiet);
    let clock = timers::live().filter(|_| quiet && device.is_none());
    if filling() {
        animate(hwnd);
    }
    let wanted = match clock {
        _ if crate::screenshot::toast_left().is_some() => (250.0, HIGH),
        // fixed widths, so the notch doesn't wobble every second
        Some(live) if live.timer.is_some() && live.stopwatch.is_some() => (232.0, LOW),
        Some(_) => (MIN, LOW),
        None if device.is_some() => (280.0, HIGH),
        None => match content(false) {
            Some(c) => {
                let changed = SWAP.with_borrow(|s| s.0 != c.bottom);
                if changed {
                    SWAP.set((c.bottom.clone(), Some(Instant::now())));
                    animate(hwnd);
                }
                ((measure(fonts, &c) + CHROME).ceil().clamp(MIN, MAX), HIGH)
            }
            None => (IDLE, LOW),
        },
    };
    let to = SIZE.get().1;
    if (to.0 - wanted.0).abs() > 0.5 || (to.1 - wanted.1).abs() > 0.5 {
        SIZE.set((current(), wanted, Some(Instant::now())));
        animate(hwnd);
    }

    // wake for whichever comes first: the next lyric or the end of the alert
    let lyric = media::now().as_ref().and_then(lyrics::next_in);
    let alert = notifs::state()
        .alert()
        .map(|(_, left)| left.as_millis() as u32 + 20);
    let next = [
        lyric,
        alert,
        timers::next_tick(),
        crate::screenshot::toast_left(),
    ]
    .into_iter()
    .flatten()
    .min();
    unsafe {
        match next.filter(|_| IsWindowVisible(hwnd).as_bool()) {
            Some(ms) => {
                SetTimer(Some(hwnd), LYRIC, ms, None);
            }
            None => {
                let _ = KillTimer(Some(hwnd), LYRIC);
            }
        }
    }
    width()
}

// Eyes sit in the middle, or move right to make room for the song
pub fn eyes_center(width: f32, open: f32) -> f32 {
    let middle = width / 2.0;
    let collapsed = middle + (middle - 27.5) * mix();
    collapsed + (middle - collapsed) * open.clamp(0.0, 1.0)
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    open: f32,
    width: f32,
) {
    let alpha = (1.0 - open * 3.0).clamp(0.0, 1.0) * mix();
    if alpha == 0.0 {
        return;
    }
    if let Some((ok, title, detail)) = crate::screenshot::toast() {
        let cy = height() / 2.0;
        let color = if ok { 0x9DF3C4 } else { 0xF08A70 };
        let badge = rounded(14.0, cy - 16.0, 32.0, 32.0, 16.0);
        let glyph = if ok { "\u{E73E}" } else { "\u{E711}" };
        unsafe {
            brush.SetColor(&rgba(color, alpha));
            target.FillRoundedRectangle(&badge, brush);
            brush.SetColor(&rgba(0x1E1B24, alpha));
            target.DrawText(
                &utf16(glyph),
                &fonts.icon_centered,
                &badge.rect,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        let w = width - TEXT_X - 53.0;
        for (s, format, color, y) in [
            (title, &fonts.label, 0xFFF6FA, cy - 17.0),
            (detail.as_str(), &fonts.tile_title, 0xC7BFD6, cy + 1.0),
        ] {
            if let Some(layout) = line(fonts, s, format, w, 16.0) {
                unsafe {
                    brush.SetColor(&rgba(color, alpha));
                    let origin = Vector2 { X: TEXT_X, Y: y };
                    target.DrawTextLayout(origin, &layout, brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
                }
            }
        }
        return;
    }
    if notifs::state().alert().is_none()
        && let Some(device) = controls::connected()
    {
        draw_device(target, brush, fonts, &device, width, alpha);
        return;
    }
    if notifs::state().alert().is_none()
        && let Some(live) = timers::live()
    {
        draw_clock(target, brush, fonts, &live, alpha);
        return;
    }
    let Some(content) = content(true) else { return };
    let cy = height() / 2.0;

    // round for music, soft square for apps
    let radius = if content.alert { 10.0 } else { 16.0 };
    let cover = rounded(14.0, cy - 16.0, 32.0, 32.0, radius);
    unsafe {
        brush.SetColor(&rgba(0xFFFFFF, 0.08 * alpha));
        target.FillRoundedRectangle(&cover, brush);
    }
    if let Some(pixels) = &content.image {
        media_page::cover_art(target, pixels, &cover, alpha);
    } else {
        let glyph = if content.alert {
            "\u{EA8F}"
        } else {
            "\u{E8D6}"
        };
        unsafe {
            brush.SetColor(&rgba(0xD8BBFF, alpha));
            target.DrawText(
                &utf16(glyph),
                &fonts.icon_centered,
                &cover.rect,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }
    if content.alert {
        // unread dot, with a dark ring so it reads on any icon
        unsafe {
            brush.SetColor(&rgba(0x1E1B24, alpha));
            target.FillRoundedRectangle(&rounded(38.0, cy - 19.0, 11.0, 11.0, 5.5), brush);
            brush.SetColor(&rgba(0x9DF3C4, alpha));
            target.FillRoundedRectangle(&rounded(40.0, cy - 17.0, 7.0, 7.0, 3.5), brush);
        }
    }

    let w = width - TEXT_X - 53.0;
    let put = |text: &str, format: &IDWriteTextFormat, color: u32, a: f32, y: f32, h: f32| {
        if let Some(layout) = line(fonts, text, format, w, h) {
            unsafe {
                brush.SetColor(&rgba(color, a * alpha));
                let origin = Vector2 { X: TEXT_X, Y: y };
                target.DrawTextLayout(origin, &layout, brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
        }
    };
    if content.alert {
        put(
            &content.top,
            &fonts.tile_title,
            0xFFF6FA,
            1.0,
            cy - 17.0,
            16.0,
        );
    } else {
        put(
            &content.top,
            &fonts.tile_sub,
            0x9A93A8,
            1.0,
            cy - 17.0,
            16.0,
        );
    }

    // the new line rises into place
    let t = swap_progress();
    let ease = 1.0 - (1.0 - t).powi(3);
    let y = cy - 2.0 + 7.0 * (1.0 - ease);
    put(&content.bottom, &fonts.label, 0xFFF6FA, ease, y, 19.0);
}

fn draw_device(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    device: &controls::Connected,
    width: f32,
    alpha: f32,
) {
    let (cx, cy) = (30.0, height() / 2.0);
    let icon: &[u16] = if device.headphones {
        &[0xE7F6]
    } else {
        &[0xE7F5]
    };
    unsafe {
        brush.SetColor(&rgba(0xFFF6FA, alpha));
        target.DrawText(
            icon,
            &fonts.icon_centered,
            &rounded(cx - 14.0, cy - 14.0, 28.0, 28.0, 14.0).rect,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }

    let t = if crate::prefs::read(|p| p.animations) {
        device.filled_at.map_or(0.0, |s| {
            ((s.elapsed().as_secs_f32() - FILL_DELAY) / FILL_S).clamp(0.0, 1.0)
        })
    } else {
        1.0
    };
    let shown = f32::from(device.battery.unwrap_or(0)) * (1.0 - (1.0 - t).powi(3));
    let color = if device.battery.is_some_and(|l| l <= 20) {
        0xF08A70
    } else {
        0x9DF3C4
    };
    if device.battery.is_some() {
        timers::ring_stroke(
            target,
            brush,
            (cx, cy),
            17.0,
            shown / 100.0,
            alpha,
            color,
            4.0,
        );
    }

    let w = width - TEXT_X - 53.0;
    let text = |s: &str, format: &IDWriteTextFormat, color: u32, y: f32| {
        if let Some(layout) = line(fonts, s, format, w, 16.0) {
            unsafe {
                brush.SetColor(&rgba(color, alpha));
                let origin = Vector2 { X: TEXT_X, Y: y };
                target.DrawTextLayout(origin, &layout, brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
        }
    };
    text(&device.name, &fonts.label, 0xFFF6FA, cy - 17.0);
    let note = match device.battery {
        Some(_) => format!("{shown:.0}% battery"),
        None => "Connected".to_string(),
    };
    text(&note, &fonts.tile_title, 0xC7BFD6, cy + 1.0);
}

fn draw_clock(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    live: &timers::Live,
    alpha: f32,
) {
    let text = |s: &str, format: &IDWriteTextFormat, color: u32, left: f32, width: f32| unsafe {
        brush.SetColor(&rgba(color, alpha));
        let area = D2D_RECT_F {
            left,
            top: 0.0,
            right: left + width,
            bottom: LOW,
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
    // six ticks: the tall one is where the clock is now
    let ticks = |left: f32, lit: usize, tint: u32| {
        for i in 0..6 {
            let (tall, color, a) = if i + 1 == lit {
                (16.0, tint, 1.0)
            } else if i < lit {
                (9.0, tint, 0.3 + 0.6 * (i + 1) as f32 / lit as f32)
            } else {
                (3.0, 0xFFFFFF, 0.18)
            };
            let x = left + 3.8 * i as f32;
            unsafe {
                brush.SetColor(&rgba(color, a * alpha));
                target.FillRoundedRectangle(&rounded(x, 22.5 - tall / 2.0, 2.0, tall, 1.0), brush);
            }
        }
    };

    if let Some((line, progress)) = &live.timer {
        let lit = ((progress * 6.0).ceil() as usize).clamp(1, 6);
        ticks(18.0, lit, timers::BLUE);
        text(line, &fonts.body, timers::BLUE, 44.0, 48.0);
    }
    if let Some(line) = &live.stopwatch {
        // sits beside the timer, or takes its place when alone
        let shift = if live.timer.is_some() { 84.0 } else { 0.0 };
        // one step every 10 seconds, read from the "mm:ss" on show
        let secs: usize = line
            .rsplit(':')
            .next()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        ticks(18.0 + shift, secs / 10 + 1, timers::BUTTER);
        text(line, &fonts.body, timers::BUTTER, 44.0 + shift, 48.0);
    }
    if live.timer.is_some() && live.stopwatch.is_some() {
        unsafe {
            brush.SetColor(&rgba(0xFFFFFF, 0.14 * alpha));
            target.FillRoundedRectangle(&rounded(97.0, 14.5, 1.0, 16.0, 0.5), brush);
        }
    }
}
