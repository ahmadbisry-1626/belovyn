use crate::{
    fx,
    ui::{Fonts, rgba, rounded, utf16},
};
use std::{
    cell::{Cell, RefCell},
    fs,
    path::PathBuf,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dwm::*,
            Gdi::*,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::EM_SETMARGINS, HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::SetFocus,
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

pub const WM_NOTES: u32 = WM_APP + 20;
const PAD: f32 = 16.0;
const GAP: f32 = 8.0;
const TOP: f32 = 114.0;
const CARD_H: f32 = 134.0;
const COLS: usize = 3;
const PER_PAGE: usize = 3;

const ACCENT: u32 = 0xFFC4A3;
const INK_DARK: u32 = 0x1E1B24;
const INK_SOFT: u32 = 0x4A4354; // body text on paper
const INK_MAIN: u32 = 0xFFF6FA;
const INK_SUB: u32 = 0xC8C0D6;
const CHIP_BG: u32 = 0x2B2635;
const BLUSH: u32 = 0xF0708F;

// Sticky paper: peach, butter, mint, lilac
const PAPER: [u32; 4] = [0xFFC4A3, 0xFFE599, 0xB5F2D0, 0xD9C6FF];

// Win32 COLORREF memakai format 0x00BBGGRR
const BACK: COLORREF = COLORREF(0x241B1E); // #1E1B24
const TEXT: COLORREF = COLORREF(0xFAF6FF); // #FFF6FA

struct Note {
    id: u64,
    pinned: bool,
    text: String,
}

thread_local! {
    static NOTES: RefCell<Vec<Note>> = const { RefCell::new(Vec::new()) };
    static PAGE: Cell<usize> = const { Cell::new(0) };
    static NEXT: Cell<u64> = const { Cell::new(1) };
    static OWNER: Cell<isize> = const { Cell::new(0) };
    static EDITOR: Cell<isize> = const { Cell::new(0) };
    static EDIT: Cell<isize> = const { Cell::new(0) };
    static CURRENT: Cell<u64> = const { Cell::new(0) };
    static PAINT: Cell<(isize, isize)> = const { Cell::new((0, 0)) };
}

fn handle(value: isize) -> HWND {
    HWND(value as *mut _)
}

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"Belovyn\notes.dat"))
}

fn next_id() -> u64 {
    let id = NEXT.get();
    NEXT.set(id + 1);
    id
}

fn persist(notes: &[Note]) {
    let Some(path) = file() else { return };
    if let Some(folder) = path.parent() {
        let _ = fs::create_dir_all(folder);
    }
    let records: Vec<String> = notes
        .iter()
        .filter(|n| !n.text.trim().is_empty())
        .map(|n| format!("{}{}", u8::from(n.pinned), n.text))
        .collect();
    let _ = fs::write(path, records.join("\0"));
}

fn sort(notes: &mut [Note]) {
    notes.sort_by_key(|n| !n.pinned);
}

fn redraw() {
    unsafe {
        let _ = PostMessageW(Some(handle(OWNER.get())), WM_NOTES, WPARAM(0), LPARAM(0));
    }
}

pub fn start(owner: HWND) {
    OWNER.set(owner.0 as isize);
    let Some(data) = file().and_then(|p| fs::read_to_string(p).ok()) else {
        return;
    };
    let notes = data
        .split('\0')
        .filter(|r| r.len() > 1)
        .map(|r| Note {
            id: next_id(),
            pinned: r.starts_with('1'),
            text: r[1..].to_string(),
        })
        .collect();
    NOTES.set(notes);
}

fn editor_text() -> String {
    let edit = handle(EDIT.get());
    unsafe {
        let mut buffer = vec![0u16; GetWindowTextLengthW(edit) as usize + 1];
        let length = GetWindowTextW(edit, &mut buffer) as usize;
        String::from_utf16_lossy(&buffer[..length])
    }
}

