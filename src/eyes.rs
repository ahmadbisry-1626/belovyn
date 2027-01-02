use crate::{controls, fx, media, notifs, prefs, system, ui::rgba};
use std::{cell::Cell, f32::consts::PI, time::Instant};
use windows::Win32::{
    Foundation::{HWND, POINT},
    Graphics::Direct2D::*,
    System::{
        Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
        SystemInformation::{GetLocalTime, GetTickCount},
    },
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
        WindowsAndMessaging::GetCursorPos,
    },
};
use windows_numerics::Vector2;

pub const TIMER: usize = 11;

const WHITE: u32 = 0xfff6fa;
const MINT: u32 = 0x9df3c4;
const GLOW: u32 = 0xd8bbff;
const DARK: u32 = 0x1e1b24;
const FABRIC: u32 = 0x8f7fb5; // sleep mask
const SLEEPY: u32 = 0xa6daff;

const SLEEP_AFTER: u32 = 120_000; // ms without mouse or keyboard
const SURPRISE: f32 = 1.3; // seconds, then happy
const WINK: f32 = 0.9;
const FOCUS: f32 = 1.5; // how long after the last key
const WAIT: f32 = 6.0; // looks around until this long after the last key
const CHEER: f32 = 3.0;
const AMBER: u32 = 0xffd08a;
const GULP: f32 = 1.6;
const CHARGED: f32 = 2.5;
const YAWN: f32 = 2.5;
const BORED_AFTER: u32 = 20_000; // ms
const WELCOME: f32 = 2.0;
const MIC_REACT: f32 = 1.8;
const ACTS: [Mood; 5] = [
    Mood::LookAround,
    Mood::Whistle,
    Mood::Roll,
    Mood::Sneeze,
    Mood::Peekaboo,
];

#[derive(Clone, Copy, PartialEq)]
enum Mood {
    Awake,
    Surprised, // a message just landed
    Happy,     // still showing it
    Wink,      // something was copied
    Focused,   // you're typing
    Loved,     // cursor on the face
    Music,
    Peek,
    Sleepy,
    Worried,
    Waiting,
    Dizzy,
    Hungry,
    Gulp,
    Charged,
    Tired,
    Yawn,
    LookAround,
    Whistle,
    Roll,
    Sneeze,
    Peekaboo,
    Dream,
    Welcome,
    Zipped,   // the mic was just muted
    Unzipped, // and back on
}

thread_local! {
    static GAZE: Cell<(f32, f32)> = const { Cell::new((0.0, 0.0)) };
    static LOVED: Cell<bool> = const { Cell::new(false) };
    static FACE: Cell<f32> = const { Cell::new(0.0) }; // eyes, from the island's middle
    static LID: Cell<(f32, Option<Instant>)> = const { Cell::new((0.0, None)) };
    static ALERTED: Cell<Option<Instant>> = const { Cell::new(None) };
    static COPIED: Cell<Option<Instant>> = const { Cell::new(None) };
    static TYPED: Cell<(Option<Instant>, u32)> = const { Cell::new((None, 0)) };
    static SEEN: Cell<(u8, i32, i32)> = const { Cell::new((0, 0, 0)) };
    static SKIP: Cell<bool> = const { Cell::new(false) };
    static EYE: Cell<((f32, f32), Option<Instant>)> = const { Cell::new(((0.0, 0.0), None)) };
    static DELETES: Cell<u32> = const { Cell::new(0) };
    static CHEERED: Cell<Option<Instant>> = const { Cell::new(None) };
    static DRAGGING: Cell<bool> = const { Cell::new(false) };
    static GULPED: Cell<Option<Instant>> = const { Cell::new(None) };
    static PLUGGED: Cell<Option<Instant>> = const { Cell::new(None) };
    static CHECKED: Cell<Option<Instant>> = const { Cell::new(None) };
    static POWER: Cell<Option<(bool, bool)>> = const { Cell::new(None) }; // plugged, low
    static SLEPT: Cell<bool> = const { Cell::new(false) };
    static WOKE: Cell<Option<Instant>> = const { Cell::new(None) };
    static MASKED: Cell<Option<Instant>> = const { Cell::new(None) };
    static MIC: Cell<(Option<Instant>, bool)> = const { Cell::new((None, false)) };
}

pub fn wink() {
    COPIED.set(Some(Instant::now()));
}

