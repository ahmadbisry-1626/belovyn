use crate::{
    banners, clipboard, notifs, prefs, system,
    ui::{Fonts, rgba, rounded, utf16},
    update,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    time::Instant,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::*,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::WM_MOUSELEAVE, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*,
        },
    },
    core::{Result, w},
};
use windows_numerics::Matrix3x2;

pub const WM_SETTINGS: u32 = WM_APP + 22; // tells the island something changed
const WIDTH: f32 = 760.0;
const HEIGHT: f32 = 540.0;
const M: f32 = 24.0; // room around the window for the shadow
const SIDE: f32 = 188.0;
const CARD_X: f32 = 212.0;
const CARD_W: f32 = 524.0;
const RIGHT: f32 = CARD_X + CARD_W - 16.0;
const TOP: f32 = 72.0;
const ROW: f32 = 58.0;
const SEGMENT: f32 = 68.0;
const CLOSE: [f32; 4] = [WIDTH - 44.0, 14.0, 30.0, 30.0];
const MINIMIZE: [f32; 4] = [WIDTH - 78.0, 14.0, 30.0, 30.0];
const ANIM: usize = 1; // timer id
const REPO: &str = "https://github.com/ahmadbisry-1626/belovyn";

const BG: u32 = 0x1E1B24;
const RAIL: u32 = 0x17141D;
const SURFACE: u32 = 0x2B2635;
const INK: u32 = 0xFFF6FA;
const MUTED: u32 = 0x9A93A8;
const ACCENT: u32 = 0xD4BBFF;
const DANGER: u32 = 0xF0708F;

const PAGES: [(&str, &str); 6] = [
    ("General", "\u{E713}"),
    ("Island", "\u{E7F4}"),
    ("Eyes", "\u{E7B3}"),
    ("Alerts", "\u{EA8F}"),
    ("Privacy", "\u{E72E}"),
    ("About", "\u{E946}"),
];

