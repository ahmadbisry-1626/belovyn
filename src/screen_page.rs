use crate::shelf::{Icon, load_icon};
use crate::{
    calendar::{to_days, weekday},
    fx,
    notif_page::layout,
    prefs, screentime,
    ui::{Fonts, rgba, rounded},
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicIsize, Ordering},
    },
    thread,
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    Graphics::{Direct2D::Common::*, Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM},
    System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
    UI::WindowsAndMessaging::{PostMessageW, WM_APP},
};
use windows::Win32::{
    Graphics::{Direct2D::*, DirectWrite::*},
    System::SystemInformation::GetLocalTime,
};
use windows_numerics::{Matrix3x2, Vector2};

const PAD: f32 = 16.0;
const TOP: f32 = 86.0;
const LIST_X: f32 = 282.0;
const ROW: f32 = 41.0;
const SHOWN: usize = 6;
const GRID_Y: f32 = 208.0;

const INK: u32 = 0xFFF6FA;
const MUTED: u32 = 0x9A93A8;
const ACCENT: u32 = 0xD8BBFF;
const DARK: u32 = 0x1E1B24;
const COLORS: [u32; 5] = [0xD8BBFF, 0xFFB3D9, 0x9DF3C4, 0x9ED8FF, 0xFFD98A];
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
const DAY_LABELS: [&str; 31] = [
    "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16", "17",
    "18", "19", "20", "21", "22", "23", "24", "25", "26", "27", "28", "29", "30", "31",
];

struct AppRow {
    name: String,
    initial: String,
    pretty: String,
    spent: u32,
    color: u32,
}

#[derive(PartialEq, Eq)]
struct Key {
    today: i64,
    range: usize,
    picked: Option<i64>,
    sunday_first: bool,
    revision: u64,
}

struct Snapshot {
    key: Key,
    month: Month,
    heading: String,
    versus: &'static str,
    apps: Vec<AppRow>,
    total: u32,
    old: u32,
    days: [u32; 31],
    busiest: u32,
}

thread_local! {
    static RANGE: Cell<usize> = const { Cell::new(0) };
    static PICKED: Cell<Option<i64>> = const { Cell::new(None) };
    static SCROLL: Cell<usize> = const { Cell::new(0) };
    static SNAPSHOT: RefCell<Option<Snapshot>> = const { RefCell::new(None) };
}

pub const WM_ICONS: u32 = WM_APP + 30;
static OWNER: AtomicIsize = AtomicIsize::new(0);
static LOADED: Mutex<Vec<(String, Option<Icon>)>> = Mutex::new(Vec::new());

thread_local! {
    // None = still loading, or this app has no icon
    static BITMAPS: RefCell<HashMap<String, Option<ID2D1Bitmap>>> = RefCell::new(HashMap::new());
}

pub fn start(hwnd: HWND) {
    OWNER.store(hwnd.0 as isize, Ordering::Relaxed);
}

// Turns finished loads into bitmaps, then asks for the ones still missing
fn prepare_icons(target: &ID2D1RenderTarget, visible: &[AppRow]) {
    let done = std::mem::take(&mut *LOADED.lock().unwrap_or_else(|e| e.into_inner()));
    BITMAPS.with_borrow_mut(|cache| {
        for (app, icon) in done {
            let bitmap = icon.and_then(|icon| {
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
                unsafe {
                    let pixels = icon.pixels.as_ptr().cast();
                    target
                        .CreateBitmap(size, Some(pixels), icon.width * 4, &properties)
                        .ok()
                }
            });
            cache.insert(app, bitmap);
        }

        let wanted: Vec<(String, String)> = visible
            .iter()
            .filter(|row| !cache.contains_key(&row.name))
            .filter_map(|row| Some((row.name.clone(), screentime::path_of(&row.name)?)))
            .collect();
        if wanted.is_empty() {
            return;
        }
        for (app, _) in &wanted {
            cache.insert(app.clone(), None);
        }
        let owner = OWNER.load(Ordering::Relaxed);
        thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            for (app, path) in wanted {
                let icon = load_icon(&path).ok();
                LOADED
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push((app, icon));
            }
            let _ = PostMessageW(Some(HWND(owner as *mut _)), WM_ICONS, WPARAM(0), LPARAM(0));
            CoUninitialize();
        });
    });
}