pub fn typed(erase: bool) {
    let (last, keys) = TYPED.get();
    let streak = if within(last, FOCUS) {
        DELETES.get()
    } else {
        0
    };
    DELETES.set(if erase { streak + 1 } else { 0 });
    TYPED.set((Some(Instant::now()), keys.wrapping_add(1)));
}

pub fn drag(on: bool) {
    DRAGGING.set(on);
}

pub fn gulp() {
    DRAGGING.set(false);
    GULPED.set(Some(Instant::now()));
}

pub fn mic(muted: bool) {
    MIC.set((Some(Instant::now()), muted));
}

pub fn mask() {
    MASKED.set(Some(Instant::now()));
}

// a little longer than the reaction, so calm eyes get redrawn back to normal
pub fn reacting() -> bool {
    within(MIC.get().0, MIC_REACT + 1.2) || within(MASKED.get(), MIC_REACT + 1.2)
}

// a cheap look at the battery every few seconds
fn check_power() {
    if within(CHECKED.get(), 5.0) {
        return;
    }
    CHECKED.set(Some(Instant::now()));
    let mut status = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut status) }.is_err() {
        return;
    }
    let plugged = status.ACLineStatus == 1;
    let low = status.ACLineStatus == 0 && status.BatteryLifePercent <= 20;
    if plugged && POWER.get().is_some_and(|p| !p.0) {
        PLUGGED.set(Some(Instant::now()));
    }
    POWER.set(Some((plugged, low)));
}

pub fn cheer() {
    CHEERED.set(Some(Instant::now()));
}

fn within(at: Option<Instant>, secs: f32) -> bool {
    at.is_some_and(|a| a.elapsed().as_secs_f32() < secs)
}

// seconds since the current alert appeared
fn alert_age() -> Option<f32> {
    if notifs::state().alert().is_none() {
        ALERTED.set(None);
        return None;
    }
    let since = ALERTED.get().unwrap_or_else(Instant::now);
    ALERTED.set(Some(since));
    Some(since.elapsed().as_secs_f32())
}

fn idle_ms() -> u32 {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    unsafe {
        if GetLastInputInfo(&mut info).as_bool() {
            GetTickCount().wrapping_sub(info.dwTime)
        } else {
            0
        }
    }
}

// seconds into the current act
fn act_time() -> f32 {
    (idle_ms().saturating_sub(BORED_AFTER) % 9000) as f32 / 1000.0
}

fn antic() -> Option<Mood> {
    if !prefs::read(|p| p.antics) {
        return None;
    }
    let idle = idle_ms();
    let away = idle.checked_sub(BORED_AFTER)?;
    if idle > SLEEP_AFTER {
        return (away % 15_000 < 4_000).then_some(Mood::Dream);
    }
    (away % 9000 < 3000).then(|| ACTS[(away / 9000) as usize % ACTS.len()])
}

fn track_sleep() {
    if idle_ms() > SLEEP_AFTER {
        SLEPT.set(true);
    } else if SLEPT.replace(false) {
        WOKE.set(Some(Instant::now()));
    }
}

// The first match wins
fn mood() -> Mood {
    if within(CHEERED.get(), CHEER) {
        return Mood::Dizzy;
    }
    if DRAGGING.get() {
        return Mood::Hungry;
    }
    if within(GULPED.get(), GULP) {
        return Mood::Gulp;
    }
    if within(MIC.get().0, MIC_REACT) {
        return if MIC.get().1 {
            Mood::Zipped
        } else {
            Mood::Unzipped
        };
    }
    if let Some(age) = alert_age() {
        return if age < SURPRISE {
            Mood::Surprised
        } else {
            Mood::Happy
        };
    }
    if within(WOKE.get(), WELCOME) {
        return if within(WOKE.get(), 0.8) {
            Mood::Welcome
        } else {
            Mood::Charged
        };
    }
    let last_key = TYPED.get().0;
    if within(PLUGGED.get(), CHARGED) {
        Mood::Charged
    } else if within(COPIED.get(), WINK) {
        Mood::Wink
    } else if within(last_key, FOCUS) {
        if DELETES.get() >= 6 {
            Mood::Worried
        } else {
            Mood::Focused
        }
    } else if LOVED.get() {
        Mood::Loved
    } else if within(last_key, WAIT) {
        Mood::Waiting
    } else if media::now().as_ref().is_some_and(|t| t.playing) {
        // every 9 seconds, open up for a moment
        if fx::seconds() % 9.0 > 6.5 {
            Mood::Peek
        } else {
            Mood::Music
        }
    } else if POWER.get().is_some_and(|p| p.1) {
        Mood::Tired
    } else if let Some(act) = antic() {
        act
    } else if idle_ms() > SLEEP_AFTER {
        Mood::Sleepy
    } else if unsafe { GetLocalTime() }.wHour < 5 && fx::seconds() % 20.0 < YAWN {
        Mood::Yawn
    } else {
        Mood::Awake
    }
}

