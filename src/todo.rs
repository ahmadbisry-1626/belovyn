// The To-do tab: type a line, tick it off
use crate::{
    calendar::{to_days, weekday},
    clipboard, fx,
    ui::{Fonts, ms_to_next_minute, rgba, rounded, utf16},
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    f32::consts::PI,
    fs,
    path::PathBuf,
    rc::Rc,
    time::Instant,
};
use windows::Win32::{
    Foundation::HWND,
    Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
    },
    System::SystemInformation::GetLocalTime,
    UI::{
        Input::KeyboardAndMouse::*,
        WindowsAndMessaging::{KillTimer, SetTimer},
    },
};
use windows_numerics::Vector2;

const PAD: f32 = 16.0;
const INPUT_TOP: f32 = 90.0;
const INPUT_H: f32 = 40.0;
const LIST_TOP: f32 = 138.0;
const ROW: f32 = 36.0;
const SHOWN: usize = 5;
const FOOT: f32 = 331.0;
const TEXT_X: f32 = PAD + 42.0;
const MAX_CHARS: usize = 120;
const KEEP_DONE: usize = 30;
const LINGER: f32 = 0.55; // a ticked task stays a moment before leaving
const ANY_TIME: i64 = 1439; // a date without a time
const HEADER: u64 = u64::MAX;
const EMPTY: u64 = u64::MAX - 1;
pub const CARET: usize = 0x4E09; // cursor blink timer
const EXAMPLES: [&str; 3] = ["Pay rent friday", "Call mom today 2pm", "Gym tomorrow"];
pub const REMIND: usize = 0x70D0;

const SURFACE: u32 = 0x2B2635;
const INK: u32 = 0xFFF6FA;
const MUTED: u32 = 0x9A93A8;
const ACCENT: u32 = 0xD8BBFF;
const MINT: u32 = 0x9DF3C4;
const BUTTER: u32 = 0xFFE599;
const CORAL: u32 = 0xF08A70;
const DARK: u32 = 0x1E1B24;

const PING_1H: u8 = 1;
const PING_10M: u8 = 2;
const PING_NOW: u8 = 4;

struct Task {
    id: u64,
    text: Rc<str>,
    done: bool,
    due: i64, // minutes since 1970 in local time, 0 = no date
    ticked: Option<Instant>,
    pinged: u8,
}

fn passed_pings(due: i64, now: i64) -> u8 {
    let left = due - now;
    let mut flags = 0;
    if left <= 60 {
        flags |= PING_1H;
    }
    if left <= 10 {
        flags |= PING_10M;
    }
    if left <= 0 {
        flags |= PING_NOW;
    }
    flags
}

// one row of the list
#[derive(Clone)]
enum Item {
    Task {
        id: u64,
        text: Rc<str>,
        done: bool,
        due: i64,
    },
    Header(usize),
    Empty(bool), // true = everything is done
}

impl Item {
    fn key(&self) -> u64 {
        match self {
            Item::Task { id, .. } => *id,
            Item::Header(_) => HEADER,
            Item::Empty(_) => EMPTY,
        }
    }
}

// what's on screen for a row, easing toward where it belongs
struct Sprite {
    item: Item,
    y: f32,
    show: f32,
    tick: f32,
    leaving: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Focus {
    Nothing,
    New,
    Task(u64),
}

struct State {
    tasks: Vec<Task>,
    next: u64,
    draft: String,
    edit: String,
    focus: Focus,
    show_done: bool,
    scroll: usize,
    shown_scroll: f32,
    bar: f32,
    sprites: HashMap<u64, Sprite>,
    frame: Option<Instant>,
    caret: usize, // byte offsets
    anchor: usize,
    alerting: Vec<(u64, &'static str)>,
    dir_ready: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::load());
    static BUSY: Cell<bool> = const { Cell::new(false) };
    static HIDE: Cell<bool> = const { Cell::new(false) }; // cursor blinked off
    static WINDOW: Cell<isize> = const { Cell::new(0) };
}

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"Belovyn\todo.dat"))
}

// (day number, minute of the day)
fn now() -> (i64, i64) {
    let t = unsafe { GetLocalTime() };
    (
        to_days(t.wYear.into(), t.wMonth.into(), t.wDay.into()),
        i64::from(t.wHour) * 60 + i64::from(t.wMinute),
    )
}

// "14:00", "2pm", "2:30pm"
fn clock_word(word: &str) -> Option<i64> {
    let (body, half) = if let Some(b) = word.strip_suffix("am") {
        (b, Some(0))
    } else if let Some(b) = word.strip_suffix("pm") {
        (b, Some(12))
    } else {
        (word, None)
    };
    let (h, m) = match body.split_once(':') {
        Some((h, m)) => (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?),
        None if half.is_some() => (body.parse().ok()?, 0),
        None => return None, // a bare number is just a number
    };
    let h = match half {
        Some(add) if (1..=12).contains(&h) => h % 12 + add,
        None if (0..24).contains(&h) => h,
        _ => return None,
    };
    (0..60).contains(&m).then_some(h * 60 + m)
}

