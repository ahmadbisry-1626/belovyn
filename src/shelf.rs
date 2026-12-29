use crate::ui::{Fonts, rgba, rounded, utf16};
use std::{
    cell::{Cell, RefCell},
    fs,
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        Foundation::LPARAM,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
        },
        UI::{
            Shell::{DragFinish, DragQueryFileW, HDROP, ShellExecuteW},
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{PCWSTR, w},
};

const KEEP: usize = 50;
const PAD: f32 = 16.0;
const TOP: f32 = 110.0;
const ROW: f32 = 31.0;
const ROWS: usize = 4;

struct Item {
    path: String,
    folder: bool,
    missing: bool,
}

impl Item {
    // disk is checked once here, not on every frame
    fn new(path: String) -> Self {
        let meta = fs::metadata(&path);
        let folder = meta.as_ref().is_ok_and(|m| m.is_dir());
        Self {
            folder,
            missing: meta.is_err(),
            path,
        }
    }
}

thread_local! {
    static ITEMS: RefCell<Vec<Item>> = const { RefCell::new(Vec::new()) }; // newest first
    static SCROLL: Cell<usize> = const { Cell::new(0) };
}

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join(r"Belovyn\shelf.dat"))
}

fn save(items: &[Item]) {
    let Some(path) = file() else { return };
    if let Some(folder) = path.parent() {
        let _ = fs::create_dir_all(folder);
    }
    let paths: Vec<&str> = items.iter().map(|i| i.path.as_str()).collect();
    let _ = fs::write(path, paths.join("\0"));
}

pub fn start() {
    let Some(data) = file().and_then(|p| fs::read_to_string(p).ok()) else {
        return;
    };
    let items = data
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(|p| Item::new(p.to_string()));
    ITEMS.set(items.collect());
}

// Files dropped on the island. Only their paths are kept, nothing is copied.
pub fn add(drop: HDROP) {
    let paths: Vec<String> = unsafe {
        // index u32::MAX asks for the count
        let count = DragQueryFileW(drop, u32::MAX, None);
        let paths = (0..count)
            .map(|i| {
                let mut buffer = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                let length = DragQueryFileW(drop, i, Some(&mut buffer)) as usize;
                String::from_utf16_lossy(&buffer[..length])
            })
            .collect();
        DragFinish(drop);
        paths
    };
    ITEMS.with_borrow_mut(|items| {
        for path in paths.into_iter().rev() {
            items.retain(|i| i.path != path);
            items.insert(0, Item::new(path));
        }
        items.truncate(KEEP);
        save(items);
    });
    SCROLL.set(0);
}

fn shell(file: PCWSTR, arguments: &str) {
    let arguments: Vec<u16> = arguments.encode_utf16().chain([0]).collect();
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            file,
            PCWSTR(arguments.as_ptr()),
            None,
            SW_SHOWNORMAL,
        );
    }
}

fn open(path: &str) {
    let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
    shell(PCWSTR(wide.as_ptr()), "");
}

// Opens Explorer with the file selected
fn reveal(path: &str) {
    shell(w!("explorer.exe"), &format!("/select,\"{path}\""));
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
            &D2D_RECT_F {
                left,
                top,
                right,
                bottom,
            },
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    };
    let right = width - PAD;

    ITEMS.with_borrow(|items| {
        if items.is_empty() {
            text(
                "Drop files or folders on the island to pin them",
                &fonts.date,
                0x888888,
                [PAD, 140.0, right, 180.0],
            );
            return;
        }
        text(
            &format!("{} pinned", items.len()),
            &fonts.date,
            0x888888,
            [PAD, 90.0, 120.0, 106.0],
        );
        text(
            "Clear all",
            &fonts.date,
            0x8bdfff,
            [right - 46.0, 90.0, right, 106.0],
        );
        for (row, item) in items.iter().skip(SCROLL.get()).take(ROWS).enumerate() {
            let y = TOP + ROW * row as f32;
            unsafe {
                brush.SetColor(&rgba(0xffffff, 0.05 * alpha));
                target.FillRoundedRectangle(&rounded(PAD, y, right - PAD, ROW - 3.0, 8.0), brush);
            }
            let glyph = if item.folder { "\u{E8B7}" } else { "\u{E7C3}" };
            text(
                glyph,
                &fonts.icon,
                0x8bdfff,
                [PAD + 8.0, y + 4.0, PAD + 24.0, y + 24.0],
            );
            let name = Path::new(&item.path)
                .file_name()
                .map_or_else(|| item.path.clone(), |n| n.to_string_lossy().into_owned());
            let color = if item.missing { 0x666666 } else { 0xdddddd };
            let name: String = name.chars().take(100).collect();
            text(
                &name,
                &fonts.date,
                color,
                [PAD + 30.0, y + 6.0, right - 58.0, y + 22.0],
            );
            // reveal in Explorer, remove
            text(
                "\u{E838}",
                &fonts.icon,
                0x777777,
                [right - 48.0, y + 4.0, right - 32.0, y + 24.0],
            );
            text(
                "\u{E711}",
                &fonts.icon,
                0x777777,
                [right - 22.0, y + 4.0, right - 8.0, y + 24.0],
            );
        }
    });
}

pub fn click(lp: LPARAM, scale: f32, width: f32) {
    let x = f32::from(lp.0 as i16) / scale;
    let y = f32::from((lp.0 >> 16) as i16) / scale;
    let right = width - PAD;
    if (86.0..108.0).contains(&y) && x >= right - 52.0 {
        ITEMS.with_borrow_mut(|items| {
            items.clear();
            save(items);
        });
        SCROLL.set(0);
        return;
    }
    if y < TOP || !(PAD..=right).contains(&x) {
        return;
    }
    let row = ((y - TOP) / ROW) as usize;
    let index = SCROLL.get() + row;
    let path = ITEMS.with_borrow(|i| i.get(index).filter(|_| row < ROWS).map(|i| i.path.clone()));
    let Some(path) = path else { return };
    if x >= right - 30.0 {
        ITEMS.with_borrow_mut(|items| {
            items.remove(index);
            save(items);
        });
        scroll(false);
    } else if x >= right - 56.0 {
        reveal(&path);
    } else {
        open(&path);
    }
}

pub fn scroll(down: bool) {
    let last = ITEMS.with_borrow(|i| i.len().saturating_sub(ROWS));
    let next = if down {
        SCROLL.get() + 1
    } else {
        SCROLL.get().saturating_sub(1)
    };
    SCROLL.set(next.min(last));
}