fn save() {
    if EDITOR.get() == 0 {
        return;
    }
    let (id, text) = (CURRENT.get(), editor_text());
    NOTES.with_borrow_mut(|notes| {
        let Some(i) = notes.iter().position(|n| n.id == id) else {
            return;
        };
        if notes[i].text == text {
            return;
        }
        let mut note = notes.remove(i);
        note.text = text;
        notes.insert(0, note);
        sort(notes);
        persist(notes);
    });
    redraw();
}

unsafe extern "system" fn editor_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_SIZE => {
                let (w, h) = ((lp.0 & 0xffff) as i32, ((lp.0 >> 16) & 0xffff) as i32);
                let _ = MoveWindow(handle(EDIT.get()), 0, 0, w, h, true);
            }
            WM_SETFOCUS => {
                let _ = SetFocus(Some(handle(EDIT.get())));
            }
            WM_CTLCOLOREDIT => {
                let dc = HDC(wp.0 as *mut _);
                SetTextColor(dc, TEXT);
                SetBkColor(dc, BACK);
                return LRESULT(PAINT.get().0);
            }
            WM_ACTIVATE if wp.0 & 0xffff == 0 => save(),
            WM_ENDSESSION if wp.0 != 0 => save(),
            WM_DESTROY => {
                save();
                EDITOR.set(0);
                let (brush, font) = PAINT.get();
                let _ = DeleteObject(HGDIOBJ(brush as *mut _));
                let _ = DeleteObject(HGDIOBJ(font as *mut _));
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    LRESULT(0)
}

fn create_editor() -> windows::core::Result<()> {
    unsafe {
        let owner = handle(OWNER.get());
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(editor_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszClassName: w!("BelovynNote"),
            ..Default::default()
        };
        RegisterClassW(&class);

        let scale = GetDpiForWindow(owner) as f32 / 96.0;
        let px = |v: f32| (v * scale).round() as i32;
        let (width, height) = (px(420.0), px(300.0));
        let editor = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class.lpszClassName,
            w!("Belovyn Note"),
            WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME,
            (GetSystemMetrics(SM_CXSCREEN) - width) / 2,
            px(70.0),
            width,
            height,
            Some(owner),
            None,
            Some(instance),
            None,
        )?;
        let dark = windows::core::BOOL(1);
        let _ = DwmSetWindowAttribute(
            editor,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark).cast(),
            size_of::<windows::core::BOOL>() as u32,
        );

        let font = CreateFontW(
            -px(15.0),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI"),
        );
        PAINT.set((CreateSolidBrush(BACK).0 as isize, font.0 as isize));

        let mut area = RECT::default();
        GetClientRect(editor, &mut area)?;
        let style = WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL) as u32) | WS_CHILD | WS_VISIBLE;
        let edit = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("EDIT"),
            PCWSTR::null(),
            style,
            0,
            0,
            area.right,
            area.bottom,
            Some(editor),
            None,
            Some(instance),
            None,
        )?;
        SendMessageW(
            edit,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
        let margin = px(12.0) as isize;
        SendMessageW(
            edit,
            EM_SETMARGINS,
            Some(WPARAM(3)),
            Some(LPARAM(margin | (margin << 16))),
        );
        EDITOR.set(editor.0 as isize);
        EDIT.set(edit.0 as isize);
    }
    Ok(())
}

fn open(id: u64) {
    if EDITOR.get() == 0 {
        if let Err(e) = create_editor() {
            eprintln!("note editor failed: {e}");
            return;
        }
    } else {
        save();
    }
    CURRENT.set(id);
    let text = NOTES.with_borrow(|n| n.iter().find(|n| n.id == id).map(|n| n.text.clone()));
    let text: Vec<u16> = text.unwrap_or_default().encode_utf16().chain([0]).collect();
    unsafe {
        let _ = SetWindowTextW(handle(EDIT.get()), PCWSTR(text.as_ptr()));
        let _ = ShowWindow(handle(EDITOR.get()), SW_SHOW);
        let _ = SetForegroundWindow(handle(EDITOR.get()));
        let _ = SetFocus(Some(handle(EDIT.get())));
    }
}

