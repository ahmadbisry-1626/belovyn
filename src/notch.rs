use crate::{
    animate, lyrics, media, media_page, notifs, timers,
    ui::{Fonts, rgba, rounded, utf16},
};
use std::{cell::Cell, time::Instant};
use windows::Win32::{
    Foundation::HWND,
    Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
    },
    UI::WindowsAndMessaging::{IsWindowVisible, KillTimer, SetTimer},
};

pub const LYRIC: usize = 5; // timer id
const IDLE: f32 = 155.0;
const MIN: f32 = 180.0;
const MAX: f32 = 460.0;
const CHROME: f32 = 107.0; // cover, eyes and padding around the text
const RESIZE_MS: f32 = 350.0;

// (from, to, started) of the collapsed width
thread_local! {
    static SIZE: Cell<(f32, f32, Option<Instant>)> = const { Cell::new((IDLE, IDLE, None)) };
    static MEASURED: std::cell::RefCell<(String, f32)> = const { std::cell::RefCell::new((String::new(), 0.0)) };
}

pub fn width() -> f32 {
    current()
}

fn progress(start: Option<Instant>) -> f32 {
    let ms = if crate::prefs::read(|p| p.animations) {
        RESIZE_MS
    } else {
        1.0
    };
    start.map_or(1.0, |s| (s.elapsed().as_secs_f32() * 1000.0 / ms).min(1.0))
}

fn current() -> f32 {
    let (from, to, start) = SIZE.get();
    let ease = 1.0 - (1.0 - progress(start)).powi(3);
    from + (to - from) * ease
}

pub fn animating() -> bool {
    progress(SIZE.get().2) < 1.0
}

// 0 = idle eyes only, 1 = showing a song
fn mix() -> f32 {
    ((current() - IDLE) / (MIN - IDLE)).clamp(0.0, 1.0)
}

// What the collapsed notch shows: a new notification wins over the song
struct Content {
    text: String,
    image: Option<Vec<u8>>,
    alert: bool,
}

fn content_text() -> Option<String> {
    if let Some((item, _)) = notifs::state().alert() {
        let text = if item.id != 0 && crate::prefs::read(|p| p.privacy) {
            format!("{}: New notification", item.app)
        } else if item.body.is_empty() {
            item.title.clone()
        } else {
            format!(
                "{}: {}",
                item.title,
                item.body.lines().next().unwrap_or_default()
            )
        };
        return Some(text);
    }
    let guard = media::now();
    let track = guard.as_ref().filter(|t| t.playing)?;
    let lyric = lyrics::line(track).filter(|_| crate::prefs::read(|p| p.lyrics));
    Some(lyric.unwrap_or_else(|| track.title.clone()))
}

fn content() -> Option<Content> {
    if let Some((item, _)) = notifs::state().alert() {
        let text = if item.id != 0 && crate::prefs::read(|p| p.privacy) {
            format!("{}: New notification", item.app)
        } else if item.body.is_empty() {
            item.title.clone()
        } else {
            format!(
                "{}: {}",
                item.title,
                item.body.lines().next().unwrap_or_default()
            )
        };
        let image = item.icon.as_ref().map(|i| i.to_vec());
        return Some(Content {
            text,
            image,
            alert: true,
        });
    }
    let guard = media::now();
    let track = guard.as_ref().filter(|t| t.playing)?;
    let lyric = lyrics::line(track).filter(|_| crate::prefs::read(|p| p.lyrics));
    let text = lyric.unwrap_or_else(|| track.title.clone());
    Some(Content {
        text,
        image: track.art.clone(),
        alert: false,
    })
}

fn measure(fonts: &Fonts, text: &str) -> f32 {
    MEASURED.with_borrow_mut(|(cached, width)| {
        if cached == text {
            return *width;
        }
        let measured = (|| unsafe {
            let layout = fonts
                .dwrite
                .CreateTextLayout(&utf16(text), &fonts.body, 2000.0, 45.0)?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            windows::core::Result::Ok(metrics.width)
        })()
        .unwrap_or(0.0);
        cached.clear();
        cached.push_str(text);
        *width = measured;
        measured
    })
}

