use crate::{
    fx,
    ui::{Fonts, rgba, rounded, utf16},
};
use std::{cell::RefCell, fs, path::PathBuf, time::Instant};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
        },
        System::{DataExchange::*, Memory::*},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::BOOL,
};
use windows_numerics::Vector2;

pub const WM_NOTES: u32 = WM_APP + 20;
pub const CARET: usize = 0x4E07; // timer id
pub const SAVE: usize = 0x4E08; // debounced save timer id

const PAD: f32 = 16.0;
const LIST_W: f32 = 180.0;
const ROW_Y: f32 = 152.0;
const STEP: f32 = 46.0;
const ROWS: usize = 4;
const PAPER_X: f32 = PAD + LIST_W + 8.0;
const TX: f32 = PAPER_X + 14.0;
const TY: f32 = 150.0;
const TH: f32 = 178.0;
const MOVE_MS: f32 = 260.0;

const ACCENT: u32 = 0xFFC4A3;
const INK: u32 = 0xFFF6FA;
const SUB: u32 = 0x9C93AD;
const SURFACE: u32 = 0x2B2635;
const COLORS: [u32; 4] = [0xFFC4A3, 0xFFE599, 0xB5F2D0, 0xD9C6FF];

#[derive(Clone)]
struct Note {
    id: u64,
    pinned: bool,
    text: String,
}

struct Anim {
    at: Instant,
    from: Vec<(u64, usize)>,
    ghost: Option<(Note, usize)>,
}

#[derive(Default)]
struct State {
    owner: isize,
    notes: Vec<Note>,
    next: u64,
    cur: u64, // 0 = blank draft, created on first keystroke
    query: String,
    searching: bool,
    caret: usize, // byte offsets
    anchor: usize,
    undo: Vec<(String, usize)>,
    redo: Vec<(String, usize)>,
    typed: Option<Instant>,
    top: usize,
    scroll: f32,
    follow: bool,
    dragging: bool,
    hide_caret: bool,
    anim: Option<Anim>,
    trash: Option<(Note, Instant)>,
    layout: Option<IDWriteTextLayout>,
    layout_key: Option<(u64, u32)>,
    layout_height: f32,
    layout_dirty: bool,
    dir_ready: bool,
    dirty: bool,
    qcaret: usize,
    qanchor: usize,
    changed: Option<Instant>,
    last: u64, // the note edited most recently
    preview: Option<Option<String>>, // cached first line of latest note
}

thread_local!(static S: RefCell<State> = RefCell::default());

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    S.with_borrow_mut(f)
}

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"Belovyn\notes.dat"))
}

fn u16_at(s: &str, byte: usize) -> u32 {
    s[..byte].encode_utf16().count() as u32
}

fn byte_at(s: &str, units: u32) -> usize {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        if n >= units {
            return i;
        }
        n += c.len_utf16() as u32;
    }
    s.len()
}

fn prev(s: &str, i: usize) -> usize {
    s[..i].char_indices().next_back().map_or(0, |c| c.0)
}

fn after(s: &str, i: usize) -> usize {
    s[i..].chars().next().map_or(i, |c| i + c.len_utf8())
}

fn shift() -> bool {
    unsafe { GetKeyState(i32::from(VK_SHIFT.0)) < 0 }
}

impl State {
    fn current_text(&self) -> &str {
        self.notes
            .iter()
            .find(|n| n.id == self.cur)
            .map_or("", |n| n.text.as_str())
    }

    fn text(&self) -> String {
        self.current_text().to_owned()
    }

    fn visible(&self) -> Vec<&Note> {
        if self.query.is_empty() {
            return self.notes.iter().collect();
        }
        let q = self.query.to_lowercase();
        self.notes
            .iter()
            .filter(|n| n.text.to_lowercase().contains(&q))
            .collect()
    }

