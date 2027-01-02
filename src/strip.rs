use crate::{
    clipboard, fx, notes, timers,
    ui::{Fonts, rgba, rounded, utf16},
};
use windows::{
    Win32::Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
    },
    core::w,
};

const SLIDE_MS: f32 = 220.0;
const INK: u32 = 0xFFF6FA;
const MUTED: u32 = 0x9A93A8;

enum Shown {
    Timer(String, bool, f32), // time, running, part left
    Copy(usize, String),
    Note(String),
    Empty,
}

// Which source wins, without allocating preview text when privacy hides it or a source loses
fn pick_kind() -> Option<Shown> {
    if let Some((time, running, left)) = timers::strip() {
        return Some(Shown::Timer(time, running, left));
    }
    None
}

fn pick() -> Shown {
    if let Some(timer) = pick_kind() {
        return timer;
    }
    // None sorts before Some, so an untouched note never beats a fresh copy
    let note_newer = notes::changed() > clipboard::changed();
    if note_newer {
        if let Some(note) = notes::latest() {
            return Shown::Note(note);
        }
        if let Some((kind, title)) = clipboard::latest() {
            return Shown::Copy(kind, title);
        }
    } else {
        if let Some((kind, title)) = clipboard::latest() {
            return Shown::Copy(kind, title);
        }
        if let Some(note) = notes::latest() {
            return Shown::Note(note);
        }
    }
    Shown::Empty
}

fn pick_for_draw(private: bool) -> Shown {
    if let Some(timer) = pick_kind() {
        return timer;
    }
    let note_newer = notes::changed() > clipboard::changed();
    if note_newer {
        if let Some(note) = if private {
            notes::has_latest().then(String::new)
        } else {
            notes::latest()
        } {
            return Shown::Note(note);
        }
        if let Some((kind, title)) = if private {
            clipboard::latest_kind().map(|k| (k, String::new()))
        } else {
            clipboard::latest()
        } {
            return Shown::Copy(kind, title);
        }
    } else {
        if let Some((kind, title)) = if private {
            clipboard::latest_kind().map(|k| (k, String::new()))
        } else {
            clipboard::latest()
        } {
            return Shown::Copy(kind, title);
        }
        if let Some(note) = if private {
            notes::has_latest().then(String::new)
        } else {
            notes::latest()
        } {
            return Shown::Note(note);
        }
    }
    Shown::Empty
}

// 0 = a copy just arrived, 1 = settled
fn arrival() -> f32 {
    if !crate::prefs::read(|p| p.animations) {
        return 1.0;
    }
    clipboard::changed().map_or(1.0, |at| {
        (at.elapsed().as_secs_f32() * 1000.0 / SLIDE_MS).min(1.0)
    })
}

pub fn animating() -> bool {
    arrival() < 1.0
}