enum Control {
    Toggle(bool),
    Choice(Vec<String>, usize),
    Button(&'static str, bool), // label, destructive
    Label(&'static str),
}

struct Item {
    title: String,
    hint: String,
    control: Control,
    act: Box<dyn Fn(usize)>,
}

type Section = (&'static str, Vec<Item>);

struct Painter {
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    fonts: Fonts,
    dc: HDC,
}

thread_local! {
    static OWNER: Cell<isize> = const { Cell::new(0) };
    static WINDOW: Cell<isize> = const { Cell::new(0) };
    static SCALE: Cell<f32> = const { Cell::new(1.0) };
    static PAGE: Cell<usize> = const { Cell::new(0) };
    static SCROLL: Cell<f32> = const { Cell::new(0.0) }; // where it's heading
    static SHOWN: Cell<f32> = const { Cell::new(0.0) }; // where it is now
    static MOUSE: Cell<(f32, f32)> = const { Cell::new((-1.0, -1.0)) };
    static ARMED: Cell<Option<Instant>> = const { Cell::new(None) };
    static HAND: Cell<bool> = const { Cell::new(false) };
    static VALUES: RefCell<HashMap<usize, f32>> = RefCell::default();
    static TIME: Cell<Option<Instant>> = const { Cell::new(None) };
    static STEP: Cell<f32> = const { Cell::new(1.0) };
    static BUSY: Cell<bool> = const { Cell::new(false) };
    static PAINTER: RefCell<Option<Painter>> = const { RefCell::new(None) };
}

pub fn start(owner: HWND) {
    OWNER.set(owner.0 as isize);
}

fn owner() -> HWND {
    HWND(OWNER.get() as *mut _)
}

fn item(
    title: impl Into<String>,
    hint: impl Into<String>,
    control: Control,
    act: impl Fn(usize) + 'static,
) -> Item {
    Item {
        title: title.into(),
        hint: hint.into(),
        control,
        act: Box::new(act),
    }
}

fn toggle(title: &str, hint: &str, on: bool, act: impl Fn(bool) + 'static) -> Item {
    item(title, hint, Control::Toggle(on), move |i| act(i == 1))
}

fn choice(
    title: &str,
    hint: &str,
    options: &[&str],
    selected: usize,
    act: impl Fn(usize) + 'static,
) -> Item {
    let options = options.iter().map(|s| s.to_string()).collect();
    item(title, hint, Control::Choice(options, selected), act)
}

fn open_path(path: &str) {
    let _ = std::process::Command::new("explorer").arg(path).spawn();
}

fn update_item() -> Item {
    use update::Status;
    let (hint, control) = match update::status() {
        Status::Idle => (
            "See if there's a new version".into(),
            Control::Button("Check", false),
        ),
        Status::Checking => (
            "Looking for a new version".into(),
            Control::Label("Checking…"),
        ),
        Status::Current => ("You're up to date".into(), Control::Button("Check", false)),
        Status::Available { version, .. } => (
            format!("Version {version} is available"),
            Control::Button("Update", false),
        ),
        Status::Downloading => (
            "Belovyn will restart when it's done".into(),
            Control::Label("Downloading…"),
        ),
        Status::Failed => (
            "Couldn't reach GitHub".to_string(),
            Control::Button("Retry", false),
        ),
    };
    item("Updates", hint, control, |_| match update::status() {
        Status::Available { .. } => update::install(),
        _ => update::check(),
    })
}

// Everything on one page: what's shown, what's picked and what a click does
fn sections(page: usize) -> Vec<Section> {
    const HOVER: [u32; 3] = [0, 150, 400];
    const OFFSET: [u32; 3] = [0, 10, 24];
    const ALERT: [u32; 3] = [3, 5, 8];
    let at = |values: [u32; 3], value| values.iter().position(|&v| v == value).unwrap_or(9);

    match page {
        0 => {
            let (hour12, sunday) = prefs::read(|p| (p.hour12, p.sunday_first));
            vec![
                (
                    "Startup",
                    vec![toggle(
                        "Launch at startup",
                        "Open Belovyn when you sign in",
                        system::autostart(),
                        system::set_autostart,
                    )],
                ),
                (
                    "Date and time",
                    vec![
                        choice(
                            "Time format",
                            "Used across the island",
                            &["24h", "12h"],
                            hour12.into(),
                            |i| prefs::update(|p| p.hour12 = i == 1),
                        ),
                        choice(
                            "Week starts on",
                            "For the calendar",
                            &["Mon", "Sun"],
                            sunday.into(),
                            |i| prefs::update(|p| p.sunday_first = i == 1),
                        ),
                    ],
                ),
                (
                    "Shortcut",
                    vec![item(
                        "Show or hide Belovyn",
                        "Works from any app",
                        Control::Label("Ctrl + Alt + B"),
                        |_| {},
                    )],
                ),
            ]
        }
        1 => {
            let (full, hover, offset, lyrics, animations, screen) = prefs::read(|p| {
                (
                    p.fullscreen_hide,
                    p.hover_ms,
                    p.top_offset,
                    p.lyrics,
                    p.animations,
                    p.screen,
                )
            });
            let mut list = vec![
                toggle(
                    "Hide in fullscreen",
                    "Stays out of games and videos",
                    full,
                    |on| prefs::update(|p| p.fullscreen_hide = on),
                ),
                choice(
                    "Hover delay",
                    "Before the island opens",
                    &["Instant", "Normal", "Slow"],
                    at(HOVER, hover),
                    |i| prefs::update(|p| p.hover_ms = HOVER[i]),
                ),
                choice(
                    "Top offset",
                    "Distance from the screen edge",
                    &["Flush", "Normal", "Low"],
                    at(OFFSET, offset),
                    |i| prefs::update(|p| p.top_offset = OFFSET[i]),
                ),
                toggle(
                    "Lyrics in the notch",
                    "Follow along while music plays",
                    lyrics,
                    |on| prefs::update(|p| p.lyrics = on),
                ),
                toggle(
                    "Animations",
                    "Smooth motion and transitions",
                    animations,
                    |on| prefs::update(|p| p.animations = on),
                ),
            ];
            list.push(toggle(
                "Glass panel",
                "See-through island when open",
                prefs::read(|p| p.glass),
                |on| prefs::update(|p| p.glass = on),
            ));
            let screens = system::monitors().len();
            if screens > 1 {
                let mut options = vec!["Primary".to_string()];
                options.extend((1..=screens.min(3)).map(|n| n.to_string()));
                list.push(item(
                    "Screen",
                    "Where the island lives",
                    Control::Choice(options, screen as usize),
                    |i| prefs::update(|p| p.screen = i as u32),
                ));
            }
            vec![("Behavior", list)]
        }
        2 => {
            let (eyes, glow, antics) = prefs::read(|p| (p.eyes, p.glow, p.antics));
            vec![(
                "Personality",
                vec![
                    choice(
                        "Style",
                        "How expressive the eyes are",
                        &["Lively", "Calm", "Still"],
                        eyes as usize,
                        |i| prefs::update(|p| p.eyes = i as u32),
                    ),
                    toggle("Glow", "A soft halo around the eyes", glow, |on| {
                        prefs::update(|p| p.glow = on)
                    }),
                    toggle(
                        "Idle expressions",
                        "Little acts while you're away",
                        antics,
                        |on| prefs::update(|p| p.antics = on),
                    ),
                ],
            )]
        }
        3 => {
            let (hide, privacy, secs, muted) =
                prefs::read(|p| (p.hide_popups, p.privacy, p.alert_secs, p.muted.clone()));
            let mut apps: Vec<Item> = muted
                .into_iter()
                .map(|id| {
                    let name = notifs::app_name(&id);
                    item(name, "Muted", Control::Button("Unmute", false), move |_| {
                        prefs::update(|p| p.muted.retain(|m| *m != id))
                    })
                })
                .collect();
            if apps.is_empty() {
                apps.push(item(
                    "No muted apps",
                    "Apps you mute show up here",
                    Control::Label(""),
                    |_| {},
                ));
            }
            vec![
                (
                    "Notifications",
                    vec![
                        toggle(
                            "Hide Windows popups",
                            "Belovyn shows them instead",
                            hide,
                            |on| {
                                prefs::update(|p| p.hide_popups = on);
                                banners::apply();
                            },
                        ),
                        toggle(
                            "Hide message text",
                            "Show only the app name",
                            privacy,
                            |on| prefs::update(|p| p.privacy = on),
                        ),
                        choice(
                            "Alert duration",
                            "Time spent in the notch",
                            &["3s", "5s", "8s"],
                            at(ALERT, secs),
                            |i| prefs::update(|p| p.alert_secs = ALERT[i]),
                        ),
                    ],
                ),
                ("Muted apps", apps),
            ]
        }
        4 => {
            let on = prefs::read(|p| p.clipboard_on);
            let armed = ARMED.get().is_some_and(|t| t.elapsed().as_secs() < 3);
            vec![(
                "Clipboard",
                vec![
                    toggle(
                        "Keep clipboard history",
                        "Saved only on this PC",
                        on,
                        |on| prefs::update(|p| p.clipboard_on = on),
                    ),
                    item(
                        "Clear history",
                        format!("{} items saved", clipboard::count()),
                        Control::Button(if armed { "Confirm" } else { "Clear" }, true),
                        move |_| {
                            if armed {
                                clipboard::clear_all();
                                ARMED.set(None);
                            } else {
                                ARMED.set(Some(Instant::now()));
                            }
                        },
                    ),
                ],
            )]
        }
        _ => vec![(
            "Belovyn",
            vec![
                item(
                    "Version",
                    "A dynamic island for Windows",
                    Control::Label(env!("CARGO_PKG_VERSION")),
                    |_| {},
                ),
                update_item(),
                item(
                    "Source code",
                    "Report bugs and follow updates",
                    Control::Button("GitHub", false),
                    |_| open_path(REPO),
                ),
                item(
                    "Your data",
                    "Notes, clipboard and more",
                    Control::Button("Open", false),
                    |_| {
                        if let Some(root) = std::env::var_os("APPDATA") {
                            let folder = std::path::PathBuf::from(root).join("Belovyn");
                            open_path(&folder.to_string_lossy());
                        }
                    },
                ),
            ],
        )],
    }
}

// Eases a value toward its goal. A new key starts at the goal
fn anim(key: usize, goal: f32) -> f32 {
    VALUES.with_borrow_mut(|values| {
        let value = values.entry(key).or_insert(goal);
        *value += (goal - *value) * STEP.get();
        if (goal - *value).abs() < 0.005 {
            *value = goal;
        } else {
            BUSY.set(true);
        }
        *value
    })
}

// (title y, card y) of every section, so drawing and clicking agree
fn positions(sections: &[Section]) -> Vec<(f32, f32)> {
    let mut y = TOP - SHOWN.get();
    sections
        .iter()
        .map(|(_, items)| {
            let at = (y, y + 28.0);
            y += 28.0 + ROW * items.len() as f32 + 18.0;
            at
        })
        .collect()
}

fn max_scroll(sections: &[Section]) -> f32 {
    let content: f32 = sections
        .iter()
        .map(|(_, items)| 46.0 + ROW * items.len() as f32)
        .sum();
    (TOP + content - HEIGHT).max(0.0)
}

fn control_rect(control: &Control, y: f32) -> [f32; 4] {
    let (w, h) = match control {
        Control::Toggle(_) => (42.0, 24.0),
        Control::Choice(options, _) => (SEGMENT * options.len() as f32 + 6.0, 32.0),
        Control::Button(..) => (88.0, 32.0),
        Control::Label(_) => (120.0, 32.0),
    };
    [RIGHT - w, y + (ROW - h) / 2.0, w, h]
}

fn nav_rect(i: usize) -> [f32; 4] {
    // the last one is Quit, at the bottom
    let y = if i == PAGES.len() {
        HEIGHT - 52.0
    } else {
        TOP + 42.0 * i as f32
    };
    [12.0, y, SIDE - 24.0, 38.0]
}

fn inside([x, y, w, h]: [f32; 4], (px, py): (f32, f32)) -> bool {
    (x..x + w).contains(&px) && (y..y + h).contains(&py)
}

fn has_update() -> bool {
    matches!(update::status(), update::Status::Available { .. })
}

fn draw(p: &Painter) {
    let (target, brush, fonts) = (&p.target, &p.brush, &p.fonts);
    let fade = Cell::new(1.0);
    let fill = |[x, y, w, h]: [f32; 4], radius: f32, color: u32, a: f32| unsafe {
        brush.SetColor(&rgba(color, a * fade.get()));
        target.FillRoundedRectangle(&rounded(x, y, w, h, radius), brush);
    };
    let text = |s: &str, format: &IDWriteTextFormat, color: u32, [x, y, w, h]: [f32; 4]| unsafe {
        brush.SetColor(&rgba(color, fade.get()));
        let area = D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        let clip = D2D1_DRAW_TEXT_OPTIONS_CLIP;
        target.DrawText(
            &utf16(s),
            format,
            &area,
            brush,
            clip,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    };
    let mouse = MOUSE.get();
    let page = PAGE.get();
    let hand = Cell::new(false);
    let over = |rect: [f32; 4]| {
        let hit = inside(rect, mouse);
        if hit {
            hand.set(true);
        }
        hit
    };

    // shadow, window and sidebar
    for i in 0..9 {
        let e = i as f32 * 2.0;
        fill(
            [-e, 6.0 - e, WIDTH + e * 2.0, HEIGHT + e * 2.0],
            20.0 + e,
            0x000000,
            0.035,
        );
    }
    fill([0.0, 0.0, WIDTH, HEIGHT], 20.0, RAIL, 1.0);
    fill([SIDE, 0.0, WIDTH - SIDE, HEIGHT], 20.0, BG, 1.0);
    fill([SIDE, 0.0, 24.0, HEIGHT], 0.0, BG, 1.0); // keep the middle edge straight
    unsafe {
        brush.SetColor(&rgba(ACCENT, 0.16));
        let edge = rounded(0.5, 0.5, WIDTH - 1.0, HEIGHT - 1.0, 20.0);
        target.DrawRoundedRectangle(&edge, brush, 1.0, None);
    }

    // logo: Belovyn's eyes
    fill([22.0, 20.0, 30.0, 30.0], 10.0, ACCENT, 1.0);
    fill([28.8, 28.2, 6.1, 13.1], 3.05, BG, 1.0); // open eye
    for i in 0..=24 {
        // wink: a ^ curve made of dots
        let t = i as f32 / 24.0;
        let x = 38.8 + 7.2 * t;
        let y = 36.5 - 11.6 * t * (1.0 - t);
        fill([x - 1.75, y - 1.75, 3.5, 3.5], 1.75, BG, 1.0);
    }
    text("Belovyn", &fonts.time, INK, [62.0, 20.0, 110.0, 30.0]);

    // sidebar: the pill glides to the current page
    let pill = anim(2, nav_rect(page)[1]);
    fill([12.0, pill, SIDE - 24.0, 38.0], 12.0, ACCENT, 0.16);
    let new_version = has_update();
    for i in 0..=PAGES.len() {
        let rect = nav_rect(i);
        let [x, y, w, h] = rect;
        let (label, glyph) = *PAGES.get(i).unwrap_or(&("Quit", "\u{E7E8}"));
        let hover = anim(100 + i, over(rect).into());
        let tint = if i == PAGES.len() { DANGER } else { 0xFFFFFF };
        if i != page {
            fill(rect, 12.0, tint, 0.07 * hover);
        }
        let color = if i == page { ACCENT } else { MUTED };
        let nudge = 2.0 * hover;
        text(glyph, &fonts.icon, color, [x + 14.0 + nudge, y, 18.0, h]);
        let ink = if i == page || hover > 0.5 { INK } else { MUTED };
        text(label, &fonts.label, ink, [x + 42.0 + nudge, y, w - 44.0, h]);
        if label == "About" && new_version {
            fill(
                [x + w - 20.0, y + h / 2.0 - 4.0, 8.0, 8.0],
                4.0,
                ACCENT,
                1.0,
            );
        }
    }

    // window buttons
    for (i, (rect, glyph, tint)) in [
        (MINIMIZE, "\u{E921}", 0xFFFFFF),
        (CLOSE, "\u{E8BB}", DANGER),
    ]
    .into_iter()
    .enumerate()
    {
        let hover = anim(200 + i, over(rect).into());
        fill(rect, 15.0, tint, 0.04 + 0.2 * hover);
        text(
            glyph,
            &fonts.icon_centered,
            if hover > 0.5 { INK } else { MUTED },
            rect,
        );
    }

    text(PAGES[page].0, &fonts.hero, INK, [CARD_X, 14.0, 300.0, 42.0]);

    let list = sections(page);
    SHOWN.set(anim(1, SCROLL.get().min(max_scroll(&list))));
    let enter = anim(3, 1.0);
    let slide = (1.0 - enter) * 10.0;
    unsafe {
        let clip = D2D_RECT_F {
            left: SIDE,
            top: TOP - 8.0,
            right: WIDTH,
            bottom: HEIGHT - 8.0,
        };
        target.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
    }
    fade.set(enter);

    let mut n = 0;
    for ((name, items), (title_y, card_y)) in list.iter().zip(positions(&list)) {
        let card_y = card_y + slide;
        text(
            name,
            &fonts.tile_title,
            MUTED,
            [CARD_X + 6.0, title_y + slide, CARD_W, 22.0],
        );
        fill(
            [CARD_X, card_y, CARD_W, ROW * items.len() as f32],
            18.0,
            SURFACE,
            0.6,
        );

        for (i, row) in items.iter().enumerate() {
            let y = card_y + ROW * i as f32;
            let area = [CARD_X, y, CARD_W, ROW];
            let visible = mouse.1 > TOP - 8.0 && inside(area, mouse);
            let hover = anim(1000 + n, visible.into());
            fill(
                [CARD_X + 4.0, y + 4.0, CARD_W - 8.0, ROW - 8.0],
                14.0,
                0xFFFFFF,
                0.055 * hover,
            );
            if i > 0 {
                fill([CARD_X + 18.0, y, CARD_W - 36.0, 1.0], 0.0, 0xFFFFFF, 0.05);
            }
            let highlight = new_version && row.title == "Updates";
            if highlight {
                let tint = [CARD_X + 4.0, y + 4.0, CARD_W - 8.0, ROW - 8.0];
                fill(tint, 14.0, ACCENT, 0.1);
            }
            text(
                &row.title,
                &fonts.label,
                INK,
                [CARD_X + 18.0, y + 10.0, 270.0, 20.0],
            );
            text(
                &row.hint,
                &fonts.date,
                if highlight { ACCENT } else { MUTED },
                [CARD_X + 18.0, y + 31.0, 270.0, 16.0],
            );

            let rect = control_rect(&row.control, y);
            let [x, cy, w, h] = rect;
            match &row.control {
                Control::Toggle(on) => {
                    if visible {
                        hand.set(true);
                    }
                    let t = anim(2000 + n, (*on).into());
                    fill(rect, h / 2.0, 0xFFFFFF, 0.14 + 0.06 * hover);
                    fill(rect, h / 2.0, ACCENT, t);
                    let knob = [x + 3.0 + 18.0 * t, cy + 3.0, 18.0, 18.0];
                    fill(knob, 9.0, if t > 0.5 { BG } else { INK }, 1.0);
                }
                Control::Choice(options, selected) => {
                    fill(rect, 16.0, RAIL, 1.0);
                    let at = anim(3000 + n, *selected as f32);
                    if *selected < options.len() {
                        fill(
                            [x + 3.0 + SEGMENT * at, cy + 3.0, SEGMENT, h - 6.0],
                            13.0,
                            ACCENT,
                            0.22,
                        );
                    }
                    for (k, option) in options.iter().enumerate() {
                        let segment = [x + 3.0 + SEGMENT * k as f32, cy + 3.0, SEGMENT, h - 6.0];
                        let hot = visible && over(segment);
                        let color = if k == *selected {
                            ACCENT
                        } else if hot {
                            INK
                        } else {
                            MUTED
                        };
                        text(option, &fonts.body, color, segment);
                    }
                }
                Control::Button(label, danger) => {
                    let hot = anim(4000 + n, (visible && over(rect)).into());
                    let (base, ink) = if *danger {
                        (DANGER, DANGER)
                    } else {
                        (0xFFFFFF, INK)
                    };
                    let grow = hot * 1.5;
                    let big = [x - grow, cy - grow, w + grow * 2.0, h + grow * 2.0];
                    if highlight {
                        fill(big, big[3] / 2.0, ACCENT, 0.85 + 0.15 * hot);
                        text(label, &fonts.body, BG, rect);
                    } else {
                        fill(big, big[3] / 2.0, base, 0.1 + 0.14 * hot);
                        text(label, &fonts.body, ink, rect);
                    }
                }
                Control::Label(label) => {
                    if !label.is_empty() {
                        fill(rect, h / 2.0, RAIL, 1.0);
                        text(label, &fonts.body, MUTED, [x, cy, w, h]);
                    }
                }
            }
            n += 1;
        }
    }
    unsafe { target.PopAxisAlignedClip() };
    fade.set(1.0);

    let max = max_scroll(&list);
    if max > 0.0 {
        let track = HEIGHT - TOP - 16.0;
        let thumb = track * track / (track + max);
        let y = TOP + (track - thumb) * SHOWN.get() / max;
        fill([WIDTH - 12.0, y, 4.0, thumb], 2.0, ACCENT, 0.4);
    }
    HAND.set(hand.get());
}

fn render(hwnd: HWND) {
    let scale = SCALE.get();
    let size = SIZE {
        cx: ((WIDTH + M * 2.0) * scale).round() as i32,
        cy: ((HEIGHT + M * 2.0) * scale).round() as i32,
    };
    let dt = TIME
        .replace(Some(Instant::now()))
        .map_or(0.016, |t| t.elapsed().as_secs_f32().min(0.033));
    let smooth = prefs::read(|p| p.animations);
    STEP.set(if smooth {
        1.0 - (-dt * 18.0).exp()
    } else {
        1.0
    });
    BUSY.set(false);

    PAINTER.with_borrow(|painter| {
        let Some(p) = painter else { return };
        unsafe {
            let area = RECT {
                left: 0,
                top: 0,
                right: size.cx,
                bottom: size.cy,
            };
            if p.target.BindDC(p.dc, &area).is_err() {
                return;
            }
            p.target.SetDpi(96.0 * scale, 96.0 * scale);
            p.target.BeginDraw();
            p.target.Clear(Some(&rgba(0x000000, 0.0)));
            p.target
                .SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            p.target.SetTransform(&Matrix3x2 {
                M11: 1.0,
                M12: 0.0,
                M21: 0.0,
                M22: 1.0,
                M31: M,
                M32: M,
            });
            draw(p);
            if p.target.EndDraw(None, None).is_err() {
                return;
            }
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
                ..Default::default()
            };
            let _ = UpdateLayeredWindow(
                hwnd,
                None,
                None,
                Some(&size),
                Some(p.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    });

    unsafe {
        if BUSY.get() {
            SetTimer(Some(hwnd), ANIM, 15, None);
        } else {
            let _ = KillTimer(Some(hwnd), ANIM);
        }
    }
}

// forget row animations, so a new page doesn't inherit them
fn reset_rows() {
    VALUES.with_borrow_mut(|v| v.retain(|&k, _| k < 1000));
}

fn click(hwnd: HWND, at: (f32, f32)) {
    if inside(CLOSE, at) {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        return;
    }
    if inside(MINIMIZE, at) {
        unsafe {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
        }
        return;
    }
    if let Some(i) = (0..=PAGES.len()).find(|&i| inside(nav_rect(i), at)) {
        if i == PAGES.len() {
            unsafe {
                let _ = PostMessageW(Some(owner()), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        } else if i != PAGE.get() {
            PAGE.set(i);
            SCROLL.set(0.0);
            SHOWN.set(0.0);
            ARMED.set(None);
            reset_rows();
            VALUES.with_borrow_mut(|v| {
                v.insert(1, 0.0);
                v.insert(3, 0.0);
            });
            render(hwnd);
        }
        return;
    }
    if at.0 < SIDE || at.1 < TOP - 8.0 {
        return;
    }
    let list = sections(PAGE.get());
    for ((_, items), (_, card_y)) in list.iter().zip(positions(&list)) {
        for (i, row) in items.iter().enumerate() {
            let y = card_y + ROW * i as f32;
            let rect = control_rect(&row.control, y);
            let value = match &row.control {
                // the whole row flips a switch
                Control::Toggle(on) if inside([CARD_X, y, CARD_W, ROW], at) => usize::from(!on),
                Control::Choice(options, _) if inside(rect, at) => {
                    (((at.0 - rect[0] - 3.0) / SEGMENT) as usize).min(options.len() - 1)
                }
                Control::Button(..) if inside(rect, at) => 0,
                _ => continue,
            };
            (row.act)(value);
            unsafe {
                let _ = PostMessageW(Some(owner()), WM_SETTINGS, WPARAM(0), LPARAM(0));
            }
            render(hwnd);
            return;
        }
    }
}

// window pixels to our own coordinates
fn point(x: i32, y: i32) -> (f32, f32) {
    let scale = SCALE.get();
    (x as f32 / scale - M, y as f32 / scale - M)
}

fn client_point(lp: LPARAM) -> (f32, f32) {
    point(i32::from(lp.0 as i16), i32::from((lp.0 >> 16) as i16))
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        // the header drags the window
        WM_NCHITTEST => {
            let mut area = RECT::default();
            unsafe {
                let _ = GetWindowRect(hwnd, &mut area);
            }
            let at = point(
                i32::from(lp.0 as i16) - area.left,
                i32::from((lp.0 >> 16) as i16) - area.top,
            );
            let header = at.1 < TOP - 12.0 && !inside(CLOSE, at) && !inside(MINIMIZE, at);
            let code = if header { HTCAPTION } else { HTCLIENT };
            return LRESULT(code as isize);
        }
        WM_SETCURSOR if (lp.0 & 0xffff) as u32 == HTCLIENT => {
            let shape = if HAND.get() { IDC_HAND } else { IDC_ARROW };
            unsafe {
                if let Ok(cursor) = LoadCursorW(None, shape) {
                    SetCursor(Some(cursor));
                }
            }
            return LRESULT(1);
        }
        WM_LBUTTONUP => click(hwnd, client_point(lp)),
        WM_MOUSEMOVE => {
            MOUSE.set(client_point(lp));
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut track);
            }
            render(hwnd);
        }
        WM_MOUSELEAVE => {
            MOUSE.set((-1.0, -1.0));
            render(hwnd);
        }
        WM_MOUSEWHEEL => {
            let step = if ((wp.0 >> 16) as i16) < 0 {
                60.0
            } else {
                -60.0
            };
            let max = max_scroll(&sections(PAGE.get()));
            SCROLL.set((SCROLL.get() + step).clamp(0.0, max));
            render(hwnd);
        }
        WM_TIMER if wp.0 == ANIM => render(hwnd),
        update::WM_UPDATE => render(hwnd),
        WM_KEYDOWN if wp.0 == usize::from(VK_ESCAPE.0) => unsafe {
            let _ = DestroyWindow(hwnd);
        },
        WM_DESTROY => WINDOW.set(0),
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

fn painter(scale: f32) -> Result<Painter> {
    unsafe {
        thread_local! {
            static D2D: std::cell::OnceCell<Option<ID2D1Factory>> = const { std::cell::OnceCell::new() };
        }
        let factory = D2D
            .with(|c| {
                c.get_or_init(|| D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok())
                    .clone()
            })
            .ok_or_else(windows::core::Error::from_win32)?;
        let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            ..Default::default()
        })?;
        let brush = target.CreateSolidColorBrush(&rgba(BG, 1.0), None)?;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: ((WIDTH + M * 2.0) * scale).ceil() as i32,
                biHeight: -(((HEIGHT + M * 2.0) * scale).ceil() as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let dc = CreateCompatibleDC(None);
        SelectObject(dc, bitmap.into());
        Ok(Painter {
            target,
            brush,
            fonts: Fonts::new()?,
            dc,
        })
    }
}

fn create() -> Result<()> {
    unsafe {
        let mut work = RECT::default();
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&raw mut work).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )?;
        if PAINTER.with_borrow(|p| p.is_none()) {
            // shrink a little if it wouldn't fit the screen
            let room = (work.bottom - work.top) as f32 / (HEIGHT + M * 2.0);
            let scale = (GetDpiForSystem() as f32 / 96.0).min(room);
            SCALE.set(scale);
            let made = painter(scale)?;
            PAINTER.set(Some(made));
        }
        let scale = SCALE.get();
        let w = ((WIDTH + M * 2.0) * scale).round() as i32;
        let h = ((HEIGHT + M * 2.0) * scale).round() as i32;

        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: crate::tray::app_icon(),
            lpszClassName: w!("BelovynSettings"),
            ..Default::default()
        };
        RegisterClassW(&class); // fails harmlessly the second time
        let window = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_APPWINDOW,
            class.lpszClassName,
            w!("Belovyn Settings"),
            WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX,
            (work.left + work.right - w) / 2,
            (work.top + work.bottom - h) / 2,
            w,
            h,
            None,
            None,
            Some(instance),
            None,
        )?;
        WINDOW.set(window.0 as isize);
    }
    Ok(())
}

pub fn close() {
    let window = WINDOW.get();
    if window != 0 {
        unsafe {
            let _ = DestroyWindow(HWND(window as *mut _));
        }
    }
}

// Opens the page, or brings it to the front if it's already open
pub fn open() {
    if WINDOW.get() == 0 {
        SCROLL.set(0.0);
        SHOWN.set(0.0);
        ARMED.set(None);
        MOUSE.set((-1.0, -1.0));
        VALUES.with_borrow_mut(|v| {
            v.clear();
            v.insert(3, 0.0); // fade in
        });
        if let Err(e) = create() {
            eprintln!("settings failed: {e}");
            return;
        }
    }
    if matches!(
        update::status(),
        update::Status::Idle | update::Status::Current | update::Status::Failed
    ) {
        update::check();
    }
    let window = HWND(WINDOW.get() as *mut _);
    render(window);
    unsafe {
        let _ = ShowWindow(window, SW_RESTORE);
        let _ = SetForegroundWindow(window);
    }
}