    fn positions(&self) -> Vec<(u64, usize)> {
        self.visible()
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id, i))
            .collect()
    }

    fn animate_from(&mut self, from: Vec<(u64, usize)>, ghost: Option<(Note, usize)>) {
        if ghost.is_some() || from != self.positions() {
            self.anim = Some(Anim {
                at: Instant::now(),
                from,
                ghost,
            });
        }
    }

    fn sort(&mut self) {
        self.notes.sort_by_key(|n| !n.pinned);
        self.preview = None;
    }

    fn arm_caret(&self) {
        if self.owner != 0 {
            unsafe {
                let _ = SetTimer(Some(HWND(self.owner as *mut _)), CARET, 530, None);
            }
        }
    }

    fn schedule_save(&mut self) {
        self.dirty = true;
        (self.changed, self.last) = (Some(Instant::now()), self.cur);
        self.preview = None;
        if self.owner != 0 {
            unsafe {
                let _ = SetTimer(Some(HWND(self.owner as *mut _)), SAVE, 450, None);
            }
        }
    }

    fn persist(&mut self) {
        if self.owner != 0 {
            unsafe {
                let _ = KillTimer(Some(HWND(self.owner as *mut _)), SAVE);
            }
        }
        self.dirty = false;
        let Some(path) = file() else { return };
        if !self.dir_ready {
            if let Some(folder) = path.parent() {
                let _ = fs::create_dir_all(folder);
            }
            self.dir_ready = true;
        }
        let records: Vec<String> = self
            .notes
            .iter()
            .filter(|n| !n.text.trim().is_empty())
            .map(|n| format!("{}{}", u8::from(n.pinned), n.text))
            .collect();
        let _ = fs::write(path, records.join("\0"));
    }

    fn query_selection(&self) -> (usize, usize) {
        (self.qcaret.min(self.qanchor), self.qcaret.max(self.qanchor))
    }

    fn clear_query(&mut self) {
        self.query.clear();
        (self.qcaret, self.qanchor, self.top) = (0, 0, 0);
    }

    fn type_query(&mut self, new: &str) {
        let (a, b) = self.query_selection();
        self.query.replace_range(a..b, new);
        self.qcaret = a + new.len();
        (self.qanchor, self.top) = (self.qcaret, 0);
    }

    fn search_key(&mut self, c: char) {
        let (a, b) = self.query_selection();
        match c {
            '\u{1}' => (self.qanchor, self.qcaret) = (0, self.query.len()),
            '\u{3}' | '\u{18}' => {
                if a != b {
                    copy(self.owner, &self.query[a..b]);
                    if c == '\u{18}' {
                        self.type_query("");
                    }
                }
            }
            '\u{16}' => {
                if let Some(t) = paste(self.owner) {
                    self.type_query(&t.replace('\n', " "));
                }
            }
            '\u{8}' | '\u{7f}' => {
                if a == b {
                    self.qanchor = if c == '\u{8}' {
                        prev(&self.query, self.qcaret)
                    } else {
                        let head = self.query[..self.qcaret].trim_end();
                        head.rfind(char::is_whitespace)
                            .map_or(0, |i| after(head, i))
                    };
                }
                self.type_query("");
            }
            '\r' => {
                if let Some(id) = self.visible().first().map(|n| n.id) {
                    self.open(id);
                }
            }
            _ if !c.is_control() => self.type_query(c.encode_utf8(&mut [0; 4])),
            _ => {}
        }
    }

    fn search_keydown(&mut self, vk: u32) -> bool {
        let (a, b) = self.query_selection();
        let select = shift();
        let to = match VIRTUAL_KEY(vk as u16) {
            VK_LEFT if a != b && !select => a,
            VK_RIGHT if a != b && !select => b,
            VK_LEFT => prev(&self.query, self.qcaret),
            VK_RIGHT => after(&self.query, self.qcaret),
            VK_HOME => 0,
            VK_END => self.query.len(),
            VK_DELETE => {
                if a == b {
                    self.qanchor = after(&self.query, self.qcaret);
                }
                self.type_query("");
                return true;
            }
            _ => return false,
        };
        self.qcaret = to;
        if !select {
            self.qanchor = to;
        }
        self.hide_caret = false;
        true
    }

    fn open(&mut self, id: u64) {
        self.notes
            .retain(|n| n.id == id || !n.text.trim().is_empty());
        self.preview = None;
        self.cur = id;
        self.caret = self.current_text().len();
        self.anchor = self.caret;
        self.undo.clear();
        self.redo.clear();
        self.scroll = 0.0;
        self.follow = true;
        self.searching = false;
        self.layout_dirty = true;
    }

    fn put(&mut self, text: String, caret: usize) {
        if self.cur == 0 {
            if text.is_empty() {
                return;
            }
            self.next += 1;
            self.cur = self.next;
            self.notes.insert(
                0,
                Note {
                    id: self.cur,
                    pinned: false,
                    text: String::new(),
                },
            );
        }
        let from = self.positions();
        if let Some(i) = self.notes.iter().position(|n| n.id == self.cur) {
            let mut note = self.notes.remove(i);
            note.text = text;
            self.notes.insert(0, note);
            self.sort();
        }
        self.layout_dirty = true;
        self.animate_from(from, None);
        (self.caret, self.anchor, self.follow) = (caret, caret, true);
        self.schedule_save();
    }

    fn selection(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    fn snapshot(&mut self) {
        self.undo.push((self.text(), self.caret));
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn replace(&mut self, new: &str) {
        let (a, b) = self.selection();
        let mut text = self.text();
        text.replace_range(a..b, new);
        self.put(text, a + new.len());
    }

    fn history(&mut self, redo: bool) {
        let step = if redo {
            self.redo.pop()
        } else {
            self.undo.pop()
        };
        let Some((text, caret)) = step else { return };
        let now = (self.text(), self.caret);
        if redo {
            self.undo.push(now)
        } else {
            self.redo.push(now)
        }
        self.put(text, caret);
    }

    fn move_to(&mut self, to: usize) {
        self.caret = to;
        if !shift() {
            self.anchor = to;
        }
        (self.follow, self.typed, self.hide_caret) = (true, None, false);
    }

    fn point(&self, x: f32, y: f32) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        let (mut trail, mut inside) = (BOOL(0), BOOL(0));
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        unsafe {
            layout
                .HitTestPoint(x, y, &mut trail, &mut inside, &mut m)
                .ok()?
        };
        let text = self.text();
        let at = byte_at(&text, m.textPosition);
        if !trail.as_bool() || text[at..].starts_with('\n') {
            return Some(at);
        }
        Some(byte_at(&text, m.textPosition + m.length))
    }

    fn caret_box(&self, text: &str) -> (f32, f32, f32) {
        let (mut x, mut y) = (0.0, 0.0);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        if let Some(l) = &self.layout {
            unsafe {
                let _ =
                    l.HitTestTextPosition(u16_at(text, self.caret), false, &mut x, &mut y, &mut m);
            }
        }
        (x, y, m.height.max(18.0))
    }
}