fn pause_rect([x, y, w, h]: [f32; 4]) -> [f32; 4] {
    [x + w - 40.0, y + (h - 30.0) / 2.0, 30.0, 30.0]
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    rect: [f32; 4],
    alpha: f32,
) {
    let private = crate::prefs::read(|p| p.privacy);
    let shown = pick_for_draw(private);
    let t = if matches!(shown, Shown::Copy(..)) {
        1.0 - (1.0 - arrival()).powi(3)
    } else {
        1.0
    };

    let fill = |[x, y, w, h]: [f32; 4], radius: f32, color: u32, a: f32| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
        target.FillRoundedRectangle(&rounded(x, y, w, h, radius), brush);
    };
    let text_w = |s: &[u16], format: &IDWriteTextFormat, color: u32, a: f32, [x, y, w, h]: [f32; 4]| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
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

    let zone = fx::zone(rect);
    let hot = zone.amount > 0.0;
    fill(zone.rect, 16.0, 0x2B2635, if hot { 1.0 } else { 0.6 });

    const HIDDEN: windows::core::PCWSTR = w!("Content hidden");
    const EMPTY_TITLE: windows::core::PCWSTR = w!("Copy something and it shows up here");
    const NOTE_TIMER_RUN: windows::core::PCWSTR = w!("Timer running");
    const NOTE_TIMER_PAUSE: windows::core::PCWSTR = w!("Timer paused");
    const NOTE_JUST_COPIED: windows::core::PCWSTR = w!("Just copied");
    const NOTE_LAST_COPY: windows::core::PCWSTR = w!("Last copy");
    const NOTE_LATEST_NOTE: windows::core::PCWSTR = w!("Latest note");
    const NOTE_EMPTY: windows::core::PCWSTR = w!("");
    const ICON_PAUSE: windows::core::PCWSTR = w!("\u{E769}");
    const ICON_PLAY: windows::core::PCWSTR = w!("\u{E768}");
    const ICON_CHEVRON: windows::core::PCWSTR = w!("\u{E76C}");

    let (
        hidden,
        empty_title,
        note_timer_run,
        note_timer_pause,
        note_just_copied,
        note_last_copy,
        note_latest_note,
        note_empty,
    ) = unsafe {
        (
            HIDDEN.as_wide(),
            EMPTY_TITLE.as_wide(),
            NOTE_TIMER_RUN.as_wide(),
            NOTE_TIMER_PAUSE.as_wide(),
            NOTE_JUST_COPIED.as_wide(),
            NOTE_LAST_COPY.as_wide(),
            NOTE_LATEST_NOTE.as_wide(),
            NOTE_EMPTY.as_wide(),
        )
    };

    let title_buf: Vec<u16>;
    let (glyph, color, title, note, timer_running) = match shown {
        Shown::Timer(time, running, left) => {
            let [x, y, w, h] = rect;
            fill(
                [x + 46.0, y + h - 7.0, (w - 100.0) * left, 2.0],
                1.0,
                timers::BLUE,
                0.8,
            );
            title_buf = utf16(&time);
            let note = if running {
                note_timer_run
            } else {
                note_timer_pause
            };
            ("\u{E916}", timers::BLUE, title_buf.as_slice(), note, Some(running))
        }
        Shown::Copy(kind, title) => {
            let (glyph, color) = clipboard::style(kind);
            let shown_title = if private {
                hidden
            } else {
                title_buf = utf16(&title);
                title_buf.as_slice()
            };
            // only a fresh copy is "just" copied
            let note = if clipboard::changed().is_none_or(|at| at.elapsed().as_secs() >= 60) {
                note_last_copy
            } else {
                note_just_copied
            };
            (glyph, color, shown_title, note, None)
        }
        Shown::Note(title) => {
            let shown_title = if private {
                hidden
            } else {
                title_buf = utf16(&title);
                title_buf.as_slice()
            };
            ("\u{E70B}", 0xFA7060, shown_title, note_latest_note, None)
        }
        Shown::Empty => ("\u{E77F}", 0xE5A000, empty_title, note_empty, None),
    };

    let [x, y, w, h] = rect;
    let dy = 8.0 * (1.0 - t);
    let badge = [x + 8.0, y + (h - 30.0) / 2.0 + dy, 30.0, 30.0];
    fill(badge, 15.0, color, t);
    text_w(&utf16(glyph), &fonts.icon_centered, 0x1E1B24, t, badge);
    text_w(
        title,
        &fonts.label,
        INK,
        t,
        [x + 46.0, y + dy, w - 190.0, h],
    );
    text_w(
        note,
        &fonts.mini_label,
        MUTED,
        t,
        [x + w - 132.0, y + dy, 88.0, h],
    );

    let button = pause_rect(rect);
    if let Some(running) = timer_running {
        let pause = fx::zone(button);
        fill(pause.rect, 15.0, 0x1E1B24, 1.0);
        let icon = unsafe {
            if running {
                ICON_PAUSE.as_wide()
            } else {
                ICON_PLAY.as_wide()
            }
        };
        text_w(icon, &fonts.icon_centered, INK, 1.0, pause.rect);
        pause.glow(target, brush, 15.0, alpha);
    } else {
        let chevron = if hot { INK } else { MUTED };
        text_w(
            unsafe { ICON_CHEVRON.as_wide() },
            &fonts.icon_centered,
            chevron,
            1.0,
            button,
        );
    }
}

// The tool page to open, or None when the click was handled here
pub fn click(x: f32, rect: [f32; 4]) -> Option<usize> {
    match pick() {
        Shown::Timer(..) if x >= pause_rect(rect)[0] => {
            timers::toggle_countdown();
            None
        }
        Shown::Timer(..) => Some(3),
        Shown::Note(_) => Some(2),
        Shown::Copy(..) | Shown::Empty => Some(1),
    }
}
