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
const TOP: f32 = 114.0;
const CARD_H: f32 = 134.0;
const GAP: f32 = 8.0;
const COLS: usize = 3;
const LINE: usize = 24;

const ACCENT: u32 = 0xD4BBFF;
const ACCENT_TEXT: u32 = 0xFFE599;
const ACCENT_LINK: u32 = 0xA6DAFF;
const ACCENT_IMG: u32 = 0xFFB3D9;
const ACCENT_OK: u32 = 0x9DF3C4;
const ROW_BG: u32 = 0x211D2A;
const CHIP_BG: u32 = 0x302A3B;
const INK_MAIN: u32 = 0xFFF6FA;
const INK_SUB: u32 = 0xA69DB2;
const INK_DARK: u32 = 0x1E1B24;

// Neighbouring cards always get different colors.
const CANDY: [u32; 4] = [0x9DF3C4, 0xA6DAFF, 0xFFB3D9, 0xFFC09A];

thread_local! {
    static ITEMS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static OFFSET: Cell<usize> = const { Cell::new(0) };
    static LAST_COPIED: Cell<Option<usize>> = const { Cell::new(None) };
    static WINDOW: Cell<isize> = const { Cell::new(0) };
    static THUMBS: RefCell<HashMap<String, Option<Thumb>>> = RefCell::default();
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

fn save(items: &[String]) {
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
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };

    let (w, h) = thumb.size;
    let size = D2D_SIZE_U {
        width: w as u32,
        height: h as u32,
    };

    unsafe {
        let data = Some(thumb.pixels.as_ptr().cast());

        let Ok(bitmap) = target.CreateBitmap(size, data, w as u32 * 4, &props) else {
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

        target.DrawBitmap(
            &bitmap,
            Some(&area),
            alpha,
            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            None,
        );
    }
}

pub fn capture() {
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

    OFFSET.set(0);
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

/// Returns (icon, color, title, subtitle).
fn describe(item: &str) -> (&'static str, u32, String, String) {
    let text = item.trim();

    if text.starts_with("http://") || text.starts_with("https://") {
        let url = text.split_once("://").map_or(text, |(_, rest)| rest);
        let (host, path) = url.split_once('/').unwrap_or((url, ""));
        let subtitle = format!("Link  \u{B7}  /{}", truncate(path, 48));
        return ("\u{E71B}", ACCENT_LINK, truncate(host, 48), subtitle);
    }

    // Prefer a named declaration as the title of a code snippet.
    let declaration = text.lines().map(str::trim).find(|line| {
        let line = line
            .trim_start_matches("export ")
            .trim_start_matches("default ")
            .trim_start_matches("pub ")
            .trim_start_matches("async ");

        [
            "fn ",
            "struct ",
            "enum ",
            "impl ",
            "const ",
            "static ",
            "function ",
            "class ",
            "interface ",
        ]
        .iter()
        .any(|p| line.starts_with(p))
    });

    let is_code = declaration.is_some()
        || text.starts_with("use ")
        || text.starts_with("import ")
        || text.contains("=>")
        || (text.contains('{') && text.contains('}'));

    let title = declaration
        .or_else(|| text.lines().next())
        .unwrap_or(text)
        .trim_end_matches(['{', ';', ',', ' ']);

    let (icon, color, kind) = if is_code {
        ("\u{E943}", ACCENT, "Code")
    } else {
        ("\u{E8A5}", ACCENT_TEXT, "Text")
    };

    let lines = text.lines().count();
    let size = if lines > 1 {
        format!("{lines} lines")
    } else {
        format!("{} chars", text.chars().count())
    };

    (
        icon,
        color,
        truncate(title, 54),
        format!("{kind}  \u{B7}  {size}"),
    )
}

/// Up to four preview lines, starting at the most telling one.
fn preview(item: &str, title: &str) -> Vec<String> {
    let mut lines: Vec<&str> = item
        .lines()
        .map(str::trim)
        .filter(|l| l.chars().any(char::is_alphanumeric))
        .collect();

    let first = lines.iter().position(|l| l.starts_with(title)).unwrap_or(0);
    lines.drain(..first);

    // A single long line wraps across the card.
    if lines.len() == 1 {
        let chars: Vec<char> = lines[0].chars().collect();
        return chars
            .chunks(LINE)
            .take(4)
            .map(|c| c.iter().collect())
            .collect();
    }

    lines.iter().take(4).map(|l| truncate(l, LINE)).collect()
}

fn card_width(width: f32) -> f32 {
    (width - PAD * 2.0 - GAP * (COLS as f32 - 1.0)) / COLS as f32
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    let fill = |x: f32, y: f32, w: f32, h: f32, r: f32, color: u32| unsafe {
        brush.SetColor(&rgba(color, alpha));
        target.FillRoundedRectangle(&rounded(x, y, w, h, r), brush);
    };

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

    let right = width - PAD;

    fill(PAD, 88.0, 62.0, 20.0, 10.0, CHIP_BG);
    text(
        "\u{2039} Back",
        &fonts.mini_label,
        INK_MAIN,
        [PAD, 88.0, PAD + 62.0, 108.0],
    );
    text(
        "Clipboard",
        &fonts.tile_title,
        INK_MAIN,
        [PAD + 72.0, 88.0, PAD + 140.0, 108.0],
    );

    ITEMS.with_borrow(|items| {
        if items.is_empty() {
            fill(PAD, TOP, right - PAD, CARD_H, 12.0, ROW_BG);
            text(
                "Clipboard is empty",
                &fonts.body,
                INK_MAIN,
                [PAD, TOP + 40.0, right, TOP + 65.0],
            );
            text(
                "Copy text, links, or screenshots to see them here",
                &fonts.mini_label,
                INK_SUB,
                [PAD, TOP + 70.0, right, TOP + 92.0],
            );
            return;
        }

        text(
            &items.len().to_string(),
            &fonts.mini_label,
            INK_SUB,
            [PAD + 134.0, 89.0, PAD + 164.0, 107.0],
        );
        fx::zone([right - 55.0, 89.0, 55.0, 18.0]).glow(target, brush, 9.0, alpha);
        text(
            "Clear all",
            &fonts.mini_label,
            INK_SUB,
            [right - 55.0, 89.0, right, 107.0],
        );

        let offset = OFFSET.get();
        let cw = card_width(width);

        for (col, item) in items.iter().skip(offset).take(COLS).enumerate() {
            let x = PAD + (cw + GAP) * col as f32;
            let copied = LAST_COPIED.get() == Some(offset + col);

            let (icon, _, kind, size, lines) = if item.starts_with(IMAGE) {
                (
                    "\u{EB9F}",
                    ACCENT_IMG,
                    "Image".to_string(),
                    "Screenshot".to_string(),
                    Vec::new(),
                )
            } else {
                let (icon, color, title, subtitle) = describe(item);
                let (kind, size) = subtitle
                    .split_once("  \u{B7}  ")
                    .unwrap_or((subtitle.as_str(), ""));
                let title = title.trim_end_matches('\u{2026}');
                (
                    icon,
                    color,
                    kind.to_string(),
                    size.to_string(),
                    preview(item, title),
                )
            };

            let color = CANDY[(offset + col) % CANDY.len()];

            // Tinted card with a soft border
            fill(x, TOP, cw, CARD_H, 14.0, ROW_BG);
            unsafe {
                let card = rounded(x, TOP, cw, CARD_H, 14.0);
                brush.SetColor(&rgba(color, 0.12 * alpha));
                target.FillRoundedRectangle(&card, brush);
                brush.SetColor(&rgba(color, 0.40 * alpha));
                target.DrawRoundedRectangle(&card, brush, 1.0, None);
            }

            // Header
            fill(x + 8.0, TOP + 8.0, 30.0, 30.0, 9.0, color);
            text(
                icon,
                &fonts.icon_centered,
                INK_DARK,
                [x + 15.0, TOP + 15.0, x + 31.0, TOP + 31.0],
            );
            text(
                &kind,
                &fonts.date,
                INK_MAIN,
                [x + 46.0, TOP + 14.0, x + cw - 34.0, TOP + 32.0],
            );
            text(
                "\u{E711}",
                &fonts.icon_centered,
                INK_SUB,
                [x + cw - 27.0, TOP + 10.0, x + cw - 11.0, TOP + 26.0],
            );

            // Body
            if let Some(name) = item.strip_prefix(IMAGE) {
                let thumb = THUMBS.with_borrow_mut(|t| {
                    t.entry(name.to_string())
                        .or_insert_with(|| thumbnail(name))
                        .clone()
                });
                match &thumb {
                    Some(t) => draw_thumb(target, t, x + 10.0, TOP + 44.0, cw - 20.0, 56.0, alpha),
                    None => text(
                        "Image missing",
                        &fonts.tile_sub,
                        INK_SUB,
                        [x + 12.0, TOP + 56.0, x + cw - 12.0, TOP + 74.0],
                    ),
                }
            } else {
                for (i, line) in lines.iter().enumerate() {
                    let y = TOP + 44.0 + 15.0 * i as f32;
                    let ink = if i == 0 { INK_MAIN } else { INK_SUB };
                    text(
                        line,
                        &fonts.tile_sub,
                        ink,
                        [x + 12.0, y, x + cw - 10.0, y + 16.0],
                    );
                }
            }

            // Footer
            text(
                &size,
                &fonts.tile_sub,
                color,
                [x + 12.0, TOP + 110.0, x + cw - 44.0, TOP + 126.0],
            );

            fill(
                x + cw - 36.0,
                TOP + 105.0,
                26.0,
                24.0,
                8.0,
                if copied { ACCENT_OK } else { color },
            );
            let mark = if copied { "\u{E73E}" } else { "\u{E8C8}" };
            text(
                mark,
                &fonts.icon_centered,
                INK_DARK,
                [x + cw - 31.0, TOP + 108.0, x + cw - 15.0, TOP + 124.0],
            );

            // hover: the whole card copies, the two small buttons on top
            fx::zone([x, TOP, cw, CARD_H]).glow(target, brush, 14.0, alpha);
            fx::zone([x + cw - 30.0, TOP + 7.0, 22.0, 22.0]).glow(target, brush, 11.0, alpha);
            fx::zone([x + cw - 36.0, TOP + 105.0, 26.0, 24.0]).glow(target, brush, 8.0, alpha);
        }

        if items.len() > COLS {
            let track = right - PAD;
            let thumb_w = (track * COLS as f32 / items.len() as f32).max(30.0);
            let progress = offset as f32 / (items.len() - COLS) as f32;

            fill(PAD, TOP + CARD_H + 4.0, track, 3.0, 1.5, CHIP_BG);
            fill(
                PAD + (track - thumb_w) * progress,
                TOP + CARD_H + 4.0,
                thumb_w,
                3.0,
                1.5,
                ACCENT,
            );
        }
    });
}

pub fn click(x: f32, y: f32, width: f32) {
    let right = width - PAD;

    if (86.0..108.0).contains(&y) && x >= right - 55.0 {
        ITEMS.with_borrow_mut(|items| {
            items.clear();
            save(items);
        });
        OFFSET.set(0);
        LAST_COPIED.set(None);
        return;
    }

    let len = ITEMS.with_borrow(Vec::len);
    let cw = card_width(width);

    if !(TOP..=TOP + CARD_H).contains(&y) {
        return;
    }

    let card_x = |col: usize| PAD + (cw + GAP) * col as f32;
    let Some(col) = (0..COLS).find(|&c| (card_x(c)..=card_x(c) + cw).contains(&x)) else {
        return;
    };

    let index = OFFSET.get() + col;
    let Some(entry) = ITEMS.with_borrow(|i| i.get(index).cloned()) else {
        return;
    };

    // Delete
    if x >= card_x(col) + cw - 34.0 && y <= TOP + 32.0 {
        ITEMS.with_borrow_mut(|items| {
            items.remove(index);
            save(items);
        });
        OFFSET.set(OFFSET.get().min(len.saturating_sub(COLS + 1)));
        LAST_COPIED.set(None);
        return;
    }

    // Anywhere else on the row copies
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
    let last = ITEMS.with_borrow(Vec::len).saturating_sub(COLS);
    let next = if down {
        OFFSET.get() + 1
    } else {
        OFFSET.get().saturating_sub(1)
    };
    OFFSET.set(next.min(last));
}
