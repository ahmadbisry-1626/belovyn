use crate::fx;
use crate::ui::{Fonts, rgba, rounded, utf16};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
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
use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{DEFAULT_GUI_FONT, GetStockObject},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::EM_SETLIMITTEXT,
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::{SetFocus, VK_ESCAPE, VK_RETURN},
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};
use windows_numerics::Vector2;
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

pub const WM_NOTE: u32 = WM_APP + 24;
const NOTES_KEY: &str = r"Software\Belovyn\Native\Events";

const PAD: f32 = 16.0;
const GRID: f32 = 190.0; // where the month grid begins
const HEAD: f32 = 86.0;
const DOW: f32 = 106.0;
const ROW: f32 = 22.0;
const ROWS_TOP: f32 = 121.0;
const RED: u32 = 0xff7b86;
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
    static CACHE: RefCell<((i64, i64, i64), Vec<Day>)> = RefCell::default();
}

thread_local! {
    static NOTES: RefCell<HashMap<i64, String>> = RefCell::new(load_notes());
    static OWNER: Cell<isize> = const { Cell::new(0) };
    static EDITOR: Cell<isize> = const { Cell::new(0) };
    static EDITING: Cell<i64> = const { Cell::new(0) };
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

// Splits a long note so it fits the card
fn two_lines(note: &str) -> (&str, &str) {
    let Some((limit, _)) = note.char_indices().nth(20) else {
        return (note, "");
    };
    let cut = note[..limit].rfind(' ').unwrap_or(limit);
    (&note[..cut], note[cut..].trim_start())
}

// Enter saves, Esc cancels
unsafe extern "system" fn input_proc(
    edit: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    unsafe {
        let key = wp.0 as u16;
        let ours = key == VK_RETURN.0 || key == VK_ESCAPE.0;
        if msg == WM_KEYDOWN && ours {
            if key == VK_RETURN.0 {
                let mut buffer = [0u16; 100];
                let length = GetWindowTextW(edit, &mut buffer) as usize;
                let note = String::from_utf16_lossy(&buffer[..length]);
                save_note(EDITING.get(), note.trim());
                let owner = HWND(OWNER.get() as *mut _);
                let _ = PostMessageW(Some(owner), WM_NOTE, WPARAM(0), LPARAM(0));
            }
            if let Ok(window) = GetParent(edit) {
                let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            return LRESULT(0);
        }
        if msg == WM_CHAR && ours {
            return LRESULT(0);
        }
        DefSubclassProc(edit, msg, wp, lp)
    }
}

unsafe extern "system" fn editor_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_DESTROY {
        EDITOR.set(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn open_editor(owner: HWND, day: i64) -> Result<()> {
    unsafe {
        if EDITOR.get() != 0 {
            let _ = DestroyWindow(HWND(EDITOR.get() as *mut _));
        }
        OWNER.set(owner.0 as isize);
        EDITING.set(day);

        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(editor_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("BelovynNote"),
            ..Default::default()
        };
        RegisterClassW(&class);

        let (_, m, d) = from_days(day);
        let title = HSTRING::from(format!("Note for {d} {}", MONTHS[m as usize - 1]));
        let scale = GetDpiForWindow(owner) as f32 / 96.0;
        let px = |v: f32| (v * scale).round() as i32;
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class.lpszClassName,
            &title,
            WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            (GetSystemMetrics(SM_CXSCREEN) - px(320.0)) / 2,
            px(270.0),
            px(320.0),
            px(72.0),
            Some(owner),
            None,
            Some(instance),
            None,
        )?;
        EDITOR.set(window.0 as isize);

        let mut area = RECT::default();
        GetClientRect(window, &mut area)?;
        let old = NOTES.with_borrow(|n| n.get(&day).cloned().unwrap_or_default());
        let edit = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("EDIT"),
            &HSTRING::from(old),
            WINDOW_STYLE(ES_AUTOHSCROLL as u32) | WS_CHILD | WS_VISIBLE | WS_BORDER,
            px(8.0),
            px(6.0),
            area.right - px(16.0),
            area.bottom - px(12.0),
            Some(window),
            None,
            Some(instance),
            None,
        )?;
        let font = GetStockObject(DEFAULT_GUI_FONT);
        SendMessageW(
            edit,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
        SendMessageW(edit, EM_SETLIMITTEXT, Some(WPARAM(40)), Some(LPARAM(0)));
        let _ = SetWindowSubclass(edit, Some(input_proc), 1, 0);
        let _ = SetForegroundWindow(window);
        let _ = SetFocus(Some(edit));
    }
    Ok(())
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
fn cells() -> Vec<Day> {
    let (year, month) = view();
    let week = week_start();
    CACHE.with_borrow_mut(|(key, days)| {
        if *key != (year, month, week) {
            let first = to_days(year, month, 1);
            let start = first - (weekday(first) - week).rem_euclid(7);
            let islamic = CalendarIdentifiers::UmAlQura().and_then(system).ok();
            let chinese = CalendarIdentifiers::ChineseLunar().and_then(system).ok();
            *days = (start..start + 42)
                .map(|number| {
                    let (_, m, d) = from_days(number);
                    let holiday = holiday(number, islamic.as_ref(), chinese.as_ref());
                    Day {
                        number,
                        day: d as u32,
                        outside: m != month,
                        holiday,
                    }
                })
                .collect();
            *key = (year, month, week);
        }
        days.clone()
    })
}

pub fn scroll(down: bool) {
    let (year, month) = view();
    let total = year * 12 + month - 1 + if down { 1 } else { -1 };
    VIEW.set(Some((total.div_euclid(12), total.rem_euclid(12) + 1)));
}

fn cell_width(width: f32) -> f32 {
    (width - PAD - GRID) / 7.0
}

// True when the Today button has somewhere to take you
fn away() -> bool {
    let today = today();
    let (y, m, _) = from_days(today);
    SELECTED.get().is_some_and(|d| d != today) || view() != (y, m)
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    let text = |s: &str, format: &IDWriteTextFormat, color: u32, rect: [f32; 4]| unsafe {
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
    let panel = |x: f32, y: f32, w: f32, h: f32, r: f32, color: u32, a: f32| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
        target.FillRoundedRectangle(&rounded(x, y, w, h, r), brush);
    };
    let circle = |x: f32, y: f32, r: f32, color: u32, a: f32, fill: bool| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
        let shape = D2D1_ELLIPSE {
            point: Vector2 { X: x, Y: y },
            radiusX: r,
            radiusY: r,
        };
        if fill {
            target.FillEllipse(&shape, brush);
        } else {
            target.DrawEllipse(&shape, brush, 1.2, None);
        }
    };

    let cells = cells();
    let today = today();
    let selected = SELECTED.get().unwrap_or(today);
    let (year, month) = view();
    let right = width - PAD;

    // left card: the selected day
    let (sy, sm, sd) = from_days(selected);
    let (left, side) = (PAD + 14.0, GRID - 24.0);
    panel(PAD, 88.0, GRID - PAD - 14.0, 164.0, 16.0, 0xffffff, 0.05);
    text(
        DAYS[weekday(selected) as usize],
        &fonts.date,
        ACCENT,
        [left, 96.0, side, 112.0],
    );
    text(
        &sd.to_string(),
        &fonts.hero,
        0xffffff,
        [left, 111.0, side, 143.0],
    );
    let month_year = format!("{} {sy}", MONTHS[sm as usize - 1]);
    text(
        &month_year,
        &fonts.date,
        0x9a96a3,
        [left, 143.0, side, 159.0],
    );
    panel(left, 166.0, side - left, 1.0, 0.0, 0xffffff, 0.08);

    let current = cells
        .iter()
        .find(|d| d.number == selected && d.holiday.is_some());

    if let Some(note) = NOTES.with_borrow(|n| n.get(&selected).cloned()) {
        let (first, second) = two_lines(&note);
        // the holiday keeps its place above the note
        let (title, color) = match current.and_then(|d| d.holiday) {
            Some(name) => (name, RED),
            None => ("Note", AMBER),
        };
        text(title, &fonts.date, color, [left, 171.0, side, 186.0]);
        text(first, &fonts.label, 0xffffff, [left, 186.0, side, 204.0]);
        text(second, &fonts.label, 0xffffff, [left, 202.0, side, 220.0]);

        // delete button
        let hot = fx::zone([side - 20.0, 96.0, 20.0, 20.0]);
        circle(
            side - 10.0,
            106.0,
            hot.rect[2] / 2.0,
            RED,
            0.12 + 0.18 * hot.amount,
            true,
        );
        text(
            "\u{E74D}",
            &fonts.icon_centered,
            RED,
            [side - 20.0, 96.0, side, 116.0],
        );
    } else {
        let next = cells
            .iter()
            .find(|d| d.number > selected && d.holiday.is_some());
        if let Some(day) = current.or(next) {
            let title = if current.is_some() {
                "Holiday"
            } else {
                "Coming up"
            };
            let (_, m, d) = from_days(day.number);
            let name = day.holiday.unwrap_or_default();
            let date = format!("{d} {}", MONTHS[m as usize - 1]);
            text(title, &fonts.date, 0x9a96a3, [left, 171.0, side, 186.0]);
            text(name, &fonts.label, RED, [left, 186.0, side, 204.0]);
            text(&date, &fonts.date, 0x9a96a3, [left, 203.0, side, 218.0]);
        }
    }

    // bottom buttons
    let back = away();
    let mid = (left + side) / 2.0;
    let end = if back { mid - 3.0 } else { side };
    let label = if NOTES.with_borrow(|n| n.contains_key(&selected)) {
        "Edit"
    } else {
        "+ Note"
    };
    let hot = fx::zone([left, 224.0, end - left, 20.0]);
    let [x, y, w, h] = hot.rect;
    panel(x, y, w, h, 10.0, ACCENT, 0.16);
    hot.glow(target, brush, 10.0, alpha);
    text(label, &fonts.body, ACCENT, [left, 224.0, end, 244.0]);
    if back {
        let hot = fx::zone([mid + 3.0, 224.0, side - mid - 3.0, 20.0]);
        let [x, y, w, h] = hot.rect;
        panel(x, y, w, h, 10.0, 0xffffff, 0.07);
        hot.glow(target, brush, 10.0, alpha);
        text(
            "Today",
            &fonts.body,
            0xffffff,
            [mid + 3.0, 224.0, side, 244.0],
        );
    }

    // header: month title and arrow buttons
    let title = format!("{} {year}", MONTHS[month as usize - 1]);
    text(
        &title,
        &fonts.time,
        0xffffff,
        [GRID + 10.0, HEAD, right - 60.0, DOW],
    );
    for (x, arrow) in [(right - 38.0, "‹"), (right - 11.0, "›")] {
        let hot = fx::zone([x - 10.0, 86.0, 20.0, 20.0]);
        circle(
            x,
            96.0,
            hot.rect[2] / 2.0,
            0xffffff,
            0.07 + 0.14 * hot.amount,
            true,
        );
        text(
            arrow,
            &fonts.body,
            0xffffff,
            [x - 10.0, 85.0, x + 10.0, 105.0],
        );
    }

    let w = cell_width(width);
    for column in 0..7 {
        let name = DAYS[(column + week_start() as usize) % 7][..3].to_uppercase();
        let x = GRID + w * column as f32;
        text(
            &name,
            &fonts.mini_label,
            0x77737f,
            [x, DOW, x + w, ROWS_TOP],
        );
    }

    for (i, day) in cells.iter().enumerate() {
        let x = GRID + w * (i % 7) as f32;
        let y = ROWS_TOP + ROW * (i / 7) as f32;
        let center = x + w / 2.0;
        let noted = NOTES.with_borrow(|n| n.contains_key(&day.number));

        let hot = fx::zone([center - 11.0, y, 22.0, 22.0]);
        let [hx, hy, hw, hh] = hot.rect;
        if noted {
            panel(hx, hy, hw, hh, hw / 2.0, AMBER, 0.18);
        }
        hot.glow(target, brush, hw / 2.0, alpha);

        if day.number == today {
            circle(center, y + ROW / 2.0, 10.5, ACCENT, 1.0, true);
        } else if day.number == selected {
            circle(center, y + ROW / 2.0, 10.0, ACCENT, 1.0, false);
        }
        let color = if day.number == today {
            0x1e1b24
        } else if noted {
            AMBER
        } else if day.outside {
            0x55515c
        } else if day.holiday.is_some() || weekday(day.number) == 0 {
            RED
        } else {
            0xe8e6ee
        };
        text(
            &day.day.to_string(),
            &fonts.body,
            color,
            [x, y, x + w, y + ROW],
        );

        if noted && day.number == today {
            // today is already filled, so the note shows as an outer ring
            circle(center, y + ROW / 2.0, 12.0, AMBER, 1.0, false);
        } else if !noted && day.holiday.is_some() && !day.outside && day.number != today {
            circle(center, y + ROW - 2.5, 1.4, RED, 1.0, true);
        }
    }
}

pub fn click(hwnd: HWND, lp: LPARAM, scale: f32, width: f32) {
    let x = f32::from(lp.0 as i16) / scale;
    let y = f32::from((lp.0 >> 16) as i16) / scale;
    let right = width - PAD;

    if x < GRID {
        let day = SELECTED.get().unwrap_or_else(today);
        if y >= 222.0 {
            let back = away();
            let mid = (PAD + 14.0 + GRID - 24.0) / 2.0;
            if back && x >= mid {
                VIEW.set(None);
                SELECTED.set(None);
            } else if let Err(e) = open_editor(hwnd, day) {
                eprintln!("note editor failed: {e}");
            }
        } else if (96.0..116.0).contains(&y) && (GRID - 44.0..GRID - 24.0).contains(&x) {
            // trash button, does nothing on days without a note
            save_note(day, "");
        }
    } else if (HEAD..DOW).contains(&y) {
        // month arrows
        if (right - 50.0..right - 25.0).contains(&x) {
            scroll(false);
        } else if x >= right - 25.0 {
            scroll(true);
        }
    } else if y >= ROWS_TOP && x < right {
        // dates
        let column = ((x - GRID) / cell_width(width)) as usize;
        let row = ((y - ROWS_TOP) / ROW) as usize;
        if let Some(day) = cells().get(row * 7 + column).filter(|_| column < 7) {
            SELECTED.set(Some(day.number));
            let (y, m, _) = from_days(day.number);
            VIEW.set(Some((y, m)));
        }
    }
}