pub fn start(owner: HWND) {
    with(|s| {
        s.owner = owner.0 as isize;
        let Some(data) = file().and_then(|p| fs::read_to_string(p).ok()) else {
            return;
        };
        for r in data.split('\0').filter(|r| r.len() > 1) {
            s.next += 1;
            s.notes.push(Note {
                id: s.next,
                pinned: r.starts_with('1'),
                text: r[1..].replace("\r\n", "\n"),
            });
        }
    });
}

pub fn enter() {
    with(|s| {
        s.clear_query();
        let id = s.notes.first().map_or(0, |n| n.id);
        s.open(id);
        s.arm_caret();
    });
}

pub fn flush() -> bool {
    with(|s| {
        if s.dirty {
            s.persist();
            true
        } else {
            false
        }
    })
}

pub fn finish() {
    with(|s| {
        s.notes.retain(|n| !n.text.trim().is_empty());
        if s.dirty {
            s.persist();
        }
        s.dragging = false;
    });
}

pub fn blink() {
    with(|s| s.hide_caret = !s.hide_caret);
}

pub fn animating() -> bool {
    with(|s| {
        s.anim
            .as_ref()
            .is_some_and(|a| a.at.elapsed().as_millis() < 300)
    })
}

fn copy(owner: isize, text: &str) {
    let wide: Vec<u16> = text
        .replace('\n', "\r\n")
        .encode_utf16()
        .chain([0])
        .collect();
    unsafe {
        if OpenClipboard(Some(HWND(owner as *mut _))).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) {
            let to = GlobalLock(mem).cast::<u16>();
            if !to.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), to, wide.len());
                let _ = GlobalUnlock(mem);
                let _ = SetClipboardData(13, Some(HANDLE(mem.0))); // CF_UNICODETEXT
            }
        }
        let _ = CloseClipboard();
    }
}