fn draw_icon(target: &ID2D1RenderTarget, app: &str, [x, y, w, h]: [f32; 4], alpha: f32) -> bool {
    BITMAPS.with_borrow(|cache| {
        let Some(Some(bitmap)) = cache.get(app) else {
            return false;
        };
        let area = D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        unsafe {
            target.DrawBitmap(
                bitmap,
                Some(&area),
                alpha,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
        true
    })
}

struct Month {
    today: i64,
    first: i64,
    length: usize,
    before: i64,   // first day of last month
    offset: usize, // empty cells before day 1
    index: usize,  // 0 = January
    sunday_first: bool,
}

fn month() -> Month {
    let now = unsafe { GetLocalTime() };
    let (y, m) = (i64::from(now.wYear), i64::from(now.wMonth));
    let first = to_days(y, m, 1);
    let next = if m == 12 {
        to_days(y + 1, 1, 1)
    } else {
        to_days(y, m + 1, 1)
    };
    let before = if m == 1 {
        to_days(y - 1, 12, 1)
    } else {
        to_days(y, m - 1, 1)
    };
    let sunday_first = prefs::read(|p| p.sunday_first);
    let week_start = if sunday_first { 0 } else { 1 };
    Month {
        today: to_days(y, m, now.wDay.into()),
        first,
        length: (next - first) as usize,
        before,
        offset: (weekday(first) - week_start).rem_euclid(7) as usize,
        index: m as usize - 1,
        sunday_first,
    }
}

fn with_snapshot<R>(f: impl FnOnce(&Snapshot) -> R) -> R {
    let m = month();
    let key = Key {
        today: m.today,
        range: RANGE.get(),
        picked: PICKED.get(),
        sunday_first: m.sunday_first,
        revision: screentime::revision(),
    };
    SNAPSHOT.with_borrow_mut(|slot| {
        let rebuild = slot.as_ref().is_none_or(|s| s.key != key);
        if rebuild {
            let (from, to, old_from, old_to, heading, versus) = period(&m);
            let raw = screentime::per_app(from, to);
            let total: u32 = raw.iter().map(|a| a.1).sum();
            let old = screentime::total(old_from, old_to);
            let mut days = [0u32; 31];
            screentime::per_day(m.first, &mut days[..m.length]);
            let busiest = days.iter().copied().max().unwrap_or(0).max(1);
            let apps = raw
                .into_iter()
                .map(|(name, spent)| {
                    let color = COLORS[name.bytes().map(usize::from).sum::<usize>() % COLORS.len()];
                    let mut letters = name.chars();
                    let initial = letters
                        .next()
                        .map(|c| c.to_uppercase().to_string())
                        .unwrap_or_default();
                    let pretty = format!("{initial}{}", letters.as_str());
                    AppRow {
                        name,
                        initial,
                        pretty,
                        spent,
                        color,
                    }
                })
                .collect();
            *slot = Some(Snapshot {
                key,
                month: m,
                heading,
                versus,
                apps,
                total,
                old,
                days,
                busiest,
            });
        }
        f(slot.as_ref().unwrap())
    })
}

// (from, to, earlier from, earlier to, heading, what it's compared with)
fn period(m: &Month) -> (i64, i64, i64, i64, String, &'static str) {
    let t = m.today;
    if let Some(d) = PICKED.get() {
        let name = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][weekday(d) as usize];
        let heading = format!("{name}, {} {}", d - m.first + 1, &MONTHS[m.index][..3]);
        return (d, d, d - 1, d - 1, heading, "the day before");
    }
    match RANGE.get() {
        0 => (t, t, t - 1, t - 1, "Today".into(), "yesterday"),
        1 => (
            t - 6,
            t,
            t - 13,
            t - 7,
            "Last 7 days".into(),
            "the week before",
        ),
        _ => {
            let same_point = (m.before + t - m.first).min(m.first - 1);
            (
                m.first,
                t,
                m.before,
                same_point,
                MONTHS[m.index].into(),
                "last month",
            )
        }
    }
}

fn duration(s: u32) -> String {
    match s {
        3600.. => format!("{}h {}m", s / 3600, s % 3600 / 60),
        60.. => format!("{}m", s / 60),
        _ => format!("{s}s"),
    }
}

fn range_rect(i: usize) -> [f32; 4] {
    [PAD + 2.0 + 74.0 * i as f32, TOP + 2.0, 70.0, 22.0]
}

fn day_rect(cell: usize) -> [f32; 4] {
    [
        PAD + 35.0 * (cell % 7) as f32,
        GRID_Y + 21.0 * (cell / 7) as f32,
        32.0,
        19.0,
    ]
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    let text = |s: &str,
                format: &IDWriteTextFormat,
                align: DWRITE_TEXT_ALIGNMENT,
                color: u32,
                [x, y, w, h]: [f32; 4]| {
        let Some(made) = layout(fonts, s, format, w, h, align) else {
            return;
        };
        unsafe {
            brush.SetColor(&rgba(color, alpha));
            target.DrawTextLayout(
                Vector2 { X: x, Y: y },
                &made,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
    };
    let fill = |[x, y, w, h]: [f32; 4], radius: f32, color: u32, a: f32| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
        target.FillRoundedRectangle(&rounded(x, y, w, h, radius), brush);
    };
    let left = DWRITE_TEXT_ALIGNMENT_LEADING;
    let right = DWRITE_TEXT_ALIGNMENT_TRAILING;
    let center = DWRITE_TEXT_ALIGNMENT_CENTER;

    with_snapshot(|s| {
        let m = &s.month;
        let picked = s.key.picked;
        let apps = &s.apps;
        let total = s.total;
        let old = s.old;

        // ---- range switch ----
        fill([PAD, TOP, 224.0, 26.0], 13.0, 0x000000, 0.25);
        for (i, label) in ["Today", "7 days", "Month"].into_iter().enumerate() {
            let rect = range_rect(i);
            let on = picked.is_none() && s.key.range == i;
            let hot = fx::zone(rect);
            if on {
                fill(rect, 11.0, ACCENT, 0.96);
            } else {
                hot.glow(target, brush, 11.0, alpha);
            }
            text(
                label,
                &fonts.tile_title,
                center,
                if on { DARK } else { MUTED },
                rect,
            );
        }

        // ---- total ----
        text(
            &s.heading,
            &fonts.date,
            left,
            MUTED,
            [PAD, 116.0, 240.0, 16.0],
        );
        let (x, y, k) = (PAD, 131.0, 1.5);
        unsafe {
            target.SetTransform(&Matrix3x2 {
                M11: k,
                M12: 0.0,
                M21: 0.0,
                M22: k,
                M31: x * (1.0 - k),
                M32: y * (1.0 - k),
            });
            text(
                &duration(total),
                &fonts.hero,
                left,
                INK,
                [x, y, 160.0, 28.0],
            );
            target.SetTransform(&Matrix3x2::identity());
        }
        let compare = if old == 0 {
            "Nothing earlier to compare".to_string()
        } else {
            let change = (i64::from(total) - i64::from(old)) * 100 / i64::from(old);
            let way = if change >= 0 { "more" } else { "less" };
            format!("{}% {way} than {}", change.abs(), s.versus)
        };
        text(
            &compare,
            &fonts.date,
            left,
            ACCENT,
            [PAD, 173.0, 245.0, 16.0],
        );

        // ---- month heatmap ----
        let sunday = m.sunday_first;
        for col in 0..7 {
            let day = (col + usize::from(!sunday)) % 7;
            let [dx, _, w, _] = day_rect(col);
            let letter = ["S", "M", "T", "W", "T", "F", "S"][day];
            text(letter, &fonts.tile_sub, center, MUTED, [dx, 192.0, w, 14.0]);
        }
        for (i, &spent) in s.days.iter().take(m.length).enumerate() {
            let day = m.first + i as i64;
            let rect = day_rect(m.offset + i);
            let chosen = picked == Some(day);
            if chosen {
                fill(rect, 7.0, INK, 1.0);
            } else if spent > 0 {
                fill(
                    rect,
                    7.0,
                    ACCENT,
                    0.12 + 0.55 * spent as f32 / s.busiest as f32,
                );
            } else {
                fill(rect, 7.0, 0xFFFFFF, 0.04);
            }
            if day <= m.today {
                fx::zone(rect).glow(target, brush, 7.0, alpha);
            }
            let color = if chosen {
                DARK
            } else if day > m.today {
                0x5E586C
            } else if day == m.today {
                0xFFD98A
            } else {
                INK
            };
            text(DAY_LABELS[i], &fonts.tile_sub, center, color, rect);
        }

        // ---- apps ----
        let w = width - PAD - LIST_X;
        if apps.is_empty() {
            text(
                "Nothing tracked here",
                &fonts.time,
                center,
                INK,
                [LIST_X, 180.0, w, 22.0],
            );
            text(
                "Usage shows up as you work",
                &fonts.date,
                center,
                MUTED,
                [LIST_X, 203.0, w, 18.0],
            );
            return;
        }
        let first = SCROLL.get().min(apps.len().saturating_sub(SHOWN));
        SCROLL.set(first);
        let end = (first + SHOWN).min(apps.len());
        prepare_icons(target, &apps[first..end]);
        let top = apps[0].spent.max(1) as f32;
        for (row, app) in apps.iter().skip(first).take(SHOWN).enumerate() {
            let y = TOP + ROW * row as f32;
            fill([LIST_X, y, w, 38.0], 12.0, 0xFFFFFF, 0.045);
            let avatar = [LIST_X + 8.0, y + 5.0, 28.0, 28.0];
            if !draw_icon(target, &app.name, avatar, alpha) {
                fill(avatar, 9.0, app.color, 0.22);
                text(&app.initial, &fonts.time, center, app.color, avatar);
            }
            let tx = LIST_X + 44.0;
            text(
                &app.pretty,
                &fonts.tile_title,
                left,
                INK,
                [tx, y + 4.0, w - 140.0, 18.0],
            );
            text(
                &duration(app.spent),
                &fonts.date,
                right,
                MUTED,
                [LIST_X + w - 92.0, y + 4.0, 80.0, 18.0],
            );
            let track = w - 56.0;
            fill([tx, y + 27.0, track, 4.0], 2.0, 0xFFFFFF, 0.08);
            fill(
                [tx, y + 27.0, (track * app.spent as f32 / top).max(4.0), 4.0],
                2.0,
                app.color,
                0.9,
            );
        }
        if apps.len() > SHOWN {
            let track = ROW * SHOWN as f32 - 3.0;
            let thumb = (track * SHOWN as f32 / apps.len() as f32).max(18.0);
            let at = first as f32 / (apps.len() - SHOWN) as f32 * (track - thumb);
            fill([width - 9.0, TOP + at, 3.0, thumb], 1.5, ACCENT, 0.5);
        }
    });
}

pub fn click(x: f32, y: f32) {
    let inside = |[rx, ry, w, h]: [f32; 4]| (rx..rx + w).contains(&x) && (ry..ry + h).contains(&y);
    if let Some(i) = (0..3).find(|&i| inside(range_rect(i))) {
        RANGE.set(i);
        PICKED.set(None);
        SCROLL.set(0);
        return;
    }
    let m = month();
    let hit = (0..m.length).find(|&i| inside(day_rect(m.offset + i)));
    if let Some(day) = hit.map(|i| m.first + i as i64).filter(|&d| d <= m.today) {
        // click the same day again to go back
        PICKED.set((PICKED.get() != Some(day)).then_some(day));
        SCROLL.set(0);
    }
}

pub fn scroll(down: bool) {
    let last = with_snapshot(|s| s.apps.len()).saturating_sub(SHOWN);
    let next = if down {
        SCROLL.get() + 1
    } else {
        SCROLL.get().saturating_sub(1)
    };
    SCROLL.set(next.min(last));
}
