use crate::ui::{Fonts, rgba, rounded, utf16};
use std::cell::{Cell, RefCell};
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

const PAD: f32 = 16.0;
const GRID: f32 = 196.0; // where the month grid begins
const HEAD: f32 = 88.0;
const DOW: f32 = 104.0;
const ROW: f32 = 19.0;
const ROWS_TOP: f32 = 119.0;
const RED: u32 = 0xff6b6b;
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
    let cells = cells();
    let today = today();
    let selected = SELECTED.get().unwrap_or(today);
    let (year, month) = view();

    // left side: the selected day
    let (sy, sm, sd) = from_days(selected);
    let side = GRID - 12.0;
    text(
        DAYS[weekday(selected) as usize],
        &fonts.body,
        0x8bdfff,
        [PAD, 92.0, side, 110.0],
    );
    text(
        &sd.to_string(),
        &fonts.time,
        0xffffff,
        [PAD + 76.0, 114.0, side, 136.0],
    );
    text(
        &format!("{} {sy}", MONTHS[sm as usize - 1]),
        &fonts.body,
        0x888888,
        [PAD, 140.0, side, 158.0],
    );
    if let Some(name) = cells
        .iter()
        .find(|d| d.number == selected)
        .and_then(|d| d.holiday)
    {
        text(name, &fonts.body, RED, [PAD, 166.0, side, 184.0]);
    }
    if SELECTED.get().is_some() || VIEW.get().is_some() {
        text("Today", &fonts.body, 0x8bdfff, [PAD, 208.0, side, 228.0]);
    }

    // month header
    let right = width - PAD;
    let title = format!("{} {year}", MONTHS[month as usize - 1]);
    text(&title, &fonts.body, 0xffffff, [GRID, HEAD, right, DOW]);
    text("‹", &fonts.body, 0x8bdfff, [GRID, HEAD, GRID + 24.0, DOW]);
    text("›", &fonts.body, 0x8bdfff, [right - 24.0, HEAD, right, DOW]);

    let w = cell_width(width);
    for column in 0..7 {
        let name = &DAYS[(column + week_start() as usize) % 7][..2];
        let x = GRID + w * column as f32;
        text(name, &fonts.body, 0x666666, [x, DOW, x + w, ROWS_TOP]);
    }
    for (i, day) in cells.iter().enumerate() {
        let x = GRID + w * (i % 7) as f32;
        let y = ROWS_TOP + ROW * (i / 7) as f32;
        if day.number == selected || day.number == today {
            let opacity = if day.number == selected { 0.25 } else { 0.1 };
            unsafe {
                brush.SetColor(&rgba(0x8bdfff, opacity * alpha));
                target.FillRoundedRectangle(&rounded(x + 4.0, y, w - 8.0, ROW - 1.0, 6.0), brush);
            }
        }
        let color = match (day.outside, day.holiday, weekday(day.number)) {
            (true, ..) => 0x4a4a50,
            (_, Some(_), _) | (_, _, 0) => RED,
            _ => 0xdddddd,
        };
        text(
            &day.day.to_string(),
            &fonts.body,
            color,
            [x, y, x + w, y + ROW],
        );
    }
}

pub fn click(lp: LPARAM, scale: f32, width: f32) {
    let x = f32::from(lp.0 as i16) / scale;
    let y = f32::from((lp.0 >> 16) as i16) / scale;
    let right = width - PAD;

    if x < GRID {
        if y >= 204.0 {
            VIEW.set(None);
            SELECTED.set(None);
        }
    } else if (HEAD..DOW).contains(&y) {
        if x < GRID + 30.0 {
            scroll(false);
        } else if x > right - 30.0 {
            scroll(true);
        }
    } else if y >= ROWS_TOP && x < right {
        let column = ((x - GRID) / cell_width(width)) as usize;
        let row = ((y - ROWS_TOP) / ROW) as usize;
        if let Some(day) = cells().get(row * 7 + column).filter(|_| column < 7) {
            SELECTED.set(Some(day.number));
            let (y, m, _) = from_days(day.number);
            VIEW.set(Some((y, m)));
        }
    }
}