fn day_word(word: &str, today: i64) -> Option<i64> {
    let target = match word {
        "today" | "tonight" => return Some(today),
        "tomorrow" | "tmr" => return Some(today + 1),
        "sunday" => 0,
        "monday" | "mon" => 1,
        "tuesday" | "tue" => 2,
        "wednesday" | "wed" => 3,
        "thursday" | "thu" => 4,
        "friday" | "fri" => 5,
        "saturday" => 6,
        _ => return None,
    };
    Some(today + (target - weekday(today)).rem_euclid(7))
}

fn parse(input: &str) -> (String, i64) {
    let (today, minute_now) = now();
    let mut words: Vec<&str> = input.split_whitespace().collect();
    let mut weekday_today = false;
    let (mut day, mut minute, mut tonight) = (None, None, false);
    while words.len() > 1 {
        let last = words[words.len() - 1].to_lowercase();
        let last = last.trim_end_matches(['.', ',', '!']);
        if minute.is_none()
            && let Some(m) = clock_word(last)
        {
            minute = Some(m);
        } else if day.is_none()
            && let Some(d) = day_word(last, today)
        {
            day = Some(d);
            tonight = last == "tonight";
            weekday_today = d == today && !tonight && last != "today";
        } else {
            break;
        }
        words.pop();
        let joiner = words.last().is_some_and(|w| {
            ["at", "on", "by", "next"]
                .iter()
                .any(|j| w.eq_ignore_ascii_case(j))
        });
        if words.len() > 1 && joiner {
            words.pop();
        }
    }
    if weekday_today && minute.is_some_and(|m| m <= minute_now) {
        day = Some(today + 7);
    }
    if tonight && minute.is_none() {
        minute = Some(21 * 60);
    }
    if day.is_none()
        && let Some(m) = minute
    {
        day = Some(today + i64::from(m <= minute_now));
    }
    let due = day.map_or(0, |d| d * 1440 + minute.unwrap_or(ANY_TIME));
    (words.join(" "), due)
}

// the label on the right and its color
fn due_label(due: i64, done: bool, (today, minute_now): (i64, i64), hour12: bool) -> (String, u32) {
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let (day, minute) = (due.div_euclid(1440), due.rem_euclid(1440));
    let mut label = match day - today {
        0 => "Today".to_string(),
        1 => "Tomorrow".to_string(),
        -1 => "Yesterday".to_string(),
        2..=6 => DAYS[weekday(day) as usize].to_string(),
        _ => {
            // walk to the month and day without a date library
            let year = 1970 + day * 400 / 146_097;
            let year = if to_days(year, 1, 1) > day {
                year - 1
            } else {
                year
            };
            let year = if to_days(year + 1, 1, 1) <= day {
                year + 1
            } else {
                year
            };
            let month = (1..=12)
                .rev()
                .find(|&m| to_days(year, m, 1) <= day)
                .unwrap_or(1);
            format!(
                "{} {}",
                day - to_days(year, month, 1) + 1,
                MONTHS[month as usize - 1]
            )
        }
    };
    if minute != ANY_TIME {
        let (h, m) = (minute / 60, minute % 60);
        if hour12 {
            let half = if h < 12 { "AM" } else { "PM" };
            label.push_str(&format!(" {}:{m:02} {half}", (h + 11) % 12 + 1));
        } else {
            label.push_str(&format!(" {h:02}:{m:02}"));
        }
    }
    let left = due - (today * 1440 + minute_now);
    if done {
        (label, MUTED)
    } else if left <= 0 {
        let text = match -left {
            0 => "Due now".to_string(),
            m @ 1..60 => format!("Overdue {m} min"),
            m @ 60..1440 => format!("Overdue {} h", m / 60),
            m => format!("Overdue {} d", m / 1440),
        };
        (text, CORAL)
    } else if minute != ANY_TIME && left <= 60 {
        (format!("In {left} min"), BUTTER)
    } else if day == today {
        (label, BUTTER)
    } else {
        (label, MUTED)
    }
}

pub fn minutes() -> i64 {
    let (day, minute) = now();
    day * 1440 + minute
}

#[derive(Clone)]
pub struct Next {
    pub id: u64,
    pub text: Rc<str>,
    pub left: i64, // minutes until due, negative = late
}

// The timed task that wants attention: due within the hour, or up to an hour late
pub fn next_up() -> Option<Next> {
    let now = minutes();
    STATE.with_borrow(|s| {
        s.tasks
            .iter()
            .filter(|t| !t.done && t.due != 0 && t.due % 1440 != ANY_TIME)
            .map(|t| Next {
                id: t.id,
                text: t.text.clone(),
                left: t.due - now,
            })
            .filter(|n| (-60..=60).contains(&n.left))
            .min_by_key(|n| n.left)
    })
}

pub fn complete(id: u64) {
    STATE.with_borrow_mut(|s| s.toggle(id));
}

pub fn start(hwnd: HWND) {
    WINDOW.set(hwnd.0 as isize);
    STATE.with_borrow(State::arm);
}

