use windows::{
    Win32::{
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
        },
        System::SystemInformation::GetLocalTime,
    },
    core::{PCWSTR, Result, w},
};

static FREDOKA: &[u8] = include_bytes!("../assets/Baloo2.ttf");

// label, icon glyph from Segoe MDL2 Assets
const TABS: [(&str, &str); 9] = [
    ("Tools", "\u{E90F}"),
    ("Media", "\u{E8D6}"),
    ("Alerts", "\u{EA8F}"),
    ("Shelf", "\u{E81E}"),
    ("Calendar", "\u{E787}"),
    ("Weather", "\u{E706}"),
    ("Screen Time", "\u{E823}"),
    ("To-do", "\u{E9D5}"),
    ("Control", "\u{E9E9}"),
];

const PAD: f32 = 16.0;
const PILL_TOP: f32 = 50.0;
const PILL_H: f32 = 32.0;
const ICON_W: f32 = 12.0;
const GAP: f32 = 6.0;

pub struct View {
    pub open: f32,
    pub eye: f32,
    pub look: f32,
    pub pill: f32,
    pub wide: f32,
    pub tall: f32,
    pub tab: usize,
    pub hover: Option<usize>,
}

pub struct Fonts {
    pub dwrite: IDWriteFactory5,
    pub time: IDWriteTextFormat,
    pub date: IDWriteTextFormat,
    pub icon: IDWriteTextFormat,
    pub icon_centered: IDWriteTextFormat,
    tab: IDWriteTextFormat,
    pub body: IDWriteTextFormat,
    pub label: IDWriteTextFormat,
    pub tile_title: IDWriteTextFormat,
    pub tile_sub: IDWriteTextFormat,
    pub hero: IDWriteTextFormat,
    pub mini_label: IDWriteTextFormat,
    widths: [f32; 9],
}

pub fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

impl Fonts {
    pub fn new() -> Result<Self> {
        unsafe {
            let factory: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;

            let loader = factory.CreateInMemoryFontFileLoader()?;
            factory.RegisterFontFileLoader(&loader)?;
            let file = loader.CreateInMemoryFontFileReference(
                &factory,
                FREDOKA.as_ptr().cast(),
                FREDOKA.len() as u32,
                None,
            )?;
            let builder = factory.CreateFontSetBuilder()?;
            builder.AddFontFile(&file)?;
            let fredoka = factory.CreateFontCollectionFromFontSet(&builder.CreateFontSet()?)?;

            let format =
                |family: PCWSTR, custom: bool, weight, size| -> Result<IDWriteTextFormat> {
                    let collection = custom.then_some(&fredoka);
                    let format = factory.CreateTextFormat(
                        family,
                        collection.map(|c| &**c),
                        weight,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        size,
                        w!("en-us"),
                    )?;
                    format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                    format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                    Ok(format)
                };

            let tab = format(w!("Baloo 2"), true, DWRITE_FONT_WEIGHT_SEMI_BOLD, 11.0)?;
            let mut system = None;
            factory.GetSystemFontCollection(false, &mut system, false)?;
            let (mut index, mut found) = (0, Default::default());
            if let Some(system) = &system {
                system.FindFamilyName(w!("Segoe Fluent Icons"), &mut index, &mut found)?;
            }
            let icons = if found.as_bool() {
                w!("Segoe Fluent Icons")
            } else {
                w!("Segoe MDL2 Assets")
            };
            let body = format(w!("Baloo 2"), true, DWRITE_FONT_WEIGHT_NORMAL, 13.0)?;
            body.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;

            let icon_centered = format(icons, false, DWRITE_FONT_WEIGHT_NORMAL, 14.0)?;
            icon_centered.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;

            let tile_title = format(w!("Baloo 2"), true, DWRITE_FONT_WEIGHT_SEMI_BOLD, 11.5)?;
            let tile_sub = format(w!("Baloo 2"), true, DWRITE_FONT_WEIGHT_NORMAL, 9.5)?;

            let hero = format(w!("Baloo 2"), true, DWRITE_FONT_WEIGHT_BOLD, 26.0)?;
            let mini_label = format(w!("Baloo 2"), true, DWRITE_FONT_WEIGHT_MEDIUM, 9.5)?;
            mini_label.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;

            let mut widths = [0.0; 9];
            for (width, (label, _)) in widths.iter_mut().zip(TABS) {
                let layout = factory.CreateTextLayout(&utf16(label), &tab, 200.0, 26.0)?;
                let mut metrics = DWRITE_TEXT_METRICS::default();
                layout.GetMetrics(&mut metrics)?;
                *width = metrics.width;
            }

            let time = format(w!("Baloo 2"), true, DWRITE_FONT_WEIGHT_SEMI_BOLD, 14.5)?;
            let date = format(w!("Baloo 2"), true, DWRITE_FONT_WEIGHT_NORMAL, 10.5)?;
            let icon = format(icons, false, DWRITE_FONT_WEIGHT_NORMAL, ICON_W)?;
            let label = format(w!("Baloo 2"), true, DWRITE_FONT_WEIGHT_NORMAL, 13.0)?;

            Ok(Self {
                dwrite: factory,
                time,
                date,
                icon,
                icon_centered,
                label,
                tab,
                body,
                tile_title,
                tile_sub,
                hero,
                mini_label,
                widths,
            })
        }
    }
}

