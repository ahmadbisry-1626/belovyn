use crate::{
    fx,
    ui::{Fonts, rgba, rounded, utf16},
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
    time::Instant,
};
use windows::{
    Win32::{
        Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND},
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::*,
        },
        System::{DataExchange::*, Memory::*},
    },
    core::w,
};

const CF_UNICODETEXT: u32 = 13;
const CF_DIB: u32 = 8;
const IMAGE: char = '\u{1}';
const KEEP_IMAGES: usize = 10;
const MAX_BYTES: usize = 40_000_000;
const THUMB: (i32, i32) = (316, 124);
const KEEP: usize = 30;
const MAX_CHARS: usize = 100_000;

const PAD: f32 = 16.0;
const ROW_Y: f32 = 148.0;
const ROW_H: f32 = 34.0;
const STEP: f32 = 38.0;
const ROWS: usize = 5;

const SURFACE: u32 = 0x2B2635;
const INK: u32 = 0xFFF6FA;
const MUTED: u32 = 0x9A93A8;
const DARK: u32 = 0x1E1B24;
const LAVENDER: u32 = 0xD4BBFF;
const MINT: u32 = 0x9DF3C4;
const DANGER: u32 = 0xF0708F;

// name, glyph, color
const KINDS: [(&str, &str, u32); 4] = [
    ("Text", "\u{E8A5}", 0xE5A000),
    ("Link", "\u{E71B}", 0x3B8CF5),
    ("Code", "\u{E943}", 0x8B5CF6),
    ("Image", "\u{EB9F}", 0xE8559B),
];
const FILTERS: [&str; 5] = ["All", "Text", "Links", "Code", "Images"];

thread_local! {
    static ITEMS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static OFFSET: Cell<usize> = const { Cell::new(0) };
    static LAST_COPIED: Cell<Option<usize>> = const { Cell::new(None) };
    static WINDOW: Cell<isize> = const { Cell::new(0) };
    static THUMBS: RefCell<HashMap<String, Option<Thumb>>> = RefCell::default();
    static FILTER: Cell<usize> = const { Cell::new(0) };
    static ARMED: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
    static CHANGED: Cell<Option<Instant>> = const { Cell::new(None) };
    static PREVIEW: RefCell<Option<(usize, String)>> = const { RefCell::new(None) };
}

#[derive(Clone)]
struct Thumb {
    size: (i32, i32),
    pixels: Vec<u8>,
}

fn folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Belovyn"))
}

fn file() -> Option<PathBuf> {
    Some(folder()?.join("clipboard.dat"))
}

fn image_path(name: &str) -> Option<PathBuf> {
    Some(folder()?.join("clips").join(format!("{name}.dib")))
}

fn prune(items: &[String]) {
    let Some(clips) = folder().map(|f| f.join("clips")) else {
        return;
    };

    for entry in fs::read_dir(clips).into_iter().flatten().flatten() {
        let path = entry.path();
        let used = path
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|name| items.iter().any(|i| i.strip_prefix(IMAGE) == Some(name)));

        if !used {
            let _ = fs::remove_file(path);
        }
    }
}

pub fn first_line(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty());
    line.unwrap_or_default().chars().take(56).collect()
}

pub fn changed() -> Option<Instant> {
    CHANGED.get()
}

pub fn style(kind: usize) -> (&'static str, u32) {
    (KINDS[kind].1, KINDS[kind].2)
}

// (kind, preview) of the newest entry, worked out once per change
pub fn latest() -> Option<(usize, String)> {
    PREVIEW.with_borrow_mut(|cache| {
        if cache.is_none() {
            *cache = ITEMS.with_borrow(|items| {
                items.first().map(|item| match kind(item) {
                    3 => (3, "Screenshot".to_string()),
                    k => (k, first_line(item)),
                })
            });
        }
        cache.clone()
    })
}

pub fn latest_kind() -> Option<usize> {
    ITEMS.with_borrow(|items| items.first().map(|item| kind(item)))
}

fn save(items: &[String]) {
    PREVIEW.set(None);
    let Some(path) = file() else {
        return;
    };

    if let Some(folder) = path.parent() {
        let _ = fs::create_dir_all(folder);
    }

    let _ = fs::write(path, items.join("\0"));
    prune(items);
}