pub fn remind() -> bool {
    STATE.with_borrow_mut(|s| {
        let now = minutes();
        let mut hits = Vec::new();
        for t in s.tasks.iter_mut() {
            if t.done || t.due == 0 || t.due % 1440 == ANY_TIME {
                continue;
            }
            let left = t.due - now;
            let title = if left <= 0 && t.pinged & PING_NOW == 0 {
                t.pinged |= PING_NOW | PING_10M | PING_1H;
                "Due now"
            } else if left <= 10 && t.pinged & PING_10M == 0 {
                t.pinged |= PING_10M | PING_1H;
                "Due in 10 minutes"
            } else if left <= 60 && t.pinged & PING_1H == 0 {
                t.pinged |= PING_1H;
                "Due in 1 hour"
            } else {
                continue;
            };
            hits.push((t.id, title, t.text.clone()));
        }
        if let Some((_, title, text)) = hits.first() {
            let body = match hits.len() - 1 {
                0 => text.to_string(),
                more => format!("{text} +{more} more"),
            };
            s.alerting = hits.iter().map(|(id, title, _)| (*id, *title)).collect();
            crate::notifs::announce(title, &body);
        }
        s.arm();
        !hits.is_empty()
    })
}

impl State {
    // the timer only runs while a timed task still has a pending ping
    fn arm(&self) {
        let ptr = WINDOW.get();
        if ptr == 0 {
            return;
        }
        let hwnd = HWND(ptr as *mut _);
        let pending = self
            .tasks
            .iter()
            .any(|t| !t.done && t.due != 0 && t.due % 1440 != ANY_TIME && t.pinged & PING_NOW == 0);
        unsafe {
            if pending {
                SetTimer(Some(hwnd), REMIND, ms_to_next_minute(), None);
            } else {
                let _ = KillTimer(Some(hwnd), REMIND);
            }
        }
    }

    fn load() -> Self {
        let now = minutes();
        let text = file()
            .and_then(|p| fs::read_to_string(p).ok())
            .unwrap_or_default();
        let tasks: Vec<Task> = text
            .lines()
            .filter_map(|line| {
                let mut parts = line.splitn(3, '\t');
                let done = parts.next()? == "1";
                let due = parts.next()?.parse().ok()?;
                let text = parts.next()?.into();
                let pinged = if due != 0 && due % 1440 != ANY_TIME {
                    passed_pings(due, now)
                } else {
                    0
                };
                Some(Task {
                    id: 0,
                    text,
                    done,
                    due,
                    ticked: None,
                    pinged,
                })
            })
            .enumerate()
            .map(|(i, t)| Task {
                id: i as u64 + 1,
                ..t
            })
            .collect();
        Self {
            next: tasks.len() as u64,
            tasks,
            draft: String::new(),
            edit: String::new(),
            focus: Focus::Nothing,
            caret: 0,
            anchor: 0,
            show_done: false,
            scroll: 0,
            shown_scroll: 0.0,
            bar: 0.0,
            sprites: HashMap::new(),
            frame: None,
            alerting: Vec::new(),
            dir_ready: false,
        }
    }

    // write aside then swap, so a crash can't leave half a file
    fn save(&mut self) {
        let Some(path) = file() else { return };
        let text: String = self
            .tasks
            .iter()
            .map(|t| format!("{}\t{}\t{}\n", u8::from(t.done), t.due, t.text))
            .collect();
        if !self.dir_ready {
            if let Some(folder) = path.parent() {
                let _ = fs::create_dir_all(folder);
            }
            self.dir_ready = true;
        }
        let temp = path.with_extension("tmp");
        if fs::write(&temp, text).is_ok() {
            let _ = fs::rename(&temp, &path);
        }
    }

    // open tasks by due date, then the folded "done" list
    fn lines(&self) -> Vec<Item> {
        let item = |t: &Task| Item::Task {
            id: t.id,
            text: t.text.clone(),
            done: t.done,
            due: t.due,
        };
        let leaving = |t: &Task| {
            t.ticked
                .is_some_and(|at| at.elapsed().as_secs_f32() < LINGER)
        };
        let mut open: Vec<&Task> = self
            .tasks
            .iter()
            .filter(|t| !t.done || leaving(t))
            .collect();
        open.sort_by_key(|t| if t.due == 0 { i64::MAX } else { t.due });
        let mut list: Vec<Item> = open.into_iter().map(item).collect();
        let clear = list.is_empty();
        let done = self.tasks.iter().filter(|t| t.done && !leaving(t));
        let count = done.clone().count();
        if count > 0 {
            list.push(Item::Header(count));
            if self.show_done {
                list.extend(done.map(item));
            }
        }
        if clear && (count == 0 || !self.show_done) {
            list.push(Item::Empty(count > 0));
        }
        list
    }

    fn commit(&mut self) {
        if let Focus::Task(id) = self.focus {
            let (text, due) = parse(&self.edit);
            if !text.is_empty()
                && let Some(task) = self.tasks.iter_mut().find(|t| t.id == id)
            {
                task.text = text.into();
                if due != 0 {
                    task.due = due;
                    task.pinged = if due % 1440 != ANY_TIME {
                        passed_pings(due, minutes())
                    } else {
                        0
                    };
                }
                self.save();
                self.arm();
            }
        }
        self.focus = Focus::Nothing;
    }