// Called before each frame: picks the width and books the next lyric line
pub fn prepare(hwnd: HWND, fonts: &Fonts) -> f32 {
    let clock = timers::live().filter(|_| notifs::state().alert().is_none());
    let wanted = match clock {
        // fixed widths, so the notch doesn't wobble every second
        Some(live) if live.timer.is_some() && live.stopwatch.is_some() => 232.0,
        Some(_) => MIN,
        None => content_text().map_or(IDLE, |text| {
            (measure(fonts, &text) + CHROME).ceil().clamp(MIN, MAX)
        }),
    };
    if (SIZE.get().1 - wanted).abs() > 0.5 {
        SIZE.set((current(), wanted, Some(Instant::now())));
        animate(hwnd);
    }

    // wake for whichever comes first: the next lyric or the end of the alert
    let lyric = media::now().as_ref().and_then(lyrics::next_in);
    let alert = notifs::state()
        .alert()
        .map(|(_, left)| left.as_millis() as u32 + 20);
    let next = [lyric, alert, timers::next_tick()]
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
    current()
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
    if notifs::state().alert().is_none()
        && let Some(live) = timers::live()
    {
        draw_clock(target, brush, fonts, &live, alpha);
        return;
    }
    let Some(content) = content() else { return };
    let line = content.text;
    if content.alert {
        let flush = crate::prefs::read(|p| p.top_offset) == 0;
        let top = if flush { -24.0 } else { 0.75 };
        let edge = rounded(0.75, top, width - 1.5, 44.25 - top, 21.75);
        unsafe {
            brush.SetColor(&rgba(0x6ee7a0, 0.8 * alpha));
            target.DrawRoundedRectangle(&edge, brush, 1.5, None);
        }
    }

    let cover = rounded(16.0, 10.5, 24.0, 24.0, 7.0);
    unsafe {
        brush.SetColor(&rgba(0xffffff, 0.08 * alpha));
        target.FillRoundedRectangle(&cover, brush);
    }
    if let Some(pixels) = &content.image {
        media_page::cover_art(target, pixels, &cover, alpha);
    } else if content.alert {
        unsafe {
            brush.SetColor(&rgba(0x6ee7a0, alpha));
            target.DrawText(
                &utf16("\u{EA8F}"),
                &fonts.icon_centered,
                &cover.rect,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    let clip = D2D_RECT_F {
        left: 50.0,
        top: 0.0,
        right: width - 53.0,
        bottom: 45.0,
    };
    let area = D2D_RECT_F {
        right: 50.0 + measure(fonts, &line) + 1.0,
        ..clip
    };
    unsafe {
        brush.SetColor(&rgba(0xd7f3ff, alpha));
        target.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
        target.DrawText(
            &utf16(&line),
            &fonts.body,
            &area,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
            DWRITE_MEASURING_MODE_NATURAL,
        );
        target.PopAxisAlignedClip();
    }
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
            bottom: 45.0,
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
    if let Some((line, progress)) = &live.timer {
        timers::ring(target, brush, (28.0, 22.5), 9.0, *progress, alpha);
        text(line, &fonts.body, timers::BLUE, 44.0, 48.0);
    }
    if let Some(line) = &live.stopwatch {
        // sits beside the timer, or takes its place when alone
        let shift = if live.timer.is_some() { 84.0 } else { 0.0 };
        text(
            "\u{E916}",
            &fonts.icon_centered,
            timers::BUTTER,
            18.0 + shift,
            20.0,
        );
        text(line, &fonts.body, timers::BUTTER, 44.0 + shift, 48.0);
    }
    if live.timer.is_some() && live.stopwatch.is_some() {
        unsafe {
            brush.SetColor(&rgba(0xffffff, 0.14 * alpha));
            target.FillRoundedRectangle(&rounded(97.0, 14.5, 1.0, 16.0, 0.5), brush);
        }
    }
}