pub fn start(hwnd: HWND) {
    WINDOW.set(hwnd.0 as isize);

    if let Some(text) = file().and_then(|p| fs::read_to_string(p).ok()) {
        ITEMS.set(
            text.split('\0')
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect(),
        );
    }

    unsafe {
        let _ = AddClipboardFormatListener(hwnd);
    }
}

fn window() -> HWND {
    HWND(WINDOW.get() as *mut _)
}

unsafe fn bytes(format: u32) -> Option<Vec<u8>> {
    unsafe {
        let memory = HGLOBAL(GetClipboardData(format).ok()?.0);
        let size = GlobalSize(memory);

        if size > MAX_BYTES {
            return None;
        }

        let data = GlobalLock(memory).cast::<u8>();

        if data.is_null() {
            return None;
        }

        let bytes = std::slice::from_raw_parts(data, size).to_vec();
        let _ = GlobalUnlock(memory);

        Some(bytes)
    }
}

fn layout(dib: &[u8]) -> Option<(i32, i32, usize, usize)> {
    let number = |at: usize| Some(u32::from_le_bytes(dib.get(at..at + 4)?.try_into().ok()?));

    let header = number(0)? as usize;
    let (width, height) = (number(4)? as i32, (number(8)? as i32).checked_abs()?);
    let bits = (number(12)? >> 16) as usize;
    let compression = number(16)?;

    let colors = match number(32)? as usize {
        0 if bits <= 8 => 1 << bits,
        n => n,
    };

    let masks = if compression == BI_BITFIELDS.0 && header == 40 {
        12
    } else {
        0
    };

    let start = header
        .checked_add(masks)?
        .checked_add(colors.checked_mul(4)?)?;

    let length = if compression == BI_RGB.0 || compression == BI_BITFIELDS.0 {
        (width as usize * bits).div_ceil(32) * 4 * height as usize
    } else {
        number(20)? as usize
    };

    let end = start.checked_add(length)?;

    (header >= 40 && width > 0 && height > 0 && end <= dib.len())
        .then_some((width, height, start, end))
}

fn keep_image(mut dib: Vec<u8>) -> Option<String> {
    let (.., end) = layout(&dib)?;
    dib.truncate(end);

    let mut hasher = DefaultHasher::new();
    dib.hash(&mut hasher);

    let name = format!("{:016x}", hasher.finish());
    let path = image_path(&name)?;

    fs::create_dir_all(path.parent()?).ok()?;
    fs::write(path, dib).ok()?;

    Some(format!("{IMAGE}{name}"))
}

fn read_entry() -> Option<String> {
    let (text, image) = unsafe {
        let private = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));

        if IsClipboardFormatAvailable(private).is_ok() {
            return None;
        }

        OpenClipboard(Some(window())).ok()?;

        let text = bytes(CF_UNICODETEXT).map(|data| {
            let units: Vec<u16> = data
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .take_while(|&c| c != 0)
                .collect();

            String::from_utf16_lossy(&units)
        });

        let image = match text {
            Some(_) => None,
            None => bytes(CF_DIB),
        };

        let _ = CloseClipboard();

        (text, image)
    };

    match text {
        Some(t) => (!t.trim().is_empty() && t.chars().count() <= MAX_CHARS).then_some(t),
        None => keep_image(image?),
    }
}

// Plain text on the clipboard, for pasting into the island
pub fn read_text() -> Option<String> {
    let data = unsafe {
        OpenClipboard(Some(window())).ok()?;
        let data = bytes(CF_UNICODETEXT);
        let _ = CloseClipboard();
        data?
    };
    let units: Vec<u16> = data
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&c| c != 0)
        .collect();
    Some(String::from_utf16_lossy(&units))
}

fn put(format: u32, bytes: &[u8]) {
    unsafe {
        if OpenClipboard(Some(window())).is_err() {
            return;
        }

        let _ = EmptyClipboard();

        if let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) {
            let data = GlobalLock(memory).cast::<u8>();

            if !data.is_null() {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
                let _ = GlobalUnlock(memory);
            }

            if data.is_null() || SetClipboardData(format, Some(HANDLE(memory.0))).is_err() {
                let _ = GlobalFree(Some(memory));
            }
        }

        let _ = CloseClipboard();
    }
}

pub fn copy(text: &str) {
    let bytes: Vec<u8> = text
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();

    put(CF_UNICODETEXT, &bytes);
}