pub fn rgba(hex: u32, a: f32) -> D2D1_COLOR_F {
    let channel = |shift: u32| ((hex >> shift) & 0xff) as f32 / 255.0;
    D2D1_COLOR_F {
        r: channel(16),
        g: channel(8),
        b: channel(0),
        a,
    }
}

pub fn rounded(left: f32, top: f32, width: f32, height: f32, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left,
            top,
            right: left + width,
            bottom: top + height,
        },
        radiusX: radius,
        radiusY: radius,
    }
}

const SLOT: f32 = 38.0; // an icon-only tab
const EXTRA: f32 = 56.0; // room the active tab gets for its label
const DOCK: f32 = SLOT * TABS.len() as f32 + EXTRA;
// What the navbar shows, left to right (numbers are positions in TABS)
const ORDER: [usize; 9] = [0, 8, 1, 2, 3, 7, 6, 4, 5];

pub fn slot(tab: usize) -> usize {
    ORDER.iter().position(|&t| t == tab).unwrap_or(0)
}

// 1 = fully active, 0 = icon only. Always adds up to 1, so the dock never resizes
fn weight(i: usize, pill: f32) -> f32 {
    (1.0 - (pill - i as f32).abs()).max(0.0)
}

// left edge and width of one tab
fn tab_span(i: usize, panel_width: f32, pill: f32) -> (f32, f32) {
    let before: f32 = (0..i).map(|j| weight(j, pill)).sum();
    let left = (panel_width - DOCK) / 2.0 + SLOT * i as f32 + EXTRA * before;
    (left, SLOT + EXTRA * weight(i, pill))
}

pub fn gear_at(x: f32, y: f32, panel_width: f32) -> bool {
    x >= panel_width - PAD - 28.0 && y < 42.0
}

pub fn tab_at(x: f32, y: f32, panel_width: f32, pill: f32) -> Option<usize> {
    if !(PILL_TOP..PILL_TOP + PILL_H).contains(&y) {
        return None;
    }
    (0..ORDER.len())
        .find(|&i| {
            let (left, w) = tab_span(i, panel_width, pill);
            (left..left + w).contains(&x)
        })
        .map(|i| ORDER[i])
}

pub fn ms_to_next_minute() -> u32 {
    let now = unsafe { GetLocalTime() };
    60_050 - (u32::from(now.wSecond) * 1000 + u32::from(now.wMilliseconds))
}

fn clock() -> (String, String) {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let now = unsafe { GetLocalTime() };
    let time = if crate::prefs::read(|p| p.hour12) {
        let half = if now.wHour < 12 { "AM" } else { "PM" };
        format!("{}:{:02} {half}", (now.wHour + 11) % 12 + 1, now.wMinute)
    } else {
        format!("{:02}:{:02}", now.wHour, now.wMinute)
    };
    let date = format!(
        "{}, {} {}",
        DAYS[usize::from(now.wDayOfWeek)],
        now.wDay,
        MONTHS[usize::from(now.wMonth) - 1]
    );
    (time, date)
}

pub fn glass() -> bool {
    crate::prefs::read(|p| p.glass)
}

// A card: flat plum when solid, lilac tinted pane when glass
pub fn surface(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    [x, y, w, h]: [f32; 4],
    radius: f32,
    hot: bool,
    alpha: f32,
) {
    let shape = rounded(x, y, w, h, radius);
    unsafe {
        if glass() {
            brush.SetColor(&rgba(0xD8BBFF, if hot { 0.14 } else { 0.07 } * alpha));
            target.FillRoundedRectangle(&shape, brush);
            brush.SetColor(&rgba(0xFFFFFF, 0.08 * alpha));
            target.DrawRoundedRectangle(&shape, brush, 1.0, None);
        } else {
            brush.SetColor(&rgba(0x2B2635, if hot { 1.0 } else { 0.6 } * alpha));
            target.FillRoundedRectangle(&shape, brush);
        }
    }
}

