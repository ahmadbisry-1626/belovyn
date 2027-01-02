use crate::{
    clipboard, fx, notes, timers, todo,
    ui::{Fonts, rgba, rounded, utf16},
};
use std::{
    cell::{Cell, RefCell},
    time::Instant,
};
use windows::{
    Win32::Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
    },
    core::w,
};
use windows_numerics::Matrix3x2;

const SLIDE_MS: f32 = 220.0;
const INK: u32 = 0xFFF6FA;
const MUTED: u32 = 0x9A93A8;
const LILAC: u32 = 0xD2B5F7; // a task coming up
const CORAL: u32 = 0xFA7060; // 10 minutes or less
const MINT: u32 = 0x9DF3C4; // ticked off
const DONE_MS: f32 = 900.0;

thread_local! {
    // the task just ticked off, kept for its little goodbye
    static TICKED: RefCell<Option<(todo::Next, Instant)>> = const { RefCell::new(None) };
    static TICKED_W: Cell<Option<(bool, f32)>> = const { Cell::new(None) };
    static DRAWN: Cell<i64> = const { Cell::new(0) }; // minute on screen
    static OPEN_TODO: Cell<bool> = const { Cell::new(false) };
}

// 0..1 through the goodbye, 1 and up = over
fn goodbye(at: Instant) -> f32 {
    at.elapsed().as_secs_f32() * 1000.0 / DONE_MS
}

// A new minute, or a goodbye that still needs clearing
pub fn stale() -> bool {
    DRAWN.get() != todo::minutes()
        || TICKED.with_borrow(|t| t.as_ref().is_some_and(|t| goodbye(t.1) >= 1.0))
}

// True once, after a click that should open the To-do tab
pub fn take_todo() -> bool {
    OPEN_TODO.take()
}

enum Shown {
    Clocks([Option<timers::Face>; 2]), // timer, stopwatch
    Task(todo::Next, f32),
    Copy(usize, String),
    Note(String),
    Empty,
}

// Which source wins, without allocating preview text when privacy hides it or a source loses
fn pick_kind() -> Option<Shown> {
    let faces = timers::strip();
    if faces.iter().any(Option::is_some) {
        return Some(Shown::Clocks(faces));
    }
    let leaving = TICKED.with_borrow(|t| {
        let (task, at) = t.as_ref()?;
        let done = goodbye(*at);
        (done < 1.0).then(|| Shown::Task(task.clone(), done.max(0.001)))
    });
    leaving.or_else(|| todo::next_up().map(|task| Shown::Task(task, 0.0)))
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
    if !crate::prefs::animations() {
        return 1.0;
    }
    clipboard::changed().map_or(1.0, |at| {
        (at.elapsed().as_secs_f32() * 1000.0 / SLIDE_MS).min(1.0)
    })
}

pub fn animating() -> bool {
    arrival() < 1.0 || TICKED.with_borrow(|t| t.as_ref().is_some_and(|t| goodbye(t.1) < 1.1))
}

// One card for a single clock, two side by side when both are in use
fn clock_cards(
    faces: [Option<timers::Face>; 2],
    [x, y, w, h]: [f32; 4],
) -> impl Iterator<Item = (timers::Face, [f32; 4])> {
    let count = faces.iter().flatten().count() as f32;
    let each = (w - 8.0 * (count - 1.0)) / count;
    faces
        .into_iter()
        .flatten()
        .enumerate()
        .map(move |(i, face)| (face, [x + (each + 8.0) * i as f32, y, each, h]))
}

fn toggle_rect([x, y, _, h]: [f32; 4]) -> [f32; 4] {
    [x + 7.0, y + (h - 30.0) / 2.0, 30.0, 30.0]
}