fn create_new_note() {
    save();
    let id = next_id();
    NOTES.with_borrow_mut(|notes| {
        notes.retain(|n| !n.text.trim().is_empty());
        notes.insert(
            0,
            Note {
                id,
                pinned: false,
                text: String::new(),
            },
        );
        sort(notes);
    });
    PAGE.set(0);
    open(id);
}

fn wrap_lines(raw: &str, max_chars: usize, max_lines: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in raw.split_whitespace() {
        let fits = lines
            .last()
            .is_some_and(|l| l.chars().count() + word.chars().count() < max_chars);

        if !fits && lines.len() < max_lines {
            lines.push(word.chars().take(max_chars).collect());
        } else if let Some(line) = lines.last_mut() {
            if !fits {
                line.push('\u{2026}');
                break;
            }
            line.push(' ');
            line.push_str(word);
        }
    }
    lines
}

fn card_rect(vis: usize, width: f32, has_scroll: bool) -> (f32, f32, f32, f32) {
    let right_margin = if has_scroll { PAD + 10.0 } else { PAD };
    let total_w = width - PAD - right_margin;
    let cw = (total_w - GAP * (COLS as f32 - 1.0)) / COLS as f32;
    let cx = PAD + (cw + GAP) * vis as f32;
    (cx, TOP, cw, CARD_H)
}

