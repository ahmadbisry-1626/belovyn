use crate::{fx, media, notifs, prefs, system, ui::rgba};
use std::{cell::Cell, f32::consts::PI, time::Instant};
use windows::Win32::{
    Foundation::{HWND, POINT},
    Graphics::Direct2D::*,
    System::SystemInformation::GetTickCount,
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
        WindowsAndMessaging::GetCursorPos,
    },
};
use windows_numerics::Vector2;

pub const TIMER: usize = 11;

const WHITE: u32 = 0xfff6fa;
const GREEN: u32 = 0x6ee7a0;
const GLOW: u32 = 0xd8bbff;
const NOTE: u32 = 0xffb3d9;
const SLEEPY: u32 = 0xa6daff;

const SLEEP_AFTER: u32 = 120_000; // ms without mouse or keyboard

#[derive(Clone, Copy, PartialEq)]
enum Mood {
    Awake,
    Loved, // cursor on the face
    Music, // eyes shut, humming
    Peek,  // music playing, checking on you
    Sleepy,
    Alert,
}

thread_local! {
    static GAZE: Cell<(f32, f32)> = const { Cell::new((0.0, 0.0)) };
    static LOVED: Cell<bool> = const { Cell::new(false) };
    static FACE: Cell<f32> = const { Cell::new(0.0) }; // eyes, from the island's middle
    static LID: Cell<(f32, Option<Instant>)> = const { Cell::new((0.0, None)) };
    static ALERTED: Cell<Option<Instant>> = const { Cell::new(None) };
    static SEEN: Cell<(u8, i32, i32)> = const { Cell::new((0, 0, 0)) };
    static SKIP: Cell<bool> = const { Cell::new(false) };
    static EYE: Cell<((f32, f32), Option<Instant>)> = const { Cell::new(((0.0, 0.0), None)) };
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

fn mood() -> Mood {
    if notifs::state().alert().is_some() {
        Mood::Alert
    } else if LOVED.get() {
        Mood::Loved
    } else if media::now().as_ref().is_some_and(|t| t.playing) {
        // every 9 seconds, open up for a moment
        if fx::seconds() % 9.0 > 6.5 {
            Mood::Peek
        } else {
            Mood::Music
        }
    } else if idle_ms() > SLEEP_AFTER {
        Mood::Sleepy
    } else {
        Mood::Awake
    }
}

fn shut(mood: Mood) -> f32 {
    match mood {
        Mood::Loved | Mood::Music | Mood::Sleepy => 1.0,
        _ => 0.0,
    }
}

// Where the cursor is, as seen from the face
fn watch(hwnd: HWND) {
    let mut cursor = POINT::default();
    if unsafe { GetCursorPos(&mut cursor) }.is_err() {
        return;
    }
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
            Mood::Music | Mood::Peek | Mood::Alert => true,
            Mood::Sleepy => !SKIP.replace(!SKIP.get()), // half speed while asleep
            _ => false,
        };
    let (ex, ey) = EYE.get().0;
    let chasing = prefs::read(|p| p.eyes) == 0 && (x - ex).hypot(y - ey) > 0.01;
    changed || blinking || chasing || alive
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

    // calm and still eyes only change color on alerts
    let mood = match mode {
        0 => mood(),
        _ if notifs::state().alert().is_some() => Mood::Alert,
        _ => Mood::Awake,
    };
    let goal = if mode == 0 { GAZE.get() } else { (0.0, 0.4) };
    let (gaze, travel) = follow(goal);
    let lid = lid(shut(mood));
    let t = fx::seconds();
    let collapsed = (1.0 - open * 3.0).clamp(0.0, 1.0);

    // a little hop when an alert lands
    let startled = match (mood == Mood::Alert, ALERTED.get()) {
        (true, None) => {
            ALERTED.set(Some(Instant::now()));
            0.0
        }
        (true, Some(since)) => since.elapsed().as_secs_f32(),
        _ => {
            ALERTED.set(None);
            0.0
        }
    };
    let (sway, bob) = match mood {
        Mood::Music | Mood::Peek => (
            (t * PI / 1.2).sin() * 1.5,
            -(t * PI / 0.6).sin().abs() * 1.2,
        ),
        Mood::Sleepy => (0.0, (t * 1.6).sin() * 0.8),
        Mood::Alert => (
            0.0,
            -(startled * 11.0).sin().abs() * 3.0 * (-startled * 2.0).exp(),
        ),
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

    let color = if mood == Mood::Alert { GREEN } else { WHITE };
    let halo = if mood == Mood::Alert { GREEN } else { GLOW };
    let big = if mood == Mood::Alert { 1.12 } else { 1.0 };

    for side in [-1.0_f32, 1.0] {
        let x = center + 8.0 * side + look + sway + gaze.0 * 5.0;
        let y = middle + bob + (gaze.1 - 0.4) * 6.0;
        // squint while darting, lids lower a bit when looking down
        let squint = 1.0 - (travel * 0.6).min(0.35) - (gaze.1 - 0.4).max(0.0) * 0.3;

        if lid > 0.6 {
            // closed eyes: ^ when happy, a soft U asleep
            let curve = if mood == Mood::Sleepy { -2.6 } else { 4.2 };
            for i in -24..=24 {
                let p = i as f32 / 24.0;
                let px = x + p * 4.6;
                let py = y + curve * (p * p - 0.45);
                if glow {
                    fill(px, py, 2.6, 2.6, halo, 0.015);
                }
                fill(px, py, 1.4, 1.4, color, 1.0);
            }
        } else if blink < 0.2 {
            for i in -24..=24 {
                let p = i as f32 / 24.0;
                fill(x + p * 4.8, y - 3.0 * (p * p - 0.45), 1.3, 1.3, color, 1.0);
            }
            // two little lashes on the outer corner
            stroke(
                (x + side * 4.6, y - 1.6),
                (x + side * 7.4, y - 3.4),
                color,
                1.0,
            );
            stroke((x + side * 3.8, y), (x + side * 7.0, y - 0.2), color, 1.0);
        } else {
            let w = 8.0 * big * (1.0 + (1.0 - blink) * 0.3);
            let h = (13.0 * big * squint * blink * (1.0 - lid)).max(1.8);
            if glow {
                capsule(x, y, w + 6.0, h + 6.0, halo, 0.08);
                capsule(x, y, w + 3.0, h + 3.0, halo, 0.14);
            }
            capsule(x, y, w, h, color, 1.0);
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

    // notes float up while humming, z's while asleep
    let music = matches!(mood, Mood::Music | Mood::Peek);
    if (music || mood == Mood::Sleepy) && collapsed > 0.0 {
        let speed = if music { 1.8 } else { 3.0 };
        for (side, offset) in [(1.0_f32, 0.0_f32), (-1.0, 0.5)] {
            if !music && side < 0.0 {
                continue;
            }
            let p = (t / speed + offset).fract();
            let x = center + side * 20.0 + (p * 2.0 * PI).sin() * 2.0;
            let y = 27.0 - p * 18.0;
            let alpha = (p * PI).sin() * collapsed;
            if music {
                fill(x, y, 2.3, 1.8, NOTE, alpha);
                stroke((x + 1.8, y), (x + 1.8, y - 7.0), NOTE, alpha);
                stroke((x + 1.8, y - 7.0), (x + 4.4, y - 4.8), NOTE, alpha);
            } else {
                let s = 2.0 + p * 1.6;
                stroke((x - s, y - s), (x + s, y - s), SLEEPY, alpha);
                stroke((x + s, y - s), (x - s, y + s), SLEEPY, alpha);
                stroke((x - s, y + s), (x + s, y + s), SLEEPY, alpha);
            }
        }
    }
}