fn shut(mood: Mood) -> f32 {
    match mood {
        Mood::Loved
        | Mood::Happy
        | Mood::Music
        | Mood::Sleepy
        | Mood::Gulp
        | Mood::Charged
        | Mood::Yawn
        | Mood::Dream => 1.0,
        _ => 0.0,
    }
}

// Where the cursor is, as seen from the face
fn watch(hwnd: HWND) {
    thread_local! {
        static LAST_CURSOR: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
    }
    let mut cursor = POINT::default();
    if unsafe { GetCursorPos(&mut cursor) }.is_err() {
        return;
    }
    if LAST_CURSOR.get() == Some((cursor.x, cursor.y)) {
        return;
    }
    LAST_CURSOR.set(Some((cursor.x, cursor.y)));
    let screen = system::screen_rect();
    let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
    let top = screen.top as f32 + prefs::read(|p| p.top_offset) as f32 * scale;
    let face = (screen.left + screen.right) as f32 / 2.0 + FACE.get() * scale;

    let half = ((screen.right - screen.left) as f32 / 2.0).max(1.0);
    let tall = (screen.bottom - screen.top).max(1) as f32;
    let x = ((cursor.x as f32 - face) / half).clamp(-1.0, 1.0);
    let y = ((cursor.y as f32 - top) / tall).clamp(0.0, 1.0);
    // the square root makes small movements near the island show
    GAZE.set((x.signum() * x.abs().sqrt(), y.sqrt()));

    let near = (cursor.x as f32 - face).abs() < 22.0 * scale;
    let level = (top..top + 40.0 * scale).contains(&(cursor.y as f32));
    LOVED.set(near && level);
}

// Runs on the eye timer. True when the island needs a redraw.
pub fn tick(hwnd: HWND, open: bool) -> bool {
    watch(hwnd);
    check_power();
    track_sleep();
    let mood = mood();
    let (x, y) = GAZE.get();
    let now = (
        mood as u8,
        (x * 10.0).round() as i32,
        (y * 10.0).round() as i32,
    );
    let changed = SEEN.replace(now) != now;
    let blinking = (LID.get().0 - shut(mood)).abs() > 0.02;
    let alive = !open
        && match mood {
            Mood::Music | Mood::Peek | Mood::Happy => true,
            Mood::Sleepy => !SKIP.replace(!SKIP.get()), // half speed while asleep
            _ => false,
        };
    let lively = matches!(
        mood,
        Mood::Surprised
            | Mood::Worried
            | Mood::Waiting
            | Mood::Dizzy
            | Mood::Hungry
            | Mood::Gulp
            | Mood::Yawn
            | Mood::LookAround
            | Mood::Whistle
            | Mood::Roll
            | Mood::Sneeze
            | Mood::Peekaboo
            | Mood::Dream
            | Mood::Welcome
            | Mood::Zipped
    );
    let (ex, ey) = EYE.get().0;
    let (gx, gy) = if mood == Mood::Tired {
        (0.0, 0.8)
    } else {
        (x, y)
    };
    let chasing = prefs::read(|p| p.eyes) == 0 && (gx - ex).hypot(gy - ey) > 0.01;
    let masking = within(MASKED.get(), MIC_REACT);
    changed || blinking || chasing || alive || lively || masking
}

fn lid(goal: f32) -> f32 {
    let now = Instant::now();
    let (value, last) = LID.get();
    let step = last.map_or(0.0, |l| (now - l).as_secs_f32().min(0.05));
    let value = if prefs::read(|p| p.animations) {
        value + (goal - value) * (step * 14.0).min(1.0)
    } else {
        goal
    };
    LID.set((value, Some(now)));
    value
}

// Eases the eyes toward the cursor, returns (position, distance left)
fn follow(goal: (f32, f32)) -> ((f32, f32), f32) {
    let now = Instant::now();
    let ((x, y), last) = EYE.get();
    let step = last.map_or(0.0, |l| (now - l).as_secs_f32().min(0.05));
    let k = if prefs::read(|p| p.animations) {
        (step * 18.0).min(1.0)
    } else {
        1.0
    };
    let pos = (x + (goal.0 - x) * k, y + (goal.1 - y) * k);
    EYE.set((pos, Some(now)));
    (pos, (goal.0 - pos.0).hypot(goal.1 - pos.1))
}