fn paste(owner: isize) -> Option<String> {
    unsafe {
        OpenClipboard(Some(HWND(owner as *mut _))).ok()?;
        let text = GetClipboardData(13).ok().and_then(|h| {
            let mem = HGLOBAL(h.0);
            let from = GlobalLock(mem).cast::<u16>();
            if from.is_null() {
                return None;
            }
            let mut len = 0;
            while *from.add(len) != 0 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(from, len));
            let _ = GlobalUnlock(mem);
            Some(s.replace("\r\n", "\n").replace('\0', ""))
        });
        let _ = CloseClipboard();
        text
    }
}

pub fn key(c: char) -> bool {
    with(|s| {
        s.hide_caret = false;
        s.arm_caret();
        match c {
            '\u{e}' => s.open(0), // Ctrl+N
            '\u{6}' => {
                s.searching = true;
                (s.qanchor, s.qcaret) = (0, s.query.len());
            }
            '\u{1b}' => {
                s.clear_query();
                s.searching = false;
            }
            _ if s.searching => s.search_key(c),
            '\u{1}' => (s.anchor, s.caret) = (0, s.text().len()),
            '\u{3}' | '\u{18}' => {
                let (a, b) = s.selection();
                if a != b {
                    copy(s.owner, &s.text()[a..b]);
                    if c == '\u{18}' {
                        s.snapshot();
                        s.replace("");
                    }
                }
            }
            '\u{16}' => {
                if let Some(t) = paste(s.owner) {
                    s.snapshot();
                    s.replace(&t);
                }
            }
            '\u{1a}' => s.history(false),
            '\u{19}' => s.history(true),
            '\u{8}' | '\u{7f}' => {
                let text = s.text();
                if s.caret == s.anchor {
                    s.anchor = if c == '\u{8}' {
                        prev(&text, s.caret)
                    } else {
                        let head = text[..s.caret].trim_end();
                        head.rfind(char::is_whitespace)
                            .map_or(0, |i| after(head, i))
                    };
                }
                s.snapshot();
                s.replace("");
            }
            '\r' => {
                let text = s.text();
                let line = text[..s.caret].rsplit('\n').next().unwrap_or("");
                let bullet = if line.starts_with("- ") { "\n- " } else { "\n" };
                s.snapshot();
                s.replace(bullet);
            }
            _ if c == '\t' || !c.is_control() => {
                // one undo step per word or pause
                if c == ' ' || s.typed.is_none_or(|t| t.elapsed().as_millis() > 800) {
                    s.snapshot();
                }
                s.typed = Some(Instant::now());
                let mut buffer = [0; 4];
                s.replace(if c == '\t' {
                    "    "
                } else {
                    c.encode_utf8(&mut buffer)
                });
            }
            _ => {}
        }
        true
    })
}