/// A tiny face: asleep on normal notes, wide awake on pinned ones.
fn buddy(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    x: f32,
    y: f32,
    awake: bool,
    alpha: f32,
) {
    let dot = |dx: f32, dy: f32, w: f32, h: f32, color: u32, a: f32| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
        target.FillRoundedRectangle(&rounded(x + dx, y + dy, w, h, w.min(h) / 2.0), brush);
    };

    dot(0.0, 0.0, 30.0, 20.0, 0xFFFFFF, 0.75); // face
    if awake {
        dot(7.0, 5.0, 4.0, 6.0, INK_DARK, 1.0);
        dot(19.0, 5.0, 4.0, 6.0, INK_DARK, 1.0);
        dot(8.0, 6.0, 2.0, 2.0, 0xFFFFFF, 1.0); // sparkle
        dot(20.0, 6.0, 2.0, 2.0, 0xFFFFFF, 1.0);
    } else {
        dot(6.0, 8.0, 6.0, 2.0, INK_DARK, 0.85);
        dot(18.0, 8.0, 6.0, 2.0, INK_DARK, 0.85);
    }
    dot(3.0, 12.0, 5.0, 3.0, BLUSH, 0.7);
    dot(22.0, 12.0, 5.0, 3.0, BLUSH, 0.7);
    dot(13.0, 13.0, 4.0, 2.0, INK_DARK, 0.8); // mouth
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    let text = |s: &str, format: &IDWriteTextFormat, color: u32, r: [f32; 4]| unsafe {
        brush.SetColor(&rgba(color, alpha));
        target.DrawText(
            &utf16(s),
            format,
            &D2D_RECT_F {
                left: r[0],
                top: r[1],
                right: r[2],
                bottom: r[3],
            },
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    };
    let fill = |r: [f32; 4], radius: f32, color: u32, a: f32| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
        target.FillRoundedRectangle(&rounded(r[0], r[1], r[2], r[3], radius), brush);
    };

    let right = width - PAD;

    let back = fx::zone([PAD, 88.0, 62.0, 20.0]);
    let [x, y, w, h] = back.rect;
    fill(back.rect, 10.0, CHIP_BG, 1.0);
    back.glow(target, brush, 10.0, alpha);
    text(
        "\u{2039} Back",
        &fonts.mini_label,
        INK_MAIN,
        [x, y, x + w, y + h],
    );
    text(
        "Notes",
        &fonts.tile_title,
        INK_MAIN,
        [PAD + 72.0, 88.0, PAD + 124.0, 108.0],
    );

    let new = fx::zone([right - 66.0, 88.0, 66.0, 20.0]);
    let [x, y, w, h] = new.rect;
    fill(new.rect, 10.0, ACCENT, 1.0);
    new.glow(target, brush, 10.0, alpha);
    // Dark badge with a hand-drawn plus, so no font metrics can skew it
    fill([x + 3.0, y + 3.0, 14.0, 14.0], 7.0, INK_DARK, 1.0);
    fill([x + 6.5, y + 9.25, 7.0, 1.5], 0.75, ACCENT, 1.0);
    fill([x + 9.25, y + 6.5, 1.5, 7.0], 0.75, ACCENT, 1.0);
    text(
        "New",
        &fonts.mini_label,
        INK_DARK,
        [x + 17.0, y, x + w - 3.0, y + h],
    );

    NOTES.with_borrow(|notes| {
        let visible: Vec<&Note> = notes.iter().filter(|n| !n.text.trim().is_empty()).collect();

        if visible.is_empty() {
            fill([PAD, TOP, right - PAD, CARD_H], 16.0, ACCENT, 0.10);
            let middle = (PAD + right) / 2.0;
            buddy(target, brush, middle - 15.0, TOP + 32.0, false, alpha);
            text(
                "No notes yet",
                &fonts.body,
                INK_MAIN,
                [PAD, TOP + 62.0, right, TOP + 84.0],
            );
            text(
                "Click here or + New to write one",
                &fonts.mini_label,
                INK_SUB,
                [PAD, TOP + 88.0, right, TOP + 108.0],
            );
            return;
        }

        fill([PAD + 116.0, 89.0, 26.0, 18.0], 9.0, CHIP_BG, 1.0);
        text(
            &visible.len().to_string(),
            &fonts.mini_label,
            ACCENT,
            [PAD + 116.0, 89.0, PAD + 142.0, 107.0],
        );

        let has_scroll = visible.len() > PER_PAGE;
        let start = PAGE.get() * COLS;

        for (vis, note) in visible.iter().skip(start).take(PER_PAGE).enumerate() {
            let (cx, cy, cw, ch) = card_rect(vis, width, has_scroll);
            let card = fx::zone([cx, cy, cw, ch]);
            let [x, y, w, h] = card.rect;

            // Color follows the note, so it stays when the order changes
            fill(card.rect, 16.0, PAPER[note.id as usize % PAPER.len()], 1.0);
            card.glow(target, brush, 16.0, alpha);

            // Pin (left) and delete (right)
            let pin = fx::zone([cx + 8.0, cy + 7.0, 22.0, 20.0]);
            let [px, py, pw, ph] = pin.rect;
            let (pin_bg, pin_a, pin_ink) = if note.pinned {
                (INK_DARK, 1.0, INK_MAIN)
            } else {
                (INK_DARK, 0.10, INK_DARK)
            };
            fill(pin.rect, 7.0, pin_bg, pin_a);
            text(
                "\u{E718}",
                &fonts.icon_centered,
                pin_ink,
                [px, py, px + pw, py + ph],
            );
            pin.glow(target, brush, 7.0, alpha);

            let delete = fx::zone([cx + cw - 30.0, cy + 7.0, 22.0, 20.0]);
            let [dx, dy, dw, dh] = delete.rect;
            fill(delete.rect, 7.0, INK_DARK, 0.10);
            text(
                "\u{E74D}",
                &fonts.icon_centered,
                INK_DARK,
                [dx, dy, dx + dw, dy + dh],
            );
            delete.glow(target, brush, 7.0, alpha);

            let trimmed = note.text.trim();
            let (first, rest) = trimmed.split_once('\n').unwrap_or((trimmed, ""));
            let mut title: String = first.trim().chars().take(20).collect();
            let long_title = first.trim().chars().count() > 20;
            if long_title {
                title.push('\u{2026}');
            }
            text(
                &title,
                &fonts.tile_title,
                INK_DARK,
                [x + 12.0, y + 34.0, x + w - 10.0, y + 52.0],
            );

            let body = if rest.trim().is_empty() && long_title {
                first
            } else {
                rest
            };
            for (i, line) in wrap_lines(body, 23, 3).iter().enumerate() {
                let top = y + 55.0 + 15.0 * i as f32;
                text(
                    line,
                    &fonts.tile_sub,
                    INK_SOFT,
                    [x + 12.0, top, x + w - 10.0, top + 15.0],
                );
            }

            let words = trimmed.split_whitespace().count();
            let meta = match words {
                1 => "1 word".to_string(),
                n => format!("{n} words"),
            };
            text(
                &meta,
                &fonts.tile_sub,
                INK_SOFT,
                [x + 12.0, y + h - 24.0, x + w - 48.0, y + h - 8.0],
            );
            buddy(
                target,
                brush,
                x + w - 40.0,
                y + h - 28.0,
                note.pinned,
                alpha,
            );
        }

        if has_scroll {
            let pages = visible.len().div_ceil(COLS);
            let thumb_h = (CARD_H / pages as f32).max(26.0);
            let progress = PAGE.get() as f32 / (pages - 1).max(1) as f32;
            fill([right - 4.0, TOP, 4.0, CARD_H], 2.0, CHIP_BG, 1.0);
            fill(
                [
                    right - 4.0,
                    TOP + (CARD_H - thumb_h) * progress,
                    4.0,
                    thumb_h,
                ],
                2.0,
                ACCENT,
                1.0,
            );
        }
    });
}

