use crate::fx;
use crate::ui::{Fonts, rgba, rounded, utf16};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    time::Instant,
};
use windows::{
    Foundation::DateTime,
    Globalization::{Calendar, CalendarIdentifiers},
    Win32::{
        Foundation::LPARAM,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
        },
        System::SystemInformation::GetLocalTime,
    },
    core::{HSTRING, Result},
};
use windows_numerics::Vector2;
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

const NOTES_KEY: &str = r"Software\Belovyn\Native\Events";
const NOTE_MAX: usize = 140;

// month grid on the left, the chosen day on the right
const PAD: f32 = 16.0;
const GRID_W: f32 = 380.0;
const CARD: f32 = PAD + GRID_W + 16.0; // left edge of the day card
const HEAD: f32 = 88.0;
const DOW: f32 = 110.0;
const ROWS_TOP: f32 = 127.0;
const ROW: f32 = 20.5;
const FADE_MS: f32 = 140.0;
const DOT: f32 = 20.0; // diameter of the today and selected circles

const INK: u32 = 0xfff6fa;
const MUTED: u32 = 0x9a93a8;
const FAINT: u32 = 0x57525f;
const DARK: u32 = 0x1e1b24;
const RED: u32 = 0xff8a94;
const ACCENT: u32 = 0xd8bbff;
const AMBER: u32 = 0xffd98a;
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

// UTF-16 day numbers built at compile time, so the grid allocates nothing per frame
const NUMBERS: [[u16; 2]; 31] = {
    let mut table = [[0; 2]; 31];
    let mut i = 0;
    while i < 31 {
        let n = i as u16 + 1;
        table[i] = if n < 10 {
            [b'0' as u16 + n, 0]
        } else {
            [b'0' as u16 + n / 10, b'0' as u16 + n % 10]
        };
        i += 1;
    }
    table
};

fn number(day: u32) -> &'static [u16] {
    &NUMBERS[day as usize - 1][..if day < 10 { 1 } else { 2 }]
}

type Grid = [Day; 42];

#[derive(Clone, Copy)]
struct Day {
    number: i64, // days since 1970-01-01
    day: u32,
    outside: bool,
    holiday: Option<&'static str>,
}

thread_local! {
    static VIEW: Cell<Option<(i64, i64)>> = const { Cell::new(None) }; // None = this month
    static SELECTED: Cell<Option<i64>> = const { Cell::new(None) }; // None = today
    static CACHE: Cell<Option<((i64, i64, i64), Grid)>> = const { Cell::new(None) };
    static NOTES: RefCell<HashMap<i64, String>> = RefCell::new(load_notes());
    static EDITING: Cell<Option<i64>> = const { Cell::new(None) };
    static BEFORE: RefCell<String> = RefCell::default(); // the note before editing, for Esc
    // selected day simple fade-in: (day_number, started)
    static PICKED: Cell<(i64, Option<Instant>)> = const { Cell::new((0, None)) };
    static NOTE_LAYOUT: RefCell<Option<(String, f32, f32, IDWriteTextLayout)>> = const { RefCell::new(None) };
}

fn notes_key() -> Option<RegKey> {
    RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(NOTES_KEY)
        .ok()
        .map(|k| k.0)
}

fn load_notes() -> HashMap<i64, String> {
    let Some(key) = notes_key() else {
        return HashMap::new();
    };
    key.enum_values()
        .filter_map(|v| {
            let (name, _) = v.ok()?;
            Some((name.parse().ok()?, key.get_value(&name).ok()?))
        })
        .collect()
}

fn save_note(day: i64, note: &str) {
    if let Some(key) = notes_key() {
        if note.is_empty() {
            let _ = key.delete_value(day.to_string());
        } else {
            let _ = key.set_value(day.to_string(), &note);
        }
    }
    NOTES.with_borrow_mut(|notes| {
        if note.is_empty() {
            notes.remove(&day);
        } else {
            notes.insert(day, note.to_string());
        }
    });
}

fn note_of(day: i64) -> String {
    NOTES.with_borrow(|n| n.get(&day).cloned().unwrap_or_default())
}

// ---- typing on the island ----

pub fn editing() -> bool {
    EDITING.get().is_some()
}

fn start_editing(day: i64) {
    BEFORE.set(note_of(day));
    EDITING.set(Some(day));
}

// Every key is already saved, this only tidies up
pub fn finish() {
    if let Some(day) = EDITING.take() {
        save_note(day, note_of(day).trim());
    }
}