pub fn keydown(vk: u32) -> bool {
    with(|s| {
        s.arm_caret();
        if s.searching {
            return s.search_keydown(vk);
        }
        let text = s.text();
        let (x, y, h) = s.caret_box(&text);
        let (a, b) = s.selection();
        let to = match VIRTUAL_KEY(vk as u16) {
            VK_LEFT if a != b && !shift() => Some(a),
            VK_RIGHT if a != b && !shift() => Some(b),
            VK_LEFT => Some(prev(&text, s.caret)),
            VK_RIGHT => Some(after(&text, s.caret)),
            VK_UP => s.point(x, y - h / 2.0),
            VK_DOWN => s.point(x, y + h * 1.5),
            VK_HOME => s.point(0.0, y + h / 2.0),
            VK_END => s.point(10_000.0, y + h / 2.0),
            VK_DELETE => {
                if a == b {
                    s.anchor = after(&text, s.caret);
                }
                s.snapshot();
                s.replace("");
                return true;
            }
            _ => None,
        };
        to.map(|i| s.move_to(i)).is_some()
    })
}

pub fn press(x: f32, y: f32, width: f32) -> bool {
    with(|s| {
        let hit = (PAPER_X..width - PAD).contains(&x) && (TY..TY + TH).contains(&y);
        if hit {
            s.searching = false;
            if let Some(i) = s.point(x - TX, y - TY + s.scroll) {
                s.move_to(i);
                s.dragging = true;
            }
        }
        hit
    })
}

pub fn drag(x: f32, y: f32) -> bool {
    with(|s| {
        if !s.dragging {
            return false;
        }
        let Some(i) = s.point(x - TX, y - TY + s.scroll) else {
            return false;
        };
        (s.caret, s.follow) = (i, true);
        true
    })
}

pub fn click(x: f32, y: f32, width: f32) {
    let right = width - PAD;
    let hit = |r: [f32; 4]| (r[0]..r[0] + r[2]).contains(&x) && (r[1]..r[1] + r[3]).contains(&y);
    with(|s| {
        s.dragging = false;
        s.hide_caret = false;
        if hit([right - 66.0, 88.0, 66.0, 20.0]) {
            s.clear_query();
            s.open(0);
        } else if hit([PAD, 116.0, LIST_W, 28.0]) {
            s.searching = true;
            (s.qcaret, s.qanchor) = (s.query.len(), s.query.len());
        } else if hit([right - 58.0, 122.0, 22.0, 20.0]) {
            let from = s.positions();
            if let Some(n) = s.notes.iter_mut().find(|n| n.id == s.cur) {
                n.pinned = !n.pinned;
            }
            s.sort();
            s.top = 0;
            s.animate_from(from, None);
            s.persist();
        } else if hit([right - 32.0, 122.0, 22.0, 20.0]) {
            let from = s.positions();
            let Some(i) = s.notes.iter().position(|n| n.id == s.cur) else {
                return;
            };
            let row = from.iter().find(|p| p.0 == s.cur).map_or(0, |p| p.1);
            let note = s.notes.remove(i);
            s.trash = Some((note.clone(), Instant::now()));
            let next = s
                .visible()
                .get(row)
                .or(s.visible().last())
                .map_or(0, |n| n.id);
            s.open(next);
            s.animate_from(from, Some((note, row)));
            s.persist();
        } else if s
            .trash
            .as_ref()
            .is_some_and(|t| t.1.elapsed().as_secs() < 5)
            && hit([PAD, 308.0, LIST_W, 30.0])
        {
            let from = s.positions();
            if let Some((note, _)) = s.trash.take() {
                let id = note.id;
                s.notes.insert(0, note);
                s.sort();
                s.open(id);
                s.animate_from(from, None);
                s.persist();
            }
        } else if (PAD..PAD + LIST_W).contains(&x) && y >= ROW_Y {
            let row = s.top + ((y - ROW_Y) / STEP) as usize;
            if let Some(id) = s.visible().get(row).map(|n| n.id) {
                s.open(id);
            }
        }
    });
}

