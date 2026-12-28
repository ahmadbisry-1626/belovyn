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

static FREDOKA: &[u8] = include_bytes!("../assets/Fredoka.ttf");

// label, icon glyph from Segoe MDL2 Assets
const TABS: [(&str, &str); 6] = [
    ("Tools", "\u{E90F}"),
    ("Media", "\u{E8D6}"),
    ("Alerts", "\u{EA8F}"),
    ("Shelf", "\u{E81E}"),
    ("Calendar", "\u{E787}"),
    ("Weather", "\u{E706}"),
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
    pub tab: usize,
    pub hover: Option<usize>,
}

pub struct Fonts {
    pub time: IDWriteTextFormat, // in struct Fonts
    pub date: IDWriteTextFormat, // in struct Fonts
    pub icon: IDWriteTextFormat, // in struct Fonts
    tab: IDWriteTextFormat,
    pub body: IDWriteTextFormat,
    pub label: IDWriteTextFormat,
    widths: [f32; 6], // tab label widths, measured once
}

pub fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

impl Fonts {
    pub fn new() -> Result<Self> {
        unsafe {
            let factory: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;

            // load Fredoka from inside the exe, nothing to install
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

            let tab = format(w!("Fredoka"), true, DWRITE_FONT_WEIGHT_MEDIUM, 11.0)?;
            let body = format(w!("Fredoka"), true, DWRITE_FONT_WEIGHT_NORMAL, 13.0)?;
            body.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;

            let mut widths = [0.0; 6];
            for (width, (label, _)) in widths.iter_mut().zip(TABS) {
                let layout = factory.CreateTextLayout(&utf16(label), &tab, 200.0, 26.0)?;
                let mut metrics = DWRITE_TEXT_METRICS::default();
                layout.GetMetrics(&mut metrics)?;
                *width = metrics.width;
            }

            Ok(Self {
                time: format(w!("Fredoka"), true, DWRITE_FONT_WEIGHT_SEMI_BOLD, 14.0)?,
                date: format(w!("Fredoka"), true, DWRITE_FONT_WEIGHT_NORMAL, 10.5)?,
                icon: format(
                    w!("Segoe MDL2 Assets"),
                    false,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    ICON_W,
                )?,
                label: format(w!("Fredoka"), true, DWRITE_FONT_WEIGHT_NORMAL, 13.0)?,
                tab,
                body,
                widths,
            })
        }
    }
}

// 0xRRGGBB plus alpha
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

fn tab_width(panel_width: f32) -> f32 {
    (panel_width - PAD * 2.0 - 6.0) / TABS.len() as f32
}

pub fn gear_at(x: f32, y: f32, panel_width: f32) -> bool {
    x >= panel_width - PAD - 24.0 && y < 40.0
}

pub fn tab_at(x: f32, y: f32, panel_width: f32) -> Option<usize> {
    let offset = x - PAD - 3.0;
    if offset < 0.0 || !(PILL_TOP..PILL_TOP + PILL_H).contains(&y) {
        return None;
    }
    let index = (offset / tab_width(panel_width)) as usize;
    (index < TABS.len()).then_some(index)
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

// Everything that only shows when expanded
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
    text(&time, &fonts.time, 0xffffff, [PAD, 6.0, 200.0, 25.0]);
    text(&date, &fonts.date, 0x888888, [PAD, 24.0, 200.0, 39.0]);

    // gear: opens the settings window
    text(
        "\u{E713}",
        &fonts.icon,
        0x888888,
        [width - PAD - 14.0, 10.0, width - PAD, 34.0],
    );
    let tab_w = tab_width(width);
    fill(
        rounded(PAD, PILL_TOP, width - PAD * 2.0, PILL_H, 11.0),
        0xffffff,
        0.05,
    );
    let glider = PAD + 3.0 + tab_w * view.pill;
    fill(
        rounded(glider, PILL_TOP + 3.0, tab_w, 26.0, 8.0),
        0x8bdfff,
        0.12,
    );

    for (i, (label, icon)) in TABS.iter().enumerate() {
        let color = if i == view.tab {
            0x8bdfff
        } else if view.hover == Some(i) {
            0xdddddd
        } else {
            0x777777
        };
        let content = ICON_W + GAP + fonts.widths[i];
        let x = PAD + 3.0 + tab_w * i as f32 + (tab_w - content) / 2.0;
        let (top, bottom) = (PILL_TOP + 3.0, PILL_TOP + 29.0);
        text(icon, &fonts.icon, color, [x, top, x + ICON_W + 2.0, bottom]);
        text(
            label,
            &fonts.tab,
            color,
            [x + ICON_W + GAP, top, x + content + 4.0, bottom],
        );
        // green dot on Alerts until you open it
        if i == 2 && view.tab != 2 && crate::notifs::state().unread {
            fill(
                rounded(x + content + 4.0, top + 6.0, 5.0, 5.0, 2.5),
                0x6ee7a0,
                1.0,
            );
        }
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
    } else {
        let body = format!("{} is coming soon", TABS[view.tab].0);
        text(
            &body,
            &fonts.body,
            0xaaaaaa,
            [PAD, 87.0, width - PAD, height - 6.0],
        );
    }
}