pub fn key(c: char) -> bool {
    let Some(day) = EDITING.get() else {
        return false;
    };
    let mut note = note_of(day);
    match c {
        '\r' => {
            finish();
            return true;
        }
        '\u{1b}' => {
            save_note(day, &BEFORE.take());
            EDITING.set(None);
            return true;
        }
        '\u{8}' => {
            note.pop();
        }
        // Ctrl+Backspace removes a word
        '\u{7f}' => {
            let cut = note.trim_end().rfind(' ').map_or(0, |i| i + 1);
            note.truncate(cut);
        }
        // Ctrl+V
        '\u{16}' => {
            let pasted = crate::clipboard::read_text().unwrap_or_default();
            let room = NOTE_MAX.saturating_sub(note.chars().count());
            note.extend(
                pasted
                    .chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .take(room),
            );
        }
        c if !c.is_control() && note.chars().count() < NOTE_MAX => note.push(c),
        _ => return false,
    }
    save_note(day, &note);
    true
}

// Civil date <-> day number (Howard Hinnant's algorithm)
pub fn to_days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let (era, yoe) = (y.div_euclid(400), y.rem_euclid(400));
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, (mp + 2) % 12 + 1);
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

pub fn weekday(days: i64) -> i64 {
    (days + 4).rem_euclid(7) // 0 = Sunday
}

fn today() -> i64 {
    let now = unsafe { GetLocalTime() };
    to_days(now.wYear.into(), now.wMonth.into(), now.wDay.into())
}

fn easter(year: i64) -> i64 {
    let (a, b, c) = (year % 19, year / 100, year % 100);
    let h = (19 * a + b - b / 4 - (b - (b + 8) / 25 + 1) / 3 + 15) % 30;
    let l = (32 + 2 * (b % 4) + 2 * (c / 4) - h - c % 4) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let n = h + l - 7 * m + 114;
    to_days(year, n / 31, n % 31 + 1)
}

// Windows already knows the Islamic and Chinese calendars, no tables needed
fn system(id: HSTRING) -> Result<Calendar> {
    let calendar = Calendar::new()?;
    calendar.ChangeCalendarSystem(&id)?;
    Ok(calendar)
}

fn convert(calendar: &Calendar, days: i64) -> Result<(i32, i32)> {
    // noon UTC, in 100ns ticks since 1601
    let ticks = (days + 134_774) * 864_000_000_000 + 432_000_000_000;
    calendar.SetDateTime(DateTime {
        UniversalTime: ticks,
    })?;
    Ok((calendar.Month()?, calendar.Day()?))
}

// Indonesian national holidays. Nyepi and Vesak have no formula.
fn holiday(
    days: i64,
    islamic: Option<&Calendar>,
    chinese: Option<&Calendar>,
) -> Option<&'static str> {
    let (year, month, day) = from_days(days);
    let fixed = match (month, day) {
        (1, 1) => Some("New Year"),
        (5, 1) => Some("Labour Day"),
        (6, 1) => Some("Pancasila Day"),
        (8, 17) => Some("Independence Day"),
        (12, 25) => Some("Christmas"),
        _ => None,
    };
    let christian = match days - easter(year) {
        -2 => Some("Good Friday"),
        0 => Some("Easter"),
        39 => Some("Ascension Day"),
        _ => None,
    };
    let hijri = islamic.and_then(|c| match convert(c, days).ok()? {
        (1, 1) => Some("Islamic New Year"),
        (3, 12) => Some("Maulid Nabi"),
        (7, 27) => Some("Isra Mikraj"),
        (10, 1 | 2) => Some("Idul Fitri"),
        (12, 10) => Some("Idul Adha"),
        _ => None,
    });
    let lunar = chinese.and_then(|c| match convert(c, days).ok()? {
        (1, 1) => Some("Imlek"),
        _ => None,
    });
    fixed.or(christian).or(hijri).or(lunar)
}

fn view() -> (i64, i64) {
    VIEW.get().unwrap_or_else(|| {
        let (y, m, _) = from_days(today());
        (y, m)
    })
}

// 0 = Sunday, 1 = Monday
fn week_start() -> i64 {
    if crate::prefs::read(|p| p.sunday_first) {
        0
    } else {
        1
    }
}