// [play/pause] 04:56 ıııııııı|···  ends 4:10 PM
fn draw_clock(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    face: &timers::Face,
    rect: [f32; 4],
    alpha: f32,
) {
    let tint = if face.stopwatch {
        timers::BUTTER
    } else {
        timers::BLUE
    };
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

    let card = fx::zone(rect);
    crate::ui::surface(target, brush, card.rect, 16.0, card.amount > 0.0, alpha);
    let [x, y, w, h] = rect;
    let mid = y + h / 2.0;

    // soft while running, solid when paused so it invites you back
    let button = fx::zone(toggle_rect(rect));
    let (bg, ink) = if face.running {
        (0.16, tint)
    } else {
        (1.0, 0x1E1B24)
    };
    fill(button.rect, 15.0, tint, bg);
    const ICON_PAUSE: windows::core::PCWSTR = w!("\u{E769}");
    const ICON_PLAY: windows::core::PCWSTR = w!("\u{E768}");
    let icon = unsafe {
        if face.running {
            ICON_PAUSE.as_wide()
        } else {
            ICON_PLAY.as_wide()
        }
    };
    unsafe {
        brush.SetColor(&rgba(ink, alpha));
        let [bx, by, bw, bh] = button.rect;
        let area = D2D_RECT_F {
            left: bx,
            top: by,
            right: bx + bw,
            bottom: by + bh,
        };
        target.DrawText(
            icon,
            &fonts.icon_centered,
            &area,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
    button.glow(target, brush, 15.0, alpha);

    // big digits: the hero font scaled down around their left middle
    const SCALE: f32 = 0.75;
    let left = x + 46.0;
    unsafe {
        target.SetTransform(&Matrix3x2 {
            M11: SCALE,
            M12: 0.0,
            M21: 0.0,
            M22: SCALE,
            M31: left * (1.0 - SCALE),
            M32: mid * (1.0 - SCALE),
        });
    }
    let color = if face.running { INK } else { MUTED };
    text(&face.time, &fonts.hero, color, [left, y, 90.0, h]);
    unsafe { target.SetTransform(&Matrix3x2::identity()) };

    // only the full width card has room for the caption
    let wide = w > 400.0;
    let start = x + 116.0;
    let end = x + w - if wide { 116.0 } else { 14.0 };
    if wide {
        text(
            &face.caption,
            &fonts.mini_label,
            MUTED,
            [end + 8.0, y, 100.0, h],
        );
    }

    // tick ruler: the timer drains it, the stopwatch sweeps it once a minute
    let count = ((end - start) / 5.0) as usize;
    let lit = if face.stopwatch {
        (face.part * count as f32) as usize + 1
    } else {
        (face.part * count as f32).ceil() as usize
    };
    let strength = if face.running { 1.0 } else { 0.4 };
    ruler(fill, [start, end, mid], count, lit, tint, strength);
}

// Lit ticks fade up to a tall head, the rest are dots
fn ruler(
    fill: impl Fn([f32; 4], f32, u32, f32),
    [start, end, mid]: [f32; 3],
    count: usize,
    lit: usize,
    tint: u32,
    strength: f32,
) {
    let pitch = (end - start - 2.0) / (count - 1) as f32;
    for i in 0..count {
        let (tall, color, a) = if i + 1 == lit {
            (18.0, tint, 1.0)
        } else if i < lit {
            (10.0, tint, 0.25 + 0.6 * (i + 1) as f32 / lit as f32)
        } else {
            (4.0, 0xFFFFFF, 0.14)
        };
        let tick = [start + pitch * i as f32, mid - tall / 2.0, 2.0, tall];
        fill(tick, 1.0, color, a * strength);
    }
}

// (✓) Submit the report     ıııııı|···  in 25 min
fn draw_task(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    (task, done): (&todo::Next, f32),
    rect: [f32; 4],
    alpha: f32,
) {
    let private = crate::prefs::privacy();
    let leaving = done > 0.0;
    let tint = if leaving {
        MINT
    } else if task.left <= 10 {
        CORAL
    } else {
        LILAC
    };
    let fill = |[x, y, w, h]: [f32; 4], radius: f32, color: u32, a: f32| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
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

    const ICON_CHECK: windows::core::PCWSTR = w!("\u{E73E}");
    const HIDDEN: windows::core::PCWSTR = w!("Content hidden");
    const CAPTION_DONE: windows::core::PCWSTR = w!("done");
    const CAPTION_NOW: windows::core::PCWSTR = w!("due now");

    let card = fx::zone(rect);
    crate::ui::surface(target, brush, card.rect, 16.0, card.amount > 0.0, alpha);
    let [x, y, w, h] = rect;
    let mid = y + h / 2.0;

    // an empty checkbox that previews its tick on hover
    let button = fx::zone(toggle_rect(rect));
    let [bx, by, bw, bh] = button.rect;
    fill(
        button.rect,
        bw / 2.0,
        tint,
        if leaving { 1.0 } else { 0.16 },
    );
    if !leaving && button.amount == 0.0 {
        let ring = rounded(bx + 6.0, by + 6.0, bw - 12.0, bh - 12.0, (bw - 12.0) / 2.0);
        unsafe {
            brush.SetColor(&rgba(tint, alpha));
            target.DrawRoundedRectangle(&ring, brush, 1.6, None);
        }
    }
    if leaving || button.amount > 0.0 {
        let ink = if leaving { 0x1E1B24 } else { tint };
        text_w(
            unsafe { ICON_CHECK.as_wide() },
            &fonts.icon_centered,
            ink,
            button.rect,
        );
    }
    button.glow(target, brush, bw / 2.0, alpha);

    // title, struck through from left to right once ticked
    const TITLE_W: f32 = 250.0;
    let title_buf: Vec<u16>;
    let title_w: &[u16] = if private {
        unsafe { HIDDEN.as_wide() }
    } else {
        title_buf = utf16(&task.text);
        &title_buf
    };
    let color = if leaving { MUTED } else { INK };
    text_w(title_w, &fonts.label, color, [x + 46.0, y, TITLE_W, h]);
    if leaving {
        let measured = match TICKED_W.get() {
            Some((was_private, width)) if was_private == private => width,
            _ => {
                let mut size = DWRITE_TEXT_METRICS::default();
                unsafe {
                    if let Ok(layout) = fonts.dwrite.CreateTextLayout(title_w, &fonts.label, 1000.0, h)
                    {
                        let _ = layout.GetMetrics(&mut size);
                    }
                }
                let width = size.width.min(TITLE_W);
                TICKED_W.set(Some((private, width)));
                width
            }
        };
        let line = measured * (done * 2.5).min(1.0);
        fill([x + 46.0, mid, line, 1.5], 0.75, MINT, 1.0);
    }

    const COUNT: usize = 24;
    let [start, end] = [x + 308.0, x + w - 112.0];
    if leaving {
        // one ripple runs along the ticks
        let pitch = (end - start - 2.0) / (COUNT - 1) as f32;
        for i in 0..COUNT {
            let local = ((done - 0.5 * i as f32 / COUNT as f32) / 0.5).clamp(0.0, 1.0);
            let tall = 4.0 + 14.0 * (local * std::f32::consts::PI).sin();
            let a = if local > 0.0 { 1.0 } else { 0.2 };
            let tick = [start + pitch * i as f32, mid - tall / 2.0, 2.0, tall];
            fill(tick, 1.0, MINT, a);
        }
    } else {
        // what's left of the last hour, full again once it's late
        let lit = if task.left <= 0 {
            COUNT
        } else {
            (task.left as usize * COUNT).div_ceil(60)
        };
        ruler(fill, [start, end, mid], COUNT, lit, tint, 1.0);
    }

    let mut due_buf = [0u16; 24];
    let caption: &[u16] = match task.left {
        _ if leaving => unsafe { CAPTION_DONE.as_wide() },
        0 => unsafe { CAPTION_NOW.as_wide() },
        m @ 1.. => format_due(m, false, &mut due_buf),
        m => format_due(-m, true, &mut due_buf),
    };
    let color = if leaving || task.left <= 10 {
        tint
    } else {
        MUTED
    };
    text_w(caption, &fonts.mini_label, color, [end + 8.0, y, 96.0, h]);
}

fn push_ascii(buf: &mut [u16; 24], len: &mut usize, s: &[u8]) {
    for &b in s {
        buf[*len] = b as u16;
        *len += 1;
    }
}

fn push_u64(buf: &mut [u16; 24], len: &mut usize, mut n: u64) {
    let mut digits = [0u8; 20];
    let mut d = 0;
    loop {
        digits[d] = b'0' + (n % 10) as u8;
        d += 1;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    while d > 0 {
        d -= 1;
        buf[*len] = digits[d] as u16;
        *len += 1;
    }
}

fn format_due(mins: i64, late: bool, buf: &mut [u16; 24]) -> &[u16] {
    let mut len = 0;
    let m = mins.max(0) as u64;
    if late {
        push_u64(buf, &mut len, m);
        push_ascii(buf, &mut len, b" min late");
    } else {
        push_ascii(buf, &mut len, b"in ");
        push_u64(buf, &mut len, m);
        push_ascii(buf, &mut len, b" min");
    }
    &buf[..len]
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    rect: [f32; 4],
    alpha: f32,
) {
    DRAWN.set(todo::minutes());
    TICKED.with_borrow_mut(|t| t.take_if(|t| goodbye(t.1) >= 1.0));
    let private = crate::prefs::privacy();
    let shown = match pick_for_draw(private) {
        Shown::Clocks(faces) => {
            for (face, card) in clock_cards(faces, rect) {
                draw_clock(target, brush, fonts, &face, card, alpha);
            }
            timers::schedule();
            return;
        }
        Shown::Task(task, done) => {
            draw_task(target, brush, fonts, (&task, done), rect, alpha);
            return;
        }
        other => other,
    };
    let t = if matches!(shown, Shown::Copy(..)) {
        1.0 - (1.0 - arrival()).powi(3)
    } else {
        1.0
    };

    let fill = |[x, y, w, h]: [f32; 4], radius: f32, color: u32, a: f32| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
        target.FillRoundedRectangle(&rounded(x, y, w, h, radius), brush);
    };
    let text_w = |s: &[u16],
                  format: &IDWriteTextFormat,
                  color: u32,
                  a: f32,
                  [x, y, w, h]: [f32; 4]| unsafe {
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
    crate::ui::surface(target, brush, zone.rect, 16.0, hot, alpha);

    const HIDDEN: windows::core::PCWSTR = w!("Content hidden");
    const EMPTY_TITLE: windows::core::PCWSTR = w!("Copy something and it shows up here");
    const NOTE_JUST_COPIED: windows::core::PCWSTR = w!("Just copied");
    const NOTE_LAST_COPY: windows::core::PCWSTR = w!("Last copy");
    const NOTE_LATEST_NOTE: windows::core::PCWSTR = w!("Latest note");
    const NOTE_EMPTY: windows::core::PCWSTR = w!("");
    const ICON_CHEVRON: windows::core::PCWSTR = w!("\u{E76C}");

    let (hidden, empty_title, note_just_copied, note_last_copy, note_latest_note, note_empty) = unsafe {
        (
            HIDDEN.as_wide(),
            EMPTY_TITLE.as_wide(),
            NOTE_JUST_COPIED.as_wide(),
            NOTE_LAST_COPY.as_wide(),
            NOTE_LATEST_NOTE.as_wide(),
            NOTE_EMPTY.as_wide(),
        )
    };

    let title_buf: Vec<u16>;
    let (glyph, color, title, note) = match shown {
        Shown::Clocks(_) | Shown::Task(..) => return, // drawn above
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
            (glyph, color, shown_title, note)
        }
        Shown::Note(title) => {
            let shown_title = if private {
                hidden
            } else {
                title_buf = utf16(&title);
                title_buf.as_slice()
            };
            ("\u{E70B}", 0xFA7060, shown_title, note_latest_note)
        }
        Shown::Empty => ("\u{E77F}", 0xE5A000, empty_title, note_empty),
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

    let chevron = if hot { INK } else { MUTED };
    text_w(
        unsafe { ICON_CHEVRON.as_wide() },
        &fonts.icon_centered,
        chevron,
        1.0,
        [x + w - 40.0, y + (h - 30.0) / 2.0, 30.0, 30.0],
    );
}

// The tool page to open, or None when the click was handled here
pub fn click(x: f32, rect: [f32; 4]) -> Option<usize> {
    match pick() {
        Shown::Clocks(faces) => {
            // the gap between two cards does nothing
            let (face, card) = clock_cards(faces, rect)
                .find(|(_, [left, _, w, _])| (*left..left + w).contains(&x))?;
            let [left, _, w, _] = toggle_rect(card);
            if (left..left + w).contains(&x) {
                timers::toggle(face.stopwatch);
                None
            } else {
                timers::set_mode(face.stopwatch);
                Some(3)
            }
        }
        Shown::Task(task, done) => {
            let [left, _, w, _] = toggle_rect(rect);
            if !(left..left + w).contains(&x) {
                OPEN_TODO.set(true);
            } else if done == 0.0 {
                todo::complete(task.id);
                if crate::prefs::animations() {
                    TICKED_W.set(None);
                    TICKED.set(Some((task, Instant::now())));
                }
            }
            None
        }
        Shown::Note(_) => Some(2),
        Shown::Copy(..) | Shown::Empty => Some(1),
    }
}