pub fn panel(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    view: &View,
    width: f32,
    height: f32,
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
            D2D1_DRAW_TEXT_OPTIONS_NONE,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    };
    let fill = |shape: D2D1_ROUNDED_RECT, color: u32, opacity: f32| unsafe {
        brush.SetColor(&rgba(color, opacity * alpha));
        target.FillRoundedRectangle(&shape, brush);
    };

    let (time, date) = clock();
    text(&time, &fonts.time, 0xFFF6FA, [PAD, 6.0, 200.0, 25.0]);
    text(&date, &fonts.date, 0xB6AFC4, [PAD, 24.0, 200.0, 39.0]);

    // Circular gear button pill
    let gx = width - PAD - 26.0;
    surface(target, brush, [gx, 9.0, 26.0, 26.0], 13.0, !glass(), alpha);
    crate::fx::zone([gx, 9.0, 26.0, 26.0]).glow(target, brush, 13.0, alpha);
    text(
        "\u{E713}",
        &fonts.icon_centered,
        0xC7BFD6,
        [gx, 9.0, gx + 26.0, 35.0],
    );
    crate::header::draw(target, brush, fonts, width, alpha);
    // compact dock
    let start = (width - DOCK) / 2.0;
    fill(
        rounded(start - 3.0, PILL_TOP, DOCK + 6.0, PILL_H, 16.0),
        0x16131C,
        if glass() { 0.55 } else { 0.95 },
    );

    let glider = start + SLOT * view.pill;
    fill(
        rounded(glider, PILL_TOP + 3.0, SLOT + EXTRA, 26.0, 13.0),
        0xD8BBFF,
        0.96,
    );

    for (place, &i) in ORDER.iter().enumerate() {
        let (label, icon) = TABS[i];
        let open = weight(place, view.pill);
        let (left, tab_w) = tab_span(place, width, view.pill);
        let color = if open > 0.5 {
            0x1E1B24
        } else if view.hover == Some(i) {
            0xF3EEFF
        } else {
            0xA69EB8
        };
        let content = ICON_W + (GAP + fonts.widths[i]) * open;
        let x = left + (tab_w - content) / 2.0;
        let (top, bottom) = (PILL_TOP + 3.0, PILL_TOP + 29.0);
        crate::fx::zone([left, top, tab_w, 26.0]).glow(target, brush, 13.0, alpha);
        text(
            icon,
            &fonts.icon_centered,
            color,
            [x - 3.0, top, x + ICON_W + 3.0, bottom],
        );

        // the label fades in as the pill arrives
        if open > 0.01 {
            let from = x + ICON_W + GAP;
            unsafe {
                brush.SetColor(&rgba(color, open * alpha));
                target.DrawText(
                    &utf16(label),
                    &fonts.tab,
                    &D2D_RECT_F {
                        left: from,
                        top,
                        right: from + fonts.widths[i] + 4.0,
                        bottom,
                    },
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        }
        if i == 2 && view.tab != 2 && crate::notifs::state().unread {
            fill(rounded(x + ICON_W, top + 4.0, 6.0, 6.0, 3.0), 0x9DF3C4, 1.0);
        }
    }

    if view.tab != 2 {
        crate::notif_page::peek(target, brush, fonts, width, alpha);
    }

    if view.tab == 0 {
        crate::tools::draw(target, brush, fonts, width, alpha);
    } else if view.tab == 1 {
        crate::media_page::draw(target, brush, fonts, width, alpha);
    } else if view.tab == 2 {
        crate::notif_page::draw(target, brush, fonts, width, alpha);
    } else if view.tab == 3 {
        crate::shelf::draw(target, brush, fonts, width, alpha);
    } else if view.tab == 4 {
        crate::calendar::draw(target, brush, fonts, width, alpha);
    } else if view.tab == 5 {
        crate::weather::draw(target, brush, fonts, width, alpha);
    } else if view.tab == 8 {
        crate::controls::draw(target, brush, fonts, width, alpha);
    } else if view.tab == 7 {
        crate::todo::draw(target, brush, fonts, width, alpha);
    } else if view.tab == 6 {
        crate::screen_page::draw(target, brush, fonts, width, alpha);
    } else {
        let body = format!("{} is coming soon", TABS[view.tab].0);
        text(
            &body,
            &fonts.body,
            0xB6AFC4,
            [PAD, 87.0, width - PAD, height - 6.0],
        );
    }
}