// The 42 cells of the shown month, rebuilt only when the month changes
fn cells() -> Grid {
    let (year, month) = view();
    let week = week_start();
    let key = (year, month, week);
    if let Some((cached, days)) = CACHE.get()
        && cached == key
    {
        return days;
    }
    let first = to_days(year, month, 1);
    let start = first - (weekday(first) - week).rem_euclid(7);
    let islamic = CalendarIdentifiers::UmAlQura().and_then(system).ok();
    let chinese = CalendarIdentifiers::ChineseLunar().and_then(system).ok();
    let days = std::array::from_fn(|i| {
        let number = start + i as i64;
        let (_, m, d) = from_days(number);
        Day {
            number,
            day: d as u32,
            outside: m != month,
            holiday: holiday(number, islamic.as_ref(), chinese.as_ref()),
        }
    });
    CACHE.set(Some((key, days)));
    days
}

pub fn scroll(down: bool) {
    finish();
    let (year, month) = view();
    let total = year * 12 + month - 1 + if down { 1 } else { -1 };
    VIEW.set(Some((total.div_euclid(12), total.rem_euclid(12) + 1)));
}

fn select(day: i64) {
    let (y, m, _) = from_days(day);
    SELECTED.set(Some(day));
    VIEW.set(Some((y, m)));
}

// True when the Today button has somewhere to take you
fn away() -> bool {
    let today = today();
    let (y, m, _) = from_days(today);
    SELECTED.get().is_some_and(|d| d != today) || view() != (y, m)
}

fn next_holiday(cells: &[Day], after: i64) -> Option<Day> {
    cells
        .iter()
        .find(|d| d.number > after && d.holiday.is_some())
        .copied()
}

fn picked_progress() -> f32 {
    let ms = if crate::prefs::read(|p| p.animations) {
        FADE_MS
    } else {
        1.0
    };
    PICKED
        .get()
        .1
        .map_or(1.0, |s| (s.elapsed().as_secs_f32() * 1000.0 / ms).min(1.0))
}

pub fn animating() -> bool {
    picked_progress() < 1.0
}

// Tracks the selected day and returns its simple ease-out fade amount (0.35..=1)
fn picked_fade(day: i64) -> f32 {
    let (last, _) = PICKED.get();
    if last != day {
        PICKED.set((day, Some(Instant::now())));
    }
    let t = picked_progress();
    let ease = 1.0 - (1.0 - t).powi(3);
    0.35 + 0.65 * ease
}

// "Today", "in 3 days", "2 days ago"
fn relative(days: i64) -> String {
    match days {
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        -1 => "Yesterday".into(),
        d if d > 0 => format!("in {d} days"),
        d => format!("{} days ago", -d),
    }
}