fn listed() -> Vec<u64> {
    NOTES.with_borrow(|n| {
        n.iter()
            .filter(|n| !n.text.trim().is_empty())
            .map(|n| n.id)
            .collect()
    })
}

pub fn click(x: f32, y: f32, width: f32) {
    let right = width - PAD;

    if (86.0..108.0).contains(&y) && x >= right - 68.0 {
        create_new_note();
        return;
    }

    let ids = listed();
    if ids.is_empty() {
        if (TOP..=TOP + CARD_H).contains(&y) && (PAD..=right).contains(&x) {
            create_new_note();
        }
        return;
    }

    let has_scroll = ids.len() > PER_PAGE;
    let start = PAGE.get() * COLS;

    for vis in 0..PER_PAGE {
        let Some(&id) = ids.get(start + vis) else {
            break;
        };
        let (cx, cy, cw, ch) = card_rect(vis, width, has_scroll);
        if !(cx..=cx + cw).contains(&x) || !(cy..=cy + ch).contains(&y) {
            continue;
        }
        let in_buttons = (cy + 7.0..=cy + 27.0).contains(&y);

        if in_buttons && (cx + 8.0..=cx + 30.0).contains(&x) {
            NOTES.with_borrow_mut(|notes| {
                if let Some(note) = notes.iter_mut().find(|n| n.id == id) {
                    note.pinned = !note.pinned;
                }
                sort(notes);
                persist(notes);
            });
            return;
        }

        if in_buttons && (cx + cw - 30.0..=cx + cw - 8.0).contains(&x) {
            if EDITOR.get() != 0 && CURRENT.get() == id {
                CURRENT.set(0);
                unsafe {
                    let _ = DestroyWindow(handle(EDITOR.get()));
                }
            }
            NOTES.with_borrow_mut(|notes| {
                notes.retain(|n| n.id != id);
                persist(notes);
            });
            scroll(false);
            return;
        }

        open(id);
        return;
    }
}

pub fn scroll(down: bool) {
    let last_page = listed().len().div_ceil(COLS).saturating_sub(1);
    let next = if down {
        PAGE.get() + 1
    } else {
        PAGE.get().saturating_sub(1)
    };
    PAGE.set(next.min(last_page));
}