fn thumbnail(name: &str) -> Option<Thumb> {
    let dib = fs::read(image_path(name)?).ok()?;
    let (width, height, start, _) = layout(&dib)?;

    let fit = (THUMB.0 as f32 / width as f32)
        .min(THUMB.1 as f32 / height as f32)
        .min(1.0);

    let size = (
        ((width as f32 * fit) as i32).max(1),
        ((height as f32 * fit) as i32).max(1),
    );

    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size.0,
            biHeight: -size.1,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };

    unsafe {
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let dc = CreateCompatibleDC(None);
        let old = SelectObject(dc, bitmap.into());

        SetStretchBltMode(dc, HALFTONE);
        StretchDIBits(
            dc,
            0,
            0,
            size.0,
            size.1,
            0,
            0,
            width,
            height,
            Some(dib[start..].as_ptr().cast()),
            dib.as_ptr().cast(),
            DIB_RGB_COLORS,
            SRCCOPY,
        );

        let _ = GdiFlush();

        let mut pixels =
            std::slice::from_raw_parts(bits.cast::<u8>(), (size.0 * size.1 * 4) as usize).to_vec();

        for pixel in pixels.chunks_exact_mut(4) {
            pixel[3] = 255;
        }

        SelectObject(dc, old);
        let _ = DeleteDC(dc);
        let _ = DeleteObject(bitmap.into());

        Some(Thumb { size, pixels })
    }
}

