use crate::ui::{Fonts, rgba, rounded, utf16};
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

pub const WM_NOTES: u32 = WM_APP + 20; // tells the island to redraw
const PAD: f32 = 16.0;
const TOP: f32 = 110.0;
const ROW: f32 = 31.0;
const ROWS: usize = 4;
const BACK: COLORREF = COLORREF(0x111111);
const TEXT: COLORREF = COLORREF(0xEEEEEE);

struct Note {
    id: u64,
    pinned: bool,
    text: String,
}

thread_local! {
    static NOTES: RefCell<Vec<Note>> = const { RefCell::new(Vec::new()) }; // pinned first, then newest
    static SCROLL: Cell<usize> = const { Cell::new(0) };
    static NEXT: Cell<u64> = const { Cell::new(1) };
    static OWNER: Cell<isize> = const { Cell::new(0) };
    static EDITOR: Cell<isize> = const { Cell::new(0) };
    static EDIT: Cell<isize> = const { Cell::new(0) };
    static CURRENT: Cell<u64> = const { Cell::new(0) };
    static PAINT: Cell<(isize, isize)> = const { Cell::new((0, 0)) }; // brush, font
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

// One record per note: pin flag, then the text, separated by NUL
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
    notes.sort_by_key(|n| !n.pinned); // stable, keeps newest first
}

fn redraw() {
    unsafe {
        let _ = PostMessageW(Some(handle(OWNER.get())), WM_NOTES, WPARAM(0), LPARAM(0));
    }
}

pub fn start(owner: HWND) {
    OWNER.set(owner.0 as isize);
    let Some(data) = file().and_then(|p| fs::read_to_string(p).ok()) else { return };
    let notes = data
        .split('\0')
        .filter(|r| r.len() > 1)
        .map(|r| Note { id: next_id(), pinned: r.starts_with('1'), text: r[1..].to_string() })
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

// Writes the editor back into the list, only if something changed
fn save() {
    if EDITOR.get() == 0 {
        return;
    }
    let (id, text) = (CURRENT.get(), editor_text());
    NOTES.with_borrow_mut(|notes| {
        let Some(i) = notes.iter().position(|n| n.id == id) else { return };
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
            // dark text box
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

// A real window with a Windows text box: the island itself never takes focus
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
        RegisterClassW(&class); // fails harmlessly the second time

        let scale = GetDpiForWindow(owner) as f32 / 96.0;
        let px = |v: f32| (v * scale).round() as i32;
        let (width, height) = (px(420.0), px(300.0));
        let editor = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class.lpszClassName,
            w!("Note"),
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
        SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        // EC_LEFTMARGIN | EC_RIGHTMARGIN
        let margin = px(10.0) as isize;
        SendMessageW(edit, EM_SETMARGINS, Some(WPARAM(3)), Some(LPARAM(margin | (margin << 16))));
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
            &D2D_RECT_F { left, top, right, bottom },
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    };
    let right = width - PAD;
    text("‹ Back", &fonts.date, 0x8bdfff, [PAD, 90.0, 90.0, 106.0]);
    text("+ New", &fonts.date, 0x8bdfff, [right - 46.0, 90.0, right, 106.0]);

    NOTES.with_borrow(|notes| {
        let visible = notes.iter().filter(|n| !n.text.trim().is_empty());
        if visible.clone().next().is_none() {
            text("No notes yet", &fonts.date, 0x888888, [PAD, 140.0, right, 180.0]);
        }
        for (row, note) in visible.skip(SCROLL.get()).take(ROWS).enumerate() {
            let y = TOP + ROW * row as f32;
            unsafe {
                brush.SetColor(&rgba(0xffffff, 0.05 * alpha));
                target.FillRoundedRectangle(&rounded(PAD, y, right - PAD, ROW - 3.0, 8.0), brush);
            }
            let pin = if note.pinned { 0x8bdfff } else { 0x555555 };
            text("\u{E718}", &fonts.icon, pin, [PAD + 8.0, y + 4.0, PAD + 24.0, y + 24.0]);
            // the first line is the title
            let title = note.text.trim().lines().next().unwrap_or_default();
            let title: String = title.chars().take(100).collect();
            text(&title, &fonts.date, 0xdddddd, [PAD + 30.0, y + 6.0, right - 30.0, y + 22.0]);
            text("\u{E711}", &fonts.icon, 0x777777, [right - 22.0, y + 4.0, right - 8.0, y + 24.0]);
        }
    });
}

// ids of the notes that are listed, in order
fn listed() -> Vec<u64> {
    NOTES.with_borrow(|n| n.iter().filter(|n| !n.text.trim().is_empty()).map(|n| n.id).collect())
}

pub fn click(x: f32, y: f32, width: f32) {
    let right = width - PAD;
    if (86.0..108.0).contains(&y) && x >= right - 52.0 {
        save();
        let id = next_id();
        NOTES.with_borrow_mut(|notes| {
            notes.retain(|n| !n.text.trim().is_empty());
            notes.insert(0, Note { id, pinned: false, text: String::new() });
            sort(notes);
        });
        SCROLL.set(0);
        open(id);
        return;
    }
    if y < TOP || !(PAD..=right).contains(&x) {
        return;
    }
    let row = ((y - TOP) / ROW) as usize;
    let Some(&id) = listed().get(SCROLL.get() + row).filter(|_| row < ROWS) else { return };
    if x >= right - 30.0 {
        if EDITOR.get() != 0 && CURRENT.get() == id {
            CURRENT.set(0); // so closing doesn't bring it back
            unsafe {
                let _ = DestroyWindow(handle(EDITOR.get()));
            }
        }
        NOTES.with_borrow_mut(|notes| {
            notes.retain(|n| n.id != id);
            persist(notes);
        });
        scroll(false);
    } else if x < PAD + 28.0 {
        NOTES.with_borrow_mut(|notes| {
            if let Some(note) = notes.iter_mut().find(|n| n.id == id) {
                note.pinned = !note.pinned;
            }
            sort(notes);
            persist(notes);
        });
    } else {
        open(id);
    }
}

pub fn scroll(down: bool) {
    let last = listed().len().saturating_sub(ROWS);
    let next = if down { SCROLL.get() + 1 } else { SCROLL.get().saturating_sub(1) };
    SCROLL.set(next.min(last));
}