    fn add(&mut self) {
        let (text, due) = parse(&self.draft);
        if text.is_empty() {
            return;
        }
        self.next += 1;
        let id = self.next;
        let pinged = if due != 0 && due % 1440 != ANY_TIME {
            passed_pings(due, minutes())
        } else {
            0
        };
        self.tasks.insert(
            0,
            Task {
                id,
                text: text.into(),
                done: false,
                due,
                ticked: None,
                pinged,
            },
        );
        self.draft.clear();
        (self.caret, self.anchor) = (0, 0);
        // bring the new row into view
        let at = self.lines().iter().position(|i| i.key() == id).unwrap_or(0);
        self.scroll = self.scroll.clamp(at.saturating_sub(SHOWN - 1), at);
        self.save();
        self.arm();
    }

    fn dismiss_alert(&mut self, id: u64) {
        let before = self.alerting.len();
        self.alerting.retain(|&(tid, _)| tid != id);
        if self.alerting.len() == before {
            return;
        }
        let showing_due = crate::notifs::state()
            .alert()
            .is_some_and(|(i, _)| i.id == 0 && i.title.starts_with("Due"));
        if !showing_due {
            self.alerting.clear();
            return;
        }
        let remaining: Vec<(&'static str, Rc<str>)> = self
            .alerting
            .iter()
            .filter_map(|&(tid, title)| {
                self.tasks
                    .iter()
                    .find(|t| t.id == tid && !t.done)
                    .map(|t| (title, t.text.clone()))
            })
            .collect();
        if let Some((title, text)) = remaining.first() {
            let body = match remaining.len() - 1 {
                0 => text.to_string(),
                more => format!("{text} +{more} more"),
            };
            crate::notifs::announce(title, &body);
        } else {
            self.alerting.clear();
            crate::notifs::acknowledge();
        }
    }

    fn toggle(&mut self, id: u64) {
        let Some(i) = self.tasks.iter().position(|t| t.id == id) else {
            return;
        };
        let mut task = self.tasks.remove(i);
        task.done = !task.done;
        task.ticked = task.done.then(Instant::now);
        if !task.done && task.due != 0 && task.due % 1440 != ANY_TIME {
            task.pinged = passed_pings(task.due, minutes());
        }
        let marked_done = task.done;
        self.tasks.insert(0, task);
        let mut done = 0;
        self.tasks.retain(|t| {
            done += usize::from(t.done);
            !t.done || done <= KEEP_DONE
        });
        if marked_done {
            self.dismiss_alert(id);
        }
        self.save();
        self.arm();
    }

    fn typed(&mut self) -> &mut String {
        if matches!(self.focus, Focus::Task(_)) {
            &mut self.edit
        } else {
            &mut self.draft
        }
    }

    fn current(&self) -> &str {
        if matches!(self.focus, Focus::Task(_)) {
            &self.edit
        } else {
            &self.draft
        }
    }

    fn selection(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    fn end_caret(&mut self) {
        self.caret = self.current().len();
        self.anchor = self.caret;
    }

    // types over the selection
    fn insert(&mut self, new: &str) {
        let (a, b) = self.selection();
        let text = self.typed();
        let kept = text.chars().count() - text[a..b].chars().count();
        let new: String = new.chars().take(MAX_CHARS.saturating_sub(kept)).collect();
        text.replace_range(a..b, &new);
        self.caret = a + new.len();
        self.anchor = self.caret;
    }

    // moves everything one frame closer to where it belongs; returns (total_lines, done_count)
    fn animate(&mut self) -> (usize, usize) {
        let dt = self
            .frame
            .replace(Instant::now())
            .map(|t| t.elapsed().as_secs_f32())
            .filter(|&d| d < 0.1)
            .unwrap_or(0.016);
        let k = if crate::prefs::read(|p| p.animations) {
            1.0 - (-dt * 16.0).exp()
        } else {
            1.0
        };
        let busy = Cell::new(false);
        let ease = |value: &mut f32, goal: f32| {
            *value += (goal - *value) * k;
            if (goal - *value).abs() < 0.004 {
                *value = goal;
            } else {
                busy.set(true);
            }
        };

        let lines = self.lines();
        let total = lines.len();
        for sprite in self.sprites.values_mut() {
            sprite.leaving = true;
        }
        for (n, item) in lines.iter().enumerate() {
            let y = ROW * n as f32;
            let sprite = self.sprites.entry(item.key()).or_insert_with(|| Sprite {
                item: item.clone(),
                y,
                show: 0.0,
                tick: f32::from(u8::from(matches!(item, Item::Task { done: true, .. }))),
                leaving: false,
            });
            sprite.item = item.clone();
            sprite.leaving = false;
            ease(&mut sprite.y, y);
        }
        for sprite in self.sprites.values_mut() {
            ease(&mut sprite.show, if sprite.leaving { 0.0 } else { 1.0 });
            if let Item::Task { done, .. } = sprite.item {
                ease(&mut sprite.tick, f32::from(u8::from(done)));
            }
        }
        self.sprites.retain(|_, s| !s.leaving || s.show > 0.0);

        self.scroll = self.scroll.min(total.saturating_sub(SHOWN));
        ease(&mut self.shown_scroll, ROW * self.scroll as f32);
        let done = self.tasks.iter().filter(|t| t.done).count();
        ease(&mut self.bar, done as f32 / self.tasks.len().max(1) as f32);

        let waiting = self.tasks.iter().any(|t| {
            t.done
                && t.ticked
                    .is_some_and(|at| at.elapsed().as_secs_f32() < LINGER)
        });
        BUSY.set(busy.get() || waiting);
        (total, done)
    }
}

fn prev(s: &str, i: usize) -> usize {
    s[..i].char_indices().next_back().map_or(0, |c| c.0)
}

fn after(s: &str, i: usize) -> usize {
    s[i..].chars().next().map_or(i, |c| i + c.len_utf8())
}

// shows the cursor and restarts its blink
pub fn wake(hwnd: HWND) {
    if editing() {
        HIDE.set(false);
        unsafe {
            SetTimer(Some(hwnd), CARET, 530, None);
        }
    }
}

pub fn blink() {
    HIDE.set(!HIDE.get());
}

fn chip_rect(i: usize, width: f32) -> [f32; 4] {
    let left = width / 2.0 - 233.0;
    [left + 158.0 * i as f32, LIST_TOP + 116.0, 150.0, 28.0]
}

pub fn animating() -> bool {
    BUSY.get()
}

fn inside([x, y, w, h]: [f32; 4], px: f32, py: f32) -> bool {
    (x..x + w).contains(&px) && (y..y + h).contains(&py)
}

fn input_rect(width: f32) -> [f32; 4] {
    [PAD, INPUT_TOP, width - PAD * 2.0, INPUT_H]
}

fn check_rect(top: f32) -> [f32; 4] {
    [PAD + 8.0, top + 6.0, 24.0, 24.0]
}

fn due_rect(top: f32, width: f32) -> [f32; 4] {
    [width - PAD - 154.0, top + 6.0, 116.0, 24.0]
}

fn delete_rect(top: f32, width: f32) -> [f32; 4] {
    [width - PAD - 30.0, top + 7.0, 22.0, 22.0]
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Style {
    Text,
    Struck,
    Due,
}

// one line ending in "…", laid out once and reused every frame
fn layout(fonts: &Fonts, text: &str, w: f32, style: Style) -> Option<IDWriteTextLayout> {
    type Key = (String, u32, Style);
    thread_local! {
        static CACHE: RefCell<HashMap<Key, IDWriteTextLayout>> = RefCell::default();
        static SIGNS: RefCell<(Option<IDWriteInlineObject>, Option<IDWriteInlineObject>)> =
            const { RefCell::new((None, None)) };
    }
    let key = (text.to_string(), w.to_bits(), style);
    CACHE.with_borrow_mut(|cache| {
        if let Some(found) = cache.get(&key) {
            return Some(found.clone());
        }
        let wide = utf16(text);
        let format = if style == Style::Due {
            &fonts.date
        } else {
            &fonts.label
        };
        let sign = SIGNS.with_borrow_mut(|(date_sign, label_sign)| {
            let slot = if style == Style::Due {
                date_sign
            } else {
                label_sign
            };
            if slot.is_none() {
                *slot = unsafe { fonts.dwrite.CreateEllipsisTrimmingSign(format) }.ok();
            }
            slot.clone()
        })?;
        let made = unsafe {
            let layout = fonts.dwrite.CreateTextLayout(&wide, format, w, ROW).ok()?;
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                ..Default::default()
            };
            let _ = layout.SetTrimming(&trimming, &sign);
            if style == Style::Due {
                let _ = layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING);
            }
            if style == Style::Struck {
                let all = DWRITE_TEXT_RANGE {
                    startPosition: 0,
                    length: wide.len() as u32,
                };
                let _ = layout.SetStrikethrough(true, all);
            }
            layout
        };
        if cache.len() > 128 {
            cache.clear();
        }
        cache.insert(key, made.clone());
        Some(made)
    })
}

fn input_text(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    text: &str,
    (caret, anchor): (usize, usize),
    [x, y, w, h]: [f32; 4],
    alpha: f32,
) {
    let Some(l) = layout(fonts, text, 4000.0, Style::Text) else {
        return;
    };
    let x_at = |byte: usize| {
        let pos = text[..byte].encode_utf16().count() as u32;
        let (mut px, mut py) = (0.0, 0.0);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            let _ = l.HitTestTextPosition(pos, false, &mut px, &mut py, &mut m);
        }
        px
    };
    let cx = x_at(caret);
    // long text slides left so the cursor stays visible
    let left = x - (cx - (w - 2.0)).max(0.0);
    unsafe {
        let area = D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        target.PushAxisAlignedClip(&area, D2D1_ANTIALIAS_MODE_ALIASED);
        if caret != anchor {
            let (from, to) = (x_at(caret.min(anchor)), x_at(caret.max(anchor)));
            brush.SetColor(&rgba(ACCENT, 0.3 * alpha));
            let mark = rounded(left + from, y + h / 2.0 - 9.0, to - from, 18.0, 2.0);
            target.FillRoundedRectangle(&mark, brush);
        }
        brush.SetColor(&rgba(INK, alpha));
        let origin = Vector2 {
            X: left,
            Y: y + (h - ROW) / 2.0,
        };
        target.DrawTextLayout(origin, &l, brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
        if !HIDE.get() {
            brush.SetColor(&rgba(ACCENT, alpha));
            let bar = rounded(left + cx, y + h / 2.0 - 8.0, 1.5, 16.0, 0.75);
            target.FillRoundedRectangle(&bar, brush);
        }
        target.PopAxisAlignedClip();
    }
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    let fill = |[x, y, w, h]: [f32; 4], radius: f32, color: u32, a: f32| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
        target.FillRoundedRectangle(&rounded(x, y, w, h, radius), brush);
    };
    let outline = |[x, y, w, h]: [f32; 4], radius: f32, color: u32, a: f32| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
        target.DrawRoundedRectangle(&rounded(x, y, w, h, radius), brush, 1.3, None);
    };
    let centered = |s: &str, format: &IDWriteTextFormat, color: u32, a: f32, r: [f32; 4]| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
        let area = D2D_RECT_F {
            left: r[0],
            top: r[1],
            right: r[0] + r[2],
            bottom: r[1] + r[3],
        };
        target.DrawText(
            &utf16(s),
            format,
            &area,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    };
    let line = |s: &str, style: Style, color: u32, a: f32, [x, y, w, h]: [f32; 4]| {
        if let Some(layout) = layout(fonts, s, w, style) {
            unsafe {
                brush.SetColor(&rgba(color, a * alpha));
                let origin = Vector2 {
                    X: x,
                    Y: y + (h - ROW) / 2.0,
                };
                target.DrawTextLayout(origin, &layout, brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
        }
    };
    let (mx, my) = fx::mouse_pos();
    let right = width - PAD;
    let (today, minute_now) = now();
    let now_mins = today * 1440 + minute_now;
    let hour12 = crate::prefs::read(|p| p.hour12);

    STATE.with_borrow_mut(|s| {
        let (total, done_count) = s.animate();

        // ---- input ----
        let input = input_rect(width);
        fill(input, 16.0, SURFACE, 1.0);
        fx::zone(input).glow(target, brush, 16.0, alpha);
        let area = [input[0] + 16.0, input[1], input[2] - 32.0, input[3]];
        if s.focus == Focus::New {
            input_text(
                target,
                brush,
                fonts,
                &s.draft,
                (s.caret, s.anchor),
                area,
                alpha,
            );
        } else if !s.draft.is_empty() {
            line(&s.draft, Style::Text, INK, 1.0, area);
        }
        if s.draft.is_empty() {
            let hint = [area[0] + 5.0, area[1], area[2] - 5.0, area[3]];
            line("Add a task", Style::Text, MUTED, 0.7, hint);
        }

        // ---- list ----
        let bottom = LIST_TOP + ROW * SHOWN as f32;
        unsafe {
            let clip = D2D_RECT_F {
                left: 0.0,
                top: LIST_TOP,
                right: width,
                bottom,
            };
            target.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
        }
        for sprite in s.sprites.values() {
            let top = LIST_TOP + sprite.y - s.shown_scroll;
            if top + ROW <= LIST_TOP || top >= bottom {
                continue;
            }
            let a = sprite.show;
            // new rows come in from the left, removed ones leave to the right
            let dx = (1.0 - a) * if sprite.leaving { 36.0 } else { -18.0 };
            let live = !sprite.leaving;
            let settled = live && dx.abs() < 0.5;
            let row = [PAD + dx, top, right - PAD, ROW];
            match &sprite.item {
                Item::Empty(all_done) => {
                    let (tint, glyph, title, hint) = if *all_done {
                        (MINT, "\u{E73E}", "All clear", "Enjoy the rest of your day")
                    } else {
                        (
                            ACCENT,
                            "\u{E9D5}",
                            "Nothing to do yet",
                            "Add a date or time at the end, or try one of these",
                        )
                    };
                    let badge = [width / 2.0 - 22.0 + dx, top + 14.0, 44.0, 44.0];
                    fill(badge, 22.0, tint, 0.14 * a);
                    centered(glyph, &fonts.icon_centered, tint, a, badge);
                    centered(
                        title,
                        &fonts.body,
                        INK,
                        a,
                        [PAD + dx, top + 66.0, right - PAD, 20.0],
                    );
                    centered(
                        hint,
                        &fonts.mini_label,
                        MUTED,
                        a,
                        [PAD + dx, top + 86.0, right - PAD, 16.0],
                    );
                    if !*all_done {
                        for (i, example) in EXAMPLES.into_iter().enumerate() {
                            let [x, _, w, h] = chip_rect(i, width);
                            let rect = [x + dx, top + 116.0, w, h];
                            fill(rect, 14.0, SURFACE, a);
                            if settled {
                                fx::zone(rect).glow(target, brush, 14.0, alpha);
                            }
                            let color = if inside(rect, mx, my) { INK } else { MUTED };
                            centered(example, &fonts.mini_label, color, a, rect);
                        }
                    }
                }
                Item::Header(count) => {
                    if settled {
                        fx::zone(row).glow(target, brush, 12.0, alpha);
                    }
                    let chevron = if s.show_done { "\u{E70D}" } else { "\u{E76C}" };
                    centered(
                        chevron,
                        &fonts.icon_centered,
                        MUTED,
                        a,
                        [PAD + 10.0 + dx, top + 8.0, 20.0, 20.0],
                    );
                    let label = format!("Done ({count})");
                    let area = [TEXT_X + dx, top, right - TEXT_X, ROW];
                    line(&label, Style::Text, MUTED, a, area);
                }
                Item::Task {
                    id,
                    text,
                    done,
                    due,
                } => {
                    let editing = s.focus == Focus::Task(*id);
                    let over = live && my >= LIST_TOP && my < bottom && inside(row, mx, my);
                    if settled {
                        fx::zone(row);
                    }
                    if over || editing {
                        fill([row[0], top + 1.0, row[2], ROW - 2.0], 12.0, SURFACE, a);
                    }

                    // checkbox pops as it fills
                    let t = sprite.tick;
                    let grow = (t * PI).sin() * 2.0;
                    let check = [
                        PAD + 10.0 + dx - grow,
                        top + 8.0 - grow,
                        20.0 + grow * 2.0,
                        20.0 + grow * 2.0,
                    ];
                    let ticking = live && inside(check_rect(top), mx, my);
                    if settled {
                        fx::zone(check_rect(top));
                    }
                    if ticking {
                        fill(check, 7.0, ACCENT, 0.22 * a);
                    }
                    let late = !*done && *due != 0 && *due <= now_mins;
                    let ring = if ticking {
                        ACCENT
                    } else if late {
                        CORAL
                    } else {
                        MUTED
                    };
                    outline(check, 7.0, ring, (1.0 - t) * a);
                    fill(check, 7.0, MINT, t * a);
                    if t > 0.05 {
                        let (cx, cy) = (PAD + 20.0 + dx, top + 18.0);
                        let point = |x: f32, y: f32| Vector2 {
                            X: cx + x,
                            Y: cy + y,
                        };
                        unsafe {
                            brush.SetColor(&rgba(DARK, t * a * alpha));
                            target.DrawLine(point(-4.5, 0.0), point(-1.5, 3.0), brush, 1.8, None);
                            target.DrawLine(point(-1.5, 3.0), point(4.5, -3.5), brush, 1.8, None);
                        }
                    }

                    let end = if *due != 0 {
                        right - 164.0
                    } else {
                        right - 36.0
                    };
                    let area = [TEXT_X + dx, top, end - TEXT_X, ROW];
                    if editing {
                        input_text(
                            target,
                            brush,
                            fonts,
                            &s.edit,
                            (s.caret, s.anchor),
                            area,
                            alpha,
                        );
                    } else if *done {
                        line(text, Style::Struck, MUTED, a, area);
                    } else {
                        line(text, Style::Text, INK, a, area);
                    }

                    if *due != 0 && !editing {
                        let [x, y, w, h] = due_rect(top, width);
                        let (label, color) = due_label(*due, *done, (today, minute_now), hour12);
                        // hover the date to remove it
                        let remove = live && inside([x, y, w, h], mx, my);
                        if settled {
                            fx::zone([x, y, w, h]);
                        }
                        let (label, color) = if remove {
                            ("Remove date".to_string(), ACCENT)
                        } else {
                            (label, color)
                        };
                        line(&label, Style::Due, color, a, [x + dx, top, w, ROW]);
                    }

                    if over {
                        let delete = delete_rect(top, width);
                        fx::zone(delete).glow(target, brush, 11.0, alpha);
                        centered("\u{E711}", &fonts.icon_centered, MUTED, a, delete);
                    }
                }
            }
        }
        unsafe { target.PopAxisAlignedClip() };

        // scrollbar
        if total > SHOWN {
            let track = ROW * SHOWN as f32;
            let thumb = track * SHOWN as f32 / total as f32;
            let at = s.shown_scroll / (ROW * (total - SHOWN) as f32);
            fill(
                [
                    width - 9.0,
                    LIST_TOP + (track - thumb) * at.clamp(0.0, 1.0),
                    3.0,
                    thumb,
                ],
                1.5,
                0xFFFFFF,
                0.18,
            );
        }

        // progress
        if !s.tasks.is_empty() {
            let w = right - PAD - 72.0;
            fill([PAD + 4.0, FOOT + 3.0, w, 5.0], 2.5, 0xFFFFFF, 0.08);
            if s.bar > 0.001 {
                fill(
                    [PAD + 4.0, FOOT + 3.0, (w * s.bar).max(5.0), 5.0],
                    2.5,
                    MINT,
                    1.0,
                );
            }
            let count = format!("{done_count} of {}", s.tasks.len());
            centered(
                &count,
                &fonts.mini_label,
                MUTED,
                1.0,
                [right - 60.0, FOOT - 4.0, 60.0, 18.0],
            );
        }
    });
}

pub fn click(x: f32, y: f32, width: f32) {
    STATE.with_borrow_mut(|s| {
        // what's under the mouse, read before anything moves
        let at = y - LIST_TOP + s.shown_scroll;
        let in_list = (LIST_TOP..LIST_TOP + ROW * SHOWN as f32).contains(&y)
            && (PAD..width - PAD).contains(&x);
        let hit = in_list
            .then(|| s.lines().into_iter().nth((at / ROW) as usize))
            .flatten();
        let top = LIST_TOP + (at / ROW).floor() * ROW - s.shown_scroll;
        s.commit();
        if inside(input_rect(width), x, y) {
            s.focus = Focus::New;
            s.end_caret();
            return;
        }
        // an example fills the input, Enter adds it
        if s.tasks.is_empty()
            && let Some(i) = (0..EXAMPLES.len()).find(|&i| inside(chip_rect(i, width), x, y))
        {
            s.draft = EXAMPLES[i].to_string();
            s.focus = Focus::New;
            s.end_caret();
            return;
        }
        match hit {
            Some(Item::Task { id, .. }) if inside(check_rect(top), x, y) => s.toggle(id),
            Some(Item::Task { id, .. }) if inside(delete_rect(top, width), x, y) => {
                s.tasks.retain(|t| t.id != id);
                s.dismiss_alert(id);
                s.save();
                s.arm();
            }
            Some(Item::Task { id, due, .. }) if due != 0 && inside(due_rect(top, width), x, y) => {
                if let Some(task) = s.tasks.iter_mut().find(|t| t.id == id) {
                    task.due = 0;
                    task.pinged = 0;
                }
                s.save();
                s.arm();
            }
            Some(Item::Task { id, text, .. }) => {
                s.edit = text.to_string();
                s.focus = Focus::Task(id);
                s.end_caret();
            }
            Some(Item::Header(_)) => s.show_done = !s.show_done,
            _ => {}
        }
    });
}

pub fn editing() -> bool {
    STATE.with_borrow(|s| s.focus != Focus::Nothing)
}

// The panel closed or you went somewhere else
pub fn finish() {
    STATE.with_borrow_mut(State::commit);
}

pub fn key(c: char) -> bool {
    STATE.with_borrow_mut(|s| {
        if s.focus == Focus::Nothing {
            return false;
        }
        match c {
            // adding keeps the cursor there, for the next one
            '\r' if s.focus == Focus::New => s.add(),
            '\r' => s.commit(),
            '\u{1b}' => {
                if s.focus == Focus::New {
                    s.draft.clear();
                }
                s.focus = Focus::Nothing;
            }
            // Ctrl+A
            '\u{1}' => (s.anchor, s.caret) = (0, s.current().len()),
            // Ctrl+C, Ctrl+X
            '\u{3}' | '\u{18}' => {
                let (a, b) = s.selection();
                if a != b {
                    clipboard::copy(&s.current()[a..b]);
                    if c == '\u{18}' {
                        s.insert("");
                    }
                }
            }
            // Ctrl+V
            '\u{16}' => {
                let pasted = clipboard::read_text().unwrap_or_default();
                s.insert(
                    &pasted
                        .replace("\r\n", " ")
                        .replace(|c: char| c.is_control(), " "),
                );
            }
            // Backspace, Ctrl+Backspace
            '\u{8}' | '\u{7f}' => {
                if s.caret == s.anchor {
                    let text = s.current();
                    s.anchor = if c == '\u{8}' {
                        prev(text, s.caret)
                    } else {
                        let head = text[..s.caret].trim_end();
                        head.rfind(char::is_whitespace)
                            .map_or(0, |i| after(head, i))
                    };
                }
                s.insert("");
            }
            c if !c.is_control() => s.insert(c.encode_utf8(&mut [0; 4])),
            _ => return false,
        }
        true
    })
}

// arrows, Home, End and Delete
pub fn keydown(vk: u32) -> bool {
    STATE.with_borrow_mut(|s| {
        if s.focus == Focus::Nothing {
            return false;
        }
        let select = unsafe { GetKeyState(i32::from(VK_SHIFT.0)) < 0 };
        let (a, b) = s.selection();
        let text = s.current();
        let to = match VIRTUAL_KEY(vk as u16) {
            VK_LEFT if a != b && !select => a,
            VK_RIGHT if a != b && !select => b,
            VK_LEFT => prev(text, s.caret),
            VK_RIGHT => after(text, s.caret),
            VK_HOME => 0,
            VK_END => text.len(),
            VK_DELETE => {
                if a == b {
                    s.anchor = after(text, s.caret);
                }
                s.insert("");
                return true;
            }
            _ => return false,
        };
        s.caret = to;
        if !select {
            s.anchor = to;
        }
        true
    })
}

pub fn scroll(down: bool) {
    STATE.with_borrow_mut(|s| {
        let max = s.lines().len().saturating_sub(SHOWN);
        s.scroll = if down {
            (s.scroll + 1).min(max)
        } else {
            s.scroll.min(max).saturating_sub(1)
        };
    });
}