pub fn scroll(down: bool) {
    let (x, _) = fx::mouse_pos();
    with(|s| {
        if x < PAPER_X {
            let max = s.visible().len().saturating_sub(ROWS);
            s.top = if down {
                s.top + 1
            } else {
                s.top.saturating_sub(1)
            }
            .min(max);
        } else {
            s.follow = false;
            s.scroll = (s.scroll + if down { 36.0 } else { -36.0 }).max(0.0);
        }
    });
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    let right = width - PAD;
    let fill = |r: [f32; 4], radius: f32, color: u32, a: f32| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
        target.FillRoundedRectangle(&rounded(r[0], r[1], r[2], r[3], radius), brush);
    };
    let text = |t: &str, f: &IDWriteTextFormat, color: u32, a: f32, r: [f32; 4]| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
        let area = D2D_RECT_F {
            left: r[0],
            top: r[1],
            right: r[0] + r[2],
            bottom: r[1] + r[3],
        };
        let clip = D2D1_DRAW_TEXT_OPTIONS_CLIP;
        target.DrawText(
            &utf16(t),
            f,
            &area,
            brush,
            clip,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    };
    let button = |r: [f32; 4], label: &str, format: &IDWriteTextFormat, bg: u32, ink: u32| {
        let zone = fx::zone(r);
        fill(zone.rect, 8.0, bg, 1.0);
        text(label, format, ink, 1.0, zone.rect);
        zone.glow(target, brush, 8.0, alpha);
    };

    with(|s| {
        // header
        button(
            [PAD, 88.0, 62.0, 20.0],
            "\u{2039} Back",
            &fonts.mini_label,
            SURFACE,
            INK,
        );
        text(
            "Notes",
            &fonts.tile_title,
            INK,
            1.0,
            [PAD + 72.0, 88.0, 60.0, 20.0],
        );
        button(
            [right - 66.0, 88.0, 66.0, 20.0],
            "+ New",
            &fonts.mini_label,
            ACCENT,
            0x1E1B24,
        );

        // search
        let search = fx::zone([PAD, 116.0, LIST_W, 28.0]);
        fill(
            search.rect,
            10.0,
            SURFACE,
            if s.searching { 1.0 } else { 0.6 },
        );
        text(
            "\u{E721}",
            &fonts.icon_centered,
            SUB,
            1.0,
            [PAD + 4.0, 116.0, 24.0, 28.0],
        );
        let (x, w) = (PAD + 32.0, LIST_W - 40.0);
        let measure = |end: usize| {
            if end == 0 {
                return 0.0;
            }
            let mut m = DWRITE_TEXT_METRICS::default();
            let part = utf16(&s.query[..end]);
            unsafe {
                if let Ok(l) = fonts
                    .dwrite
                    .CreateTextLayout(&part, &fonts.label, 2000.0, 28.0)
                {
                    let _ = l.GetMetrics(&mut m);
                }
            }
            m.widthIncludingTrailingWhitespace
        };
        let cx = measure(s.qcaret);
        // long searches slide left so the cursor stays visible
        let left = x - (cx - w + 2.0).max(0.0);
        unsafe {
            let clip = D2D_RECT_F {
                left: x,
                top: 116.0,
                right: x + w,
                bottom: 144.0,
            };
            target.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
        }
        if s.query.is_empty() && !s.searching {
            text("Search notes", &fonts.label, SUB, 1.0, [x, 116.0, w, 28.0]);
        } else {
            let (a, b) = s.query_selection();
            if s.searching && a != b {
                let from = measure(a);
                fill(
                    [left + from, 121.0, measure(b) - from, 18.0],
                    2.0,
                    ACCENT,
                    0.3,
                );
            }
            text(
                &s.query,
                &fonts.label,
                INK,
                1.0,
                [left, 116.0, 2000.0, 28.0],
            );
            if s.searching && !s.hide_caret {
                fill([left + cx, 122.0, 1.5, 16.0], 0.75, ACCENT, 1.0);
            }
        }
        unsafe {
            target.PopAxisAlignedClip();
        }

        // list
        let t = s.anim.as_ref().map_or(1.0, |a| {
            if crate::prefs::read(|p| p.animations) {
                (a.at.elapsed().as_secs_f32() * 1000.0 / MOVE_MS).min(1.0)
            } else {
                1.0
            }
        });
        if t >= 1.0 && s.anim.is_some() {
            s.anim = None;
        }
        let ease = 1.0 - (1.0 - t).powi(3);
        let row = |n: &Note, y: f32, x: f32, a: f32| {
            let selected = n.id == s.cur;
            fill(
                [x, y, LIST_W, 42.0],
                10.0,
                SURFACE,
                a * if selected { 1.0 } else { 0.45 },
            );
            let color = COLORS[n.id as usize % COLORS.len()];
            fill([x + 7.0, y + 10.0, 3.0, 22.0], 1.5, color, a);
            let mut lines = n.text.lines().filter(|l| !l.trim().is_empty());
            let title = lines.next().unwrap_or("New note");
            let preview = lines.next().unwrap_or("No additional text");
            text(
                title,
                &fonts.tile_title,
                INK,
                a,
                [x + 18.0, y + 5.0, LIST_W - 44.0, 17.0],
            );
            text(
                preview,
                &fonts.tile_sub,
                SUB,
                a,
                [x + 18.0, y + 22.0, LIST_W - 28.0, 15.0],
            );
            if n.pinned {
                text(
                    "\u{E840}",
                    &fonts.icon_centered,
                    color,
                    a,
                    [x + LIST_W - 24.0, y + 4.0, 18.0, 18.0],
                );
            }
        };
        let list = s.visible();
        if list.is_empty() {
            let hint = if s.query.is_empty() {
                "No notes yet"
            } else {
                "No matches"
            };
            text(hint, &fonts.body, SUB, 1.0, [PAD, ROW_Y, LIST_W, 42.0]);
        }
        for (i, n) in list.iter().enumerate().skip(s.top).take(ROWS) {
            let target_y = ROW_Y + STEP * (i - s.top) as f32;
            let old = s
                .anim
                .as_ref()
                .and_then(|a| a.from.iter().find(|p| p.0 == n.id));
            let y = old.map_or(target_y, |p| {
                let from = ROW_Y + STEP * (p.1 as f32 - s.top as f32);
                from + (target_y - from) * ease
            });
            let zone = fx::zone([PAD, y, LIST_W, 42.0]);
            row(n, y, PAD, 1.0);
            zone.glow(target, brush, 10.0, alpha);
        }
        // deleted row slides away
        if let Some((n, i)) = s.anim.as_ref().and_then(|a| a.ghost.as_ref()) {
            if t < 1.0 {
                let y = ROW_Y + STEP * i.saturating_sub(s.top) as f32;
                row(n, y, PAD - 40.0 * ease, 1.0 - ease);
            }
        }
        if s.trash
            .as_ref()
            .is_some_and(|x| x.1.elapsed().as_secs() < 5)
        {
            button(
                [PAD, 308.0, LIST_W, 30.0],
                "Note deleted  \u{00B7}  Undo",
                &fonts.mini_label,
                0x46405A,
                INK,
            );
        }

        // paper
        let paper_w = right - PAPER_X;
        fill([PAPER_X, 116.0, paper_w, 222.0], 14.0, SURFACE, 0.6);
        let body = s.text();
        let words = body.split_whitespace().count();
        let status = if words == 0 {
            "New note".into()
        } else if s.dirty {
            format!("{words} words  \u{00B7}  Saving\u{2026}")
        } else {
            format!("{words} words  \u{00B7}  Saved")
        };
        text(&status, &fonts.tile_sub, SUB, 1.0, [TX, 122.0, 160.0, 20.0]);
        if let Some(n) = s.notes.iter().find(|n| n.id == s.cur) {
            let (bg, ink) = if n.pinned {
                (ACCENT, 0x1E1B24)
            } else {
                (SURFACE, INK)
            };
            button(
                [right - 58.0, 122.0, 22.0, 20.0],
                "\u{E718}",
                &fonts.icon_centered,
                bg,
                ink,
            );
            button(
                [right - 32.0, 122.0, 22.0, 20.0],
                "\u{E74D}",
                &fonts.icon_centered,
                SURFACE,
                INK,
            );
        }

        let w = (right - 14.0 - TX).max(1.0);
        let key = (s.cur, w.to_bits());
        if s.layout_dirty || s.layout_key != Some(key) || s.layout.is_none() {
            let wide = utf16(&body);
            let made = unsafe {
                fonts
                    .dwrite
                    .CreateTextLayout(&wide, &fonts.label, w, 10_000.0)
                    .ok()
            };
            if let Some(l) = &made {
                let mut size = DWRITE_TEXT_METRICS::default();
                unsafe {
                    let _ = l.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
                    let _ = l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                    let _ = l.GetMetrics(&mut size);
                }
                s.layout_height = size.height;
            } else {
                s.layout_height = 0.0;
            }
            s.layout = made;
            s.layout_key = Some(key);
            s.layout_dirty = false;
        }
        let Some(layout) = s.layout.clone() else {
            return;
        };
        let (cx, cy, ch) = s.caret_box(&body);
        if s.follow {
            s.scroll = s.scroll.min(cy).max(cy + ch - TH);
        }
        s.scroll = s
            .scroll
            .clamp(0.0, (s.layout_height.max(cy + ch) - TH).max(0.0));
        let top = TY - s.scroll;

        unsafe {
            let clip = D2D_RECT_F {
                left: TX - 2.0,
                top: TY,
                right: TX + w + 2.0,
                bottom: TY + TH,
            };
            target.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
            let (a, b) = s.selection();
            if a != b {
                let mut boxes = [DWRITE_HIT_TEST_METRICS::default(); 64];
                let mut count = 0;
                let start = u16_at(&body, a);
                let len = u16_at(&body, b) - start;
                if layout
                    .HitTestTextRange(start, len, TX, top, Some(&mut boxes), &mut count)
                    .is_ok()
                {
                    for m in &boxes[..count as usize] {
                        fill(
                            [m.left, m.top, m.width.max(4.0), m.height],
                            2.0,
                            ACCENT,
                            0.3,
                        );
                    }
                }
            }
            if body.is_empty() {
                text(
                    "Start typing...",
                    &fonts.label,
                    SUB,
                    0.7,
                    [TX + 4.0, top, w, ch],
                );
            }
            brush.SetColor(&rgba(INK, alpha));
            let origin = Vector2 { X: TX, Y: top };
            target.DrawTextLayout(origin, &layout, brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
            if !s.searching && !s.hide_caret {
                fill([TX + cx, top + cy + 2.0, 1.5, ch - 4.0], 0.75, ACCENT, 1.0);
            }
            target.PopAxisAlignedClip();
        }
    });
}

pub fn changed() -> Option<Instant> {
    with(|s| s.changed)
}

fn fill_preview(s: &mut State) {
    if s.preview.is_none() {
        let value = s
            .notes
            .iter()
            .find(|n| n.id == s.last)
            .or(s.notes.first())
            .and_then(|n| Some(crate::clipboard::first_line(&n.text)).filter(|t| !t.is_empty()));
        s.preview = Some(value);
    }
}

pub fn latest() -> Option<String> {
    with(|s| {
        fill_preview(s);
        s.preview.as_ref().and_then(|p| p.clone())
    })
}

pub fn has_latest() -> bool {
    with(|s| {
        fill_preview(s);
        s.preview.as_ref().is_some_and(Option::is_some)
    })
}

pub fn open_latest() {
    enter();
    with(|s| {
        if s.notes.iter().any(|n| n.id == s.last) {
            s.open(s.last);
        }
    });
}