// 1 = open, 0 = shut, above 1 = the bouncy stretch after opening
pub fn blink_curve(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.22 {
        let p = t / 0.22;
        1.0 - p * p
    } else if t < 0.52 {
        0.0
    } else {
        let u = (t - 0.52) / 0.48 - 1.0;
        1.0 + 3.5 * u * u * u + 2.5 * u * u
    }
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    (center, middle): (f32, f32),
    (open, blink, look): (f32, f32, f32),
) {
    let (mode, glow) = prefs::read(|p| (p.eyes, p.glow));
    FACE.set(center - unsafe { target.GetSize() }.width / 2.0);

    // calm and still eyes only react to messages
    let mood = match (mode, mood()) {
        (0, mood) => mood,
        (
            _,
            mood @ (Mood::Surprised
            | Mood::Happy
            | Mood::Dizzy
            | Mood::Hungry
            | Mood::Gulp
            | Mood::Charged
            | Mood::Tired
            | Mood::Zipped
            | Mood::Unzipped),
        ) => mood,
        _ => Mood::Awake,
    };
    let act = act_time();
    let goal = match mood {
        Mood::LookAround => ((act * 2.6).sin(), 0.4),
        Mood::Roll => {
            let a = act / 3.0 * 2.0 * PI;
            (a.sin() * 0.8, 0.4 - a.cos() * 0.6)
        }
        Mood::Whistle => (0.5, 0.1),
        // look down at the text, drifting along as you type
        Mood::Focused | Mood::Worried => (((TYPED.get().1 % 8) as f32 - 3.5) * 0.07, 1.0),
        Mood::Waiting => ((fx::seconds() * 2.0).sin() * 0.5, 0.4),
        Mood::Surprised => (0.0, 0.4),
        Mood::Tired => (0.0, 0.8),
        Mood::Zipped => (0.0, 0.7),
        _ if mode == 0 => GAZE.get(),
        _ => (0.0, 0.4),
    };
    let (gaze, travel) = follow(goal);
    let lid = lid(shut(mood));
    let t = fx::seconds();
    let collapsed = (1.0 - open * 3.0).clamp(0.0, 1.0);

    let alert = matches!(mood, Mood::Surprised | Mood::Happy);
    let age = alert_age().unwrap_or(0.0);
    let (sway, bob) = match mood {
        Mood::Music | Mood::Peek => (
            (t * PI / 1.2).sin() * 1.5,
            -(t * PI / 0.6).sin().abs() * 1.2,
        ),
        Mood::Sleepy => (0.0, (t * 1.6).sin() * 0.8),
        Mood::Worried => ((t * 25.0).sin() * 0.4, 0.0),
        Mood::Dizzy => ((t * 30.0).sin() * 1.5, 0.0),
        // a little hop when a message lands
        Mood::Surprised | Mood::Happy => {
            (0.0, -(age * 11.0).sin().abs() * 3.0 * (-age * 2.0).exp())
        }
        _ => (0.0, 0.0),
    };
    let (sway, bob) = (sway * collapsed, bob * collapsed);

    let fill = |x: f32, y: f32, rx: f32, ry: f32, color: u32, alpha: f32| unsafe {
        brush.SetColor(&rgba(color, alpha));
        let shape = D2D1_ELLIPSE {
            point: Vector2 { X: x, Y: y },
            radiusX: rx,
            radiusY: ry,
        };
        target.FillEllipse(&shape, brush);
    };
    let capsule = |x: f32, y: f32, w: f32, h: f32, color: u32, alpha: f32| unsafe {
        brush.SetColor(&rgba(color, alpha));
        let radius = (w.min(h) / 2.0).min(4.0);
        let shape = crate::ui::rounded(x - w / 2.0, y - h / 2.0, w, h, radius);
        target.FillRoundedRectangle(&shape, brush);
    };
    let stroke = |from: (f32, f32), to: (f32, f32), color: u32, alpha: f32| unsafe {
        brush.SetColor(&rgba(color, alpha));
        let a = Vector2 {
            X: from.0,
            Y: from.1,
        };
        let b = Vector2 { X: to.0, Y: to.1 };
        target.DrawLine(a, b, brush, 1.2, None);
    };

    let halo = if alert { MINT } else { GLOW };

    for side in [-1.0_f32, 1.0] {
        let x = center + 8.0 * side + look + sway + gaze.0 * 5.0;
        let y = middle + bob + (gaze.1 - 0.4) * 6.0;
        // squint while darting, lids lower a bit when looking down
        let squint = 1.0 - (travel * 0.6).min(0.35) - (gaze.1 - 0.4).max(0.0) * 0.3;

        if mood == Mood::Dizzy || (mood == Mood::Sneeze && act >= 1.8) {
            // > <
            for i in -12..=12 {
                let p = i as f32 / 12.0;
                let px = x - side * (3.5 - p.abs() * 7.0);
                fill(px, y + p * 4.5, 1.4, 1.4, WHITE, 1.0);
            }
        } else if mood == Mood::Worried {
            // inner brows raised
            capsule(x, y + 1.0, 6.0, 7.0 * blink.max(0.25), WHITE, 1.0);
            stroke(
                (x - side * 4.0, y - 8.0),
                (x + side * 4.0, y - 5.0),
                WHITE,
                1.0,
            );
        } else if lid > 0.6
            || (mood == Mood::Wink && side > 0.0)
            || (mood == Mood::Peekaboo && (side > 0.0) == (act < 1.5))
        {
            // closed eyes: ^ when happy, a soft U asleep
            let curve = if matches!(mood, Mood::Sleepy | Mood::Yawn | Mood::Dream) {
                -2.6
            } else {
                4.2
            };
            for i in -24..=24 {
                let p = i as f32 / 24.0;
                let px = x + p * 4.6;
                let py = y + curve * (p * p - 0.45);
                if glow {
                    fill(px, py, 2.6, 2.6, halo, 0.015);
                }
                fill(px, py, 1.4, 1.4, WHITE, 1.0);
            }
        } else if blink < 0.2 {
            for i in -24..=24 {
                let p = i as f32 / 24.0;
                fill(x + p * 4.8, y - 3.0 * (p * p - 0.45), 1.3, 1.3, WHITE, 1.0);
            }
            // two little lashes on the outer corner
            stroke(
                (x + side * 4.6, y - 1.6),
                (x + side * 7.4, y - 3.4),
                WHITE,
                1.0,
            );
            stroke((x + side * 3.8, y), (x + side * 7.0, y - 0.2), WHITE, 1.0);
        } else if matches!(
            mood,
            Mood::Surprised | Mood::Hungry | Mood::Welcome | Mood::Unzipped
        ) {
            // big round eyes with a sparkle
            let r = 6.0 * blink;
            if glow {
                fill(x, y, r + 3.0, r + 3.0, MINT, 0.18);
            }
            fill(x, y, r, r, WHITE, 1.0);
            fill(x + 1.8, y - 2.0, 1.8, 1.8, DARK, 1.0);
        } else {
            let (wide, short, color) = match mood {
                Mood::Focused => (1.1, 0.65, WHITE),
                Mood::Zipped => (1.05, 0.7, WHITE),
                Mood::Tired => (1.0, 0.4, AMBER),
                Mood::Sneeze => (1.0, 1.0 - act / 1.8 * 0.7, WHITE),
                _ => (1.0, 1.0, WHITE),
            };
            let w = 8.0 * wide * (1.0 + (1.0 - blink) * 0.3);
            let h = (13.0 * short * squint * blink * (1.0 - lid)).max(1.8);
            if glow {
                capsule(x, y, w + 6.0, h + 6.0, halo, 0.08);
                capsule(x, y, w + 3.0, h + 3.0, halo, 0.14);
            }
            capsule(x, y, w, h, color, 1.0);
        }
    }

    let mouth = match mood {
        Mood::Whistle => Some((1.8, 1.8)),
        Mood::Unzipped => Some((2.8, 2.8)),
        Mood::Sneeze if act < 1.8 => Some((2.5, act * 1.8)),
        Mood::Hungry => Some((3.0, 3.2 + (t * 6.0).sin() * 0.6)),
        Mood::Gulp => Some((3.5, 1.0 + (t * 14.0).sin().abs() * 2.0)),
        Mood::Yawn => Some((3.0, 1.0 + (t % 20.0 / YAWN * PI).sin().max(0.0) * 3.5)),
        _ => None,
    };
    if let Some((rx, ry)) = mouth {
        fill(
            center + look + gaze.0 * 5.0,
            middle + bob + 11.0,
            rx,
            ry,
            WHITE,
            1.0,
        );
    }

    // a tiny stitched mouth for as long as the mic is muted
    let stitched = if mood == Mood::Zipped { 1.0 } else { collapsed };
    if mouth.is_none() && controls::mic_muted() && stitched > 0.0 {
        // sews itself left to right
        let done = match MIC.get().0 {
            Some(at) if mode == 0 => (at.elapsed().as_secs_f32() / 0.45).min(1.0),
            _ => 1.0,
        };
        let (x, y) = (center + look + gaze.0 * 5.0, middle + bob + 11.0);
        let end = x - 5.0 + 10.0 * done;
        stroke((x - 5.0, y), (end, y), GLOW, stitched);
        for tooth in [x - 3.0, x, x + 3.0] {
            if tooth <= end {
                stroke((tooth, y - 1.6), (tooth, y + 1.6), GLOW, stitched);
            }
        }
    }

    // do not disturb: a sleep mask drops over the eyes, then rests on the forehead
    let age = match MASKED.get() {
        Some(at) if mode == 0 => at.elapsed().as_secs_f32(),
        _ => MIC_REACT,
    };
    let (down, lift, shown) = if controls::dnd_on() {
        let down = if age < 1.2 {
            (age / 0.3).min(1.0)
        } else {
            (1.0 - (age - 1.2) / 0.4).max(0.0)
        };
        (down, 0.0, collapsed.max(down))
    } else {
        // slips off upwards
        let gone = (age / 0.4).min(1.0);
        (0.0, gone * 6.0, (1.0 - gone) * collapsed)
    };
    if shown > 0.0 {
        let x = center + look + sway + gaze.0 * 5.0;
        let y = middle + bob + (gaze.1 - 0.4) * 6.0 - 12.0 * (1.0 - down) - lift;
        let (w, h) = (13.0 + 2.0 * down, 7.0 + 8.0 * down);
        for side in [-1.0_f32, 1.0] {
            let cx = x + side * (w / 2.0 - 0.5);
            let edge = cx + side * w / 2.0;
            stroke((edge, y), (edge + side * 3.0, y + 2.0), FABRIC, shown); // strap
            capsule(cx, y, w, h, FABRIC, shown);
            // sleeping lashes sewn on
            stroke((cx - 2.5, y), (cx, y + 1.5), DARK, shown);
            stroke((cx, y + 1.5), (cx + 2.5, y), DARK, shown);
        }
    }

    let shine = ((blink - 1.0) * 6.0).clamp(0.0, 1.0) * collapsed;
    if shine > 0.0 {
        let x = center + look + gaze.0 * 5.0 + 19.0;
        let y = middle - 9.0;
        let s = 2.0 + shine * 2.0;
        stroke((x - s, y), (x + s, y), WHITE, shine);
        stroke((x, y - s), (x, y + s), WHITE, shine);
    }

    if mood == Mood::Whistle && collapsed > 0.0 {
        let p = (act / 1.5).fract();
        let (x, y) = (center + 21.0 + p * 4.0, 29.0 - p * 18.0);
        let a = (p * PI).sin() * collapsed;
        fill(x, y, 2.3, 1.8, GLOW, a);
        stroke((x + 1.8, y), (x + 1.8, y - 7.0), GLOW, a);
    }
    if mood == Mood::Dream && collapsed > 0.0 {
        for i in 0..3 {
            let p = (t / 2.5 + i as f32 / 3.0).fract();
            let (x, y) = (center + 18.0 + p * 8.0, 28.0 - p * 20.0);
            let r = 1.0 + p * 2.5;
            fill(x, y, r, r, SLEEPY, (p * PI).sin() * collapsed);
        }
    }

    // z's float up while asleep
    if mood == Mood::Sleepy && collapsed > 0.0 {
        let p = (t / 3.0).fract();
        let x = center + 20.0 + (p * 2.0 * PI).sin() * 2.0;
        let y = 27.0 - p * 18.0;
        let alpha = (p * PI).sin() * collapsed;
        let s = 2.0 + p * 1.6;
        stroke((x - s, y - s), (x + s, y - s), SLEEPY, alpha);
        stroke((x + s, y - s), (x - s, y + s), SLEEPY, alpha);
        stroke((x - s, y + s), (x + s, y + s), SLEEPY, alpha);
    }
}