// The note wraps inside its box, with a caret at the end while typing
fn paragraph(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    dwrite: &IDWriteFactory5,
    format: &IDWriteTextFormat,
    note: &str,
    [left, top, right, bottom]: [f32; 4],
    caret: bool,
    alpha: f32,
) -> Result<()> {
    let (w, h) = (right - left, bottom - top);
    let layout = NOTE_LAYOUT.with_borrow_mut(|cache| -> Result<IDWriteTextLayout> {
        if let Some((text, cw, ch, layout)) = cache.as_ref()
            && text == note
            && (*cw - w).abs() < 0.5
            && (*ch - h).abs() < 0.5
        {
            return Ok(layout.clone());
        }
        let layout = unsafe {
            let text = utf16(note);
            let layout = dwrite.CreateTextLayout(&text, format, w, h)?;
            layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
            layout
        };
        *cache = Some((note.to_string(), w, h, layout.clone()));
        Ok(layout)
    })?;
    unsafe {
        brush.SetColor(&rgba(INK, alpha));
        target.DrawTextLayout(
            Vector2 { X: left, Y: top },
            &layout,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
        if caret {
            let (mut x, mut y) = (0.0, 0.0);
            let mut metrics = DWRITE_HIT_TEST_METRICS::default();
            let len = note.encode_utf16().count() as u32;
            layout.HitTestTextPosition(len, false, &mut x, &mut y, &mut metrics)?;
            brush.SetColor(&rgba(ACCENT, alpha));
            let bar = rounded(
                left + x + 1.0,
                top + y + 3.0,
                2.0,
                metrics.height - 6.0,
                1.0,
            );
            target.FillRoundedRectangle(&bar, brush);
        }
    }
    Ok(())
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    let glyphs = |s: &[u16], format: &IDWriteTextFormat, color: u32, rect: [f32; 4]| unsafe {
        let [left, top, right, bottom] = rect;
        brush.SetColor(&rgba(color, alpha));
        target.DrawText(
            s,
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
    let text = |s: &str, format: &IDWriteTextFormat, color: u32, rect: [f32; 4]| {
        glyphs(&utf16(s), format, color, rect);
    };
    let panel = |x: f32, y: f32, w: f32, h: f32, r: f32, color: u32, a: f32| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
        target.FillRoundedRectangle(&rounded(x, y, w, h, r), brush);
    };
    // no background until the cursor is over it
    let hover = |rect: [f32; 4]| {
        let hot = fx::zone(rect);
        hot.glow(target, brush, hot.rect[3] / 2.0, alpha);
    };

    let cells = cells();
    let today = today();
    let selected = SELECTED.get().unwrap_or(today);
    let (year, month) = view();

    // ---- month header ----
    let grid_right = PAD + GRID_W;
    let title = format!("{} {year}", MONTHS[month as usize - 1]);
    text(
        &title,
        &fonts.time,
        INK,
        [PAD + 8.0, HEAD, grid_right - 130.0, HEAD + 20.0],
    );
    if away() {
        let x = grid_right - 108.0;
        hover([x, HEAD, 52.0, 20.0]);
        text(
            "Today",
            &fonts.body,
            MUTED,
            [x, HEAD, x + 52.0, HEAD + 19.0],
        );
    }
    for (x, arrow) in [(grid_right - 48.0, "‹"), (grid_right - 22.0, "›")] {
        hover([x, HEAD, 20.0, 20.0]);
        text(
            arrow,
            &fonts.body,
            INK,
            [x, HEAD - 1.0, x + 20.0, HEAD + 19.0],
        );
    }

    let w = GRID_W / 7.0;
    for column in 0..7 {
        let weekday = (column + week_start() as usize) % 7;
        let x = PAD + w * column as f32;
        text(
            &DAYS[weekday][..3],
            &fonts.mini_label,
            MUTED,
            [x, DOW, x + w, ROWS_TOP - 2.0],
        );
    }

    // ---- the grid: one circle for today or the chosen day, numbers on top ----
    let fade = picked_fade(selected);
    NOTES.with_borrow(|notes| {
        for (i, day) in cells.iter().enumerate() {
            let (column, row) = ((i % 7) as f32, (i / 7) as f32);
            let (cx, cy) = (PAD + w * (column + 0.5), ROWS_TOP + ROW * (row + 0.5));
            let circle = |color: u32, a: f32| {
                let r = DOT / 2.0;
                panel(cx - r, cy - r, DOT, DOT, r, color, a);
            };
            // the whole cell is clickable, only the circle lights up
            let hot = fx::zone([cx - w / 2.0, cy - ROW / 2.0, w, ROW]);
            if day.number == today {
                circle(ACCENT, 1.0);
            } else if day.number == selected {
                circle(0xffffff, 0.16 * fade);
            } else if hot.amount > 0.0 {
                circle(0xffffff, 0.08 * hot.amount);
            }

            let color = if day.number == today {
                DARK
            } else if day.outside {
                FAINT
            } else if day.holiday.is_some() {
                RED
            } else {
                INK
            };
            glyphs(
                number(day.day),
                &fonts.body,
                color,
                [cx - w / 2.0, cy - 11.0, cx + w / 2.0, cy + 9.0],
            );

            // a note gets an amber dot
            if notes.contains_key(&day.number) {
                panel(cx + 11.0, cy - 8.0, 5.0, 5.0, 2.5, AMBER, 1.0);
            }
        }
    });

    // ---- the chosen day ----
    let right = width - PAD;
    let (left, inner) = (CARD + 14.0, right - 14.0);
    panel(CARD, HEAD, right - CARD, 160.0, 18.0, 0xffffff, 0.045);

    let (sy, sm, sd) = from_days(selected);
    text(
        &sd.to_string(),
        &fonts.hero,
        INK,
        [left, 94.0, left + 40.0, 130.0],
    );
    // the month is only worth saying when the grid shows a different one
    let elsewhere = (sy, sm) != (year, month);
    let name_top = if elsewhere { 96.0 } else { 103.0 };
    text(
        DAYS[weekday(selected) as usize],
        &fonts.time,
        INK,
        [left + 44.0, name_top, inner, name_top + 18.0],
    );
    if elsewhere {
        let month_year = format!("{} {sy}", MONTHS[sm as usize - 1]);
        text(
            &month_year,
            &fonts.date,
            MUTED,
            [left + 44.0, 112.0, inner, 127.0],
        );
    }

    let note = note_of(selected);
    let typing = EDITING.get() == Some(selected);

    if selected != today {
        text(
            &relative(selected - today),
            &fonts.mini_label,
            MUTED,
            [inner - 96.0, 98.0, inner - 24.0, 115.0],
        );
    }
    if !note.is_empty() {
        let x = inner - 20.0;
        hover([x, 97.0, 20.0, 20.0]);
        glyphs(
            &[0xE74D],
            &fonts.icon_centered,
            MUTED,
            [x, 97.0, x + 20.0, 117.0],
        );
    }

    let holiday = cells
        .iter()
        .find(|d| d.number == selected)
        .and_then(|d| d.holiday);
    let mut top = 134.0;
    if let Some(name) = holiday {
        panel(left, 137.0, 6.0, 6.0, 3.0, RED, 1.0);
        text(name, &fonts.date, RED, [left + 11.0, 132.0, inner, 148.0]);
        top = 152.0;
    }

    // the note area: click it and type
    let hot = fx::zone([CARD + 8.0, top, right - CARD - 16.0, 224.0 - top]);
    let hint = if hot.amount > 0.0 { INK } else { MUTED };
    let body = [left, top + 5.0, inner, 222.0];
    if note.is_empty() && !typing {
        glyphs(
            &[0xE70F],
            &fonts.icon,
            hint,
            [left, top + 9.0, left + 14.0, top + 25.0],
        );
        text(
            "Write something for this day",
            &fonts.date,
            hint,
            [left + 20.0, top + 8.0, inner, top + 26.0],
        );
    } else if let Err(e) = paragraph(
        target,
        brush,
        &fonts.dwrite,
        &fonts.label,
        &note,
        body,
        typing,
        alpha,
    ) {
        eprintln!("note draw failed: {e}");
    }

    // footer: key hints while typing, otherwise the next holiday
    let footer = [left, 228.0, inner, 244.0];
    if typing {
        text("Enter to save  ·  Esc to undo", &fonts.date, MUTED, footer);
    } else if let Some(day) = next_holiday(&cells, selected) {
        let name = day.holiday.unwrap_or_default();
        let hot = fx::zone([CARD + 8.0, 227.0, right - CARD - 16.0, 18.0]);
        hot.glow(target, brush, 9.0, alpha);
        let line = format!("Next: {name}  ·  {}", relative(day.number - today));
        text(&line, &fonts.date, MUTED, footer);
    }
}

pub fn click(lp: LPARAM, scale: f32, width: f32) {
    let x = f32::from(lp.0 as i16) / scale;
    let y = f32::from((lp.0 >> 16) as i16) / scale;
    let right = width - PAD;
    let grid_right = PAD + GRID_W;
    let selected = SELECTED.get().unwrap_or_else(today);
    let inside =
        |l: f32, t: f32, w: f32, h: f32| (l..l + w).contains(&x) && (t..t + h).contains(&y);

    // the note box starts typing, everything else ends it
    let holiday = cells()
        .iter()
        .any(|d| d.number == selected && d.holiday.is_some());
    let top = if holiday { 152.0 } else { 134.0 };
    if inside(CARD + 8.0, top, right - CARD - 16.0, 224.0 - top) {
        if !editing() {
            start_editing(selected);
        }
        return;
    }
    let was_editing = editing();
    finish();

    if inside(right - 34.0, 97.0, 20.0, 20.0) && !note_of(selected).is_empty() {
        save_note(selected, ""); // trash
    } else if away() && inside(grid_right - 108.0, HEAD, 52.0, 20.0) {
        VIEW.set(None);
        SELECTED.set(None);
    } else if inside(grid_right - 48.0, HEAD, 20.0, 20.0) {
        scroll(false);
    } else if inside(grid_right - 22.0, HEAD, 20.0, 20.0) {
        scroll(true);
    } else if inside(PAD, ROWS_TOP, GRID_W, ROW * 6.0) {
        let column = ((x - PAD) / (GRID_W / 7.0)) as usize;
        let row = ((y - ROWS_TOP) / ROW) as usize;
        if let Some(day) = cells().get(row * 7 + column) {
            // clicking the chosen day again starts writing
            if day.number == selected && !was_editing {
                start_editing(selected);
            }
            select(day.number);
        }
    } else if inside(CARD + 8.0, 227.0, right - CARD - 16.0, 18.0) {
        if let Some(day) = next_holiday(&cells(), selected) {
            select(day.number);
        }
    }
}