fn draw_thumb(
    target: &ID2D1RenderTarget,
    thumb: &Thumb,
    x: f32,
    y: f32,
    max_w: f32,
    max_h: f32,
    alpha: f32,
) {
    thread_local! {
        static THUMBS: RefCell<std::collections::HashMap<usize, ID2D1Bitmap>> =
            RefCell::new(std::collections::HashMap::new());
    }

    let (w, h) = thumb.size;
    let key = thumb.pixels.as_ptr() as usize;

    THUMBS.with_borrow_mut(|cache| {
        if !cache.contains_key(&key) {
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            let size = D2D_SIZE_U {
                width: w as u32,
                height: h as u32,
            };
            let data = Some(thumb.pixels.as_ptr().cast());
            let Ok(bitmap) = (unsafe { target.CreateBitmap(size, data, w as u32 * 4, &props) })
            else {
                return;
            };
            if cache.len() > 64 {
                cache.clear();
            }
            cache.insert(key, bitmap);
        }

        let Some(bitmap) = cache.get(&key) else {
            return;
        };

        let scale = (max_w / w as f32).min(max_h / h as f32);
        let (dw, dh) = (w as f32 * scale, h as f32 * scale);

        let area = D2D_RECT_F {
            left: x + (max_w - dw) / 2.0,
            top: y + (max_h - dh) / 2.0,
            right: x + (max_w + dw) / 2.0,
            bottom: y + (max_h + dh) / 2.0,
        };

        unsafe {
            target.DrawBitmap(
                bitmap,
                Some(&area),
                alpha,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
    });
}

pub fn capture() {
    if !crate::prefs::read(|p| p.clipboard_on) {
        return;
    }
    let Some(entry) = read_entry() else {
        return;
    };

    ITEMS.with_borrow_mut(|items| {
        // Our own copy also fires this; keep the "Copied" mark on it.
        let ours = LAST_COPIED.get().and_then(|i| items.get(i)) == Some(&entry);
        LAST_COPIED.set(ours.then_some(0));

        items.retain(|i| *i != entry);
        items.insert(0, entry);

        let mut images = 0;
        items.retain(|i| {
            images += usize::from(i.starts_with(IMAGE));
            !i.starts_with(IMAGE) || images <= KEEP_IMAGES
        });

        items.truncate(KEEP);
        save(items);
    });

    CHANGED.set(Some(Instant::now()));
    OFFSET.set(0);
}

pub fn count() -> usize {
    ITEMS.with_borrow(Vec::len)
}

pub fn clear_all() {
    ITEMS.with_borrow_mut(|items| {
        items.clear();
        save(items);
    });
    OFFSET.set(0);
    LAST_COPIED.set(None);
}

fn truncate(text: &str, max: usize) -> String {
    let clean = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() <= max {
        return clean;
    }
    let mut short: String = clean.chars().take(max - 1).collect();
    short.push('\u{2026}');
    short
}

// index into KINDS
fn kind(item: &str) -> usize {
    if item.starts_with(IMAGE) {
        return 3;
    }
    let text = item.trim();
    if text.starts_with("http://") || text.starts_with("https://") {
        return 1;
    }
    let code = [
        "fn ",
        "pub ",
        "use ",
        "import ",
        "const ",
        "let ",
        "function ",
        "class ",
    ]
    .iter()
    .any(|p| text.starts_with(p))
        || text.contains("=>")
        || text.contains("::")
        || (text.contains('{') && text.contains('}'));
    if code { 2 } else { 0 }
}

// (title, detail on the right)
fn describe(item: &str) -> (String, String) {
    let text = item.trim();
    match kind(item) {
        3 => ("Screenshot".into(), "Image".into()),
        1 => {
            let url = text.split_once("://").map_or(text, |(_, rest)| rest);
            (truncate(url, 54), "Link".into())
        }
        k => {
            let lines = text.lines().count();
            let size = if lines > 1 {
                format!("{lines} lines")
            } else {
                format!("{} chars", text.chars().count())
            };
            let first = text.lines().next().unwrap_or("");
            (
                truncate(first, 54),
                format!("{}  \u{B7}  {size}", KINDS[k].0),
            )
        }
    }
}

// positions in the history that pass the filter
fn matching(items: &[String]) -> Vec<usize> {
    let filter = FILTER.get();
    (0..items.len())
        .filter(|&i| filter == 0 || kind(&items[i]) == filter - 1)
        .collect()
}

fn chip_rect(i: usize) -> [f32; 4] {
    [PAD + 62.0 * i as f32, 116.0, 56.0, 22.0]
}

fn armed() -> bool {
    ARMED.get().is_some_and(|t| t.elapsed().as_secs() < 3)
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    let fill = |[x, y, w, h]: [f32; 4], r: f32, color: u32, a: f32| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
        target.FillRoundedRectangle(&rounded(x, y, w, h, r), brush);
    };
    let text = |s: &str, format: &IDWriteTextFormat, color: u32, [x, y, w, h]: [f32; 4]| unsafe {
        brush.SetColor(&rgba(color, alpha));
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

    let right = width - PAD;

    ITEMS.with_borrow(|items| {
        // header
        fill([PAD, 88.0, 62.0, 20.0], 10.0, SURFACE, 1.0);
        text(
            "\u{2039} Back",
            &fonts.mini_label,
            INK,
            [PAD, 88.0, 62.0, 20.0],
        );
        text(
            "Clipboard",
            &fonts.tile_title,
            INK,
            [PAD + 72.0, 88.0, 70.0, 20.0],
        );
        let count = items.len().to_string();
        text(
            &count,
            &fonts.mini_label,
            MUTED,
            [PAD + 134.0, 88.0, 30.0, 20.0],
        );

        if !items.is_empty() {
            let clear = fx::zone([right - 100.0, 88.0, 100.0, 20.0]);
            let (label, color) = if armed() {
                fill(clear.rect, 10.0, DANGER, 0.18);
                ("Click to confirm", DANGER)
            } else {
                ("Clear all", MUTED)
            };
            text(label, &fonts.mini_label, color, clear.rect);
            clear.glow(target, brush, 10.0, alpha);
        }

        // filters
        for (i, label) in FILTERS.into_iter().enumerate() {
            let chip = fx::zone(chip_rect(i));
            let on = FILTER.get() == i;
            fill(
                chip.rect,
                11.0,
                if on { LAVENDER } else { SURFACE },
                if on { 1.0 } else { 0.6 },
            );
            text(
                label,
                &fonts.mini_label,
                if on { DARK } else { MUTED },
                chip.rect,
            );
            chip.glow(target, brush, 11.0, alpha);
        }

        let list = matching(items);
        if list.is_empty() {
            let area = [PAD, ROW_Y, right - PAD, 186.0];
            fill(area, 14.0, SURFACE, 0.4);
            text("Nothing copied here yet", &fonts.body, MUTED, area);
            return;
        }

        let offset = OFFSET.get().min(list.len().saturating_sub(ROWS));
        let w = right - PAD - 10.0;
        let (mx, my) = fx::mouse_pos();

        for (row, &index) in list.iter().skip(offset).take(ROWS).enumerate() {
            let item = &items[index];
            let y = ROW_Y + STEP * row as f32;
            let hot = (PAD..PAD + w).contains(&mx) && (y..y + ROW_H).contains(&my);
            let copied = LAST_COPIED.get() == Some(index);
            let (title, detail) = describe(item);
            let (_, glyph, color) = KINDS[kind(item)];

            fx::zone([PAD, y, w, ROW_H]);
            fill(
                [PAD, y, w, ROW_H],
                10.0,
                SURFACE,
                if hot { 1.0 } else { 0.5 },
            );
            fill([PAD + 5.0, y + 4.0, 26.0, 26.0], 8.0, color, 1.0);
            text(
                glyph,
                &fonts.icon_centered,
                0xFFFFFF,
                [PAD + 5.0, y + 4.0, 26.0, 26.0],
            );

            let end = PAD + w - 120.0; // where the detail column starts
            let mut title_end = end - 6.0;
            if let Some(name) = item.strip_prefix(IMAGE) {
                title_end -= 62.0;
                THUMBS.with_borrow_mut(|cache| {
                    let thumb = cache
                        .entry(name.to_string())
                        .or_insert_with(|| thumbnail(name));
                    if let Some(t) = thumb {
                        draw_thumb(target, t, end - 62.0, y + 4.0, 56.0, 26.0, alpha);
                    }
                });
            }
            let area = [PAD + 40.0, y, title_end - PAD - 40.0, ROW_H];
            text(&title, &fonts.label, INK, area);

            let meta = [end, y, 88.0, ROW_H];
            if copied {
                text("Copied  \u{2713}", &fonts.mini_label, MINT, meta);
            } else {
                text(&detail, &fonts.mini_label, MUTED, meta);
            }

            if hot {
                let delete = fx::zone([PAD + w - 28.0, y + 6.0, 22.0, 22.0]);
                text("\u{E711}", &fonts.icon_centered, INK, delete.rect);
                delete.glow(target, brush, 7.0, alpha);
            }
        }

        if list.len() > ROWS {
            let track = STEP * ROWS as f32 - (STEP - ROW_H);
            let thumb = (track * ROWS as f32 / list.len() as f32).max(24.0);
            let progress = offset as f32 / (list.len() - ROWS) as f32;
            fill([right - 4.0, ROW_Y, 4.0, track], 2.0, SURFACE, 1.0);
            fill(
                [right - 4.0, ROW_Y + (track - thumb) * progress, 4.0, thumb],
                2.0,
                LAVENDER,
                1.0,
            );
        }
    });
}

pub fn click(x: f32, y: f32, width: f32) {
    let right = width - PAD;
    let hit = |[l, t, w, h]: [f32; 4]| (l..l + w).contains(&x) && (t..t + h).contains(&y);

    if hit([right - 100.0, 88.0, 100.0, 20.0]) {
        if armed() {
            ITEMS.with_borrow_mut(|items| {
                items.clear();
                save(items);
            });
            ARMED.set(None);
            OFFSET.set(0);
            LAST_COPIED.set(None);
        } else {
            ARMED.set(Some(std::time::Instant::now()));
        }
        return;
    }
    ARMED.set(None);

    if let Some(i) = (0..FILTERS.len()).find(|&i| hit(chip_rect(i))) {
        FILTER.set(i);
        OFFSET.set(0);
        return;
    }

    let w = right - PAD - 10.0;
    if !(PAD..PAD + w).contains(&x) || y < ROW_Y {
        return;
    }
    let row = ((y - ROW_Y) / STEP) as usize;
    if row >= ROWS || (y - ROW_Y) % STEP > ROW_H {
        return;
    }
    let list = ITEMS.with_borrow(|i| matching(i));
    let offset = OFFSET.get().min(list.len().saturating_sub(ROWS));
    let Some(&index) = list.get(offset + row) else {
        return;
    };

    if x >= PAD + w - 30.0 {
        ITEMS.with_borrow_mut(|items| {
            items.remove(index);
            save(items);
        });
        LAST_COPIED.set(None);
        return;
    }

    let Some(entry) = ITEMS.with_borrow(|i| i.get(index).cloned()) else {
        return;
    };
    if let Some(name) = entry.strip_prefix(IMAGE) {
        let Some(dib) = image_path(name).and_then(|p| fs::read(p).ok()) else {
            return;
        };
        put(CF_DIB, &dib);
    } else {
        copy(&entry);
    }
    LAST_COPIED.set(Some(index));
}

pub fn scroll(down: bool) {
    let last = ITEMS
        .with_borrow(|i| matching(i).len())
        .saturating_sub(ROWS);
    let next = if down {
        OFFSET.get() + 1
    } else {
        OFFSET.get().saturating_sub(1)
    };
    OFFSET.set(next.min(last));
}
