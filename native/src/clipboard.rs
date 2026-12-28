use crate::ui::{Fonts, rgba, rounded, utf16};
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
const IMAGE: char = '\u{1}'; // marks a history entry that points to an image file
const KEEP_IMAGES: usize = 10; // screenshots are big
const MAX_BYTES: usize = 40_000_000;
const THUMB: (i32, i32) = (96, 48); // twice the drawn size, sharp on scaled screens
const KEEP: usize = 30;
const MAX_CHARS: usize = 100_000;
const PAD: f32 = 16.0;
const TOP: f32 = 110.0;
const ROW: f32 = 31.0;
const ROWS: usize = 4;

thread_local! {
    static ITEMS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) }; // newest first
    static SCROLL: Cell<usize> = const { Cell::new(0) };
    static WINDOW: Cell<isize> = const { Cell::new(0) };
    static THUMBS: RefCell<HashMap<String, Option<Thumb>>> = RefCell::default();
}

#[derive(Clone)]
struct Thumb {
    size: (i32, i32),
    original: (i32, i32),
    pixels: Vec<u8>, // BGRA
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

// Deletes image files that are no longer in the history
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

// Clipboard text never contains NUL, so it works as a separator
fn save(items: &[String]) {
    let Some(path) = file() else { return };
    if let Some(folder) = path.parent() {
        let _ = fs::create_dir_all(folder);
    }
    let _ = fs::write(path, items.join("\0"));
    prune(items);
}

// Windows tells us when the clipboard changes, no polling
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

// The bytes of one clipboard format. The clipboard must be open.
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

// (width, height, where the pixels start, total length) of a packed DIB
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
    // rows are padded to 4 bytes
    let length = if compression == BI_RGB.0 || compression == BI_BITFIELDS.0 {
        (width as usize * bits).div_ceil(32) * 4 * height as usize
    } else {
        number(20)? as usize
    };
    let end = start.checked_add(length)?;
    (header >= 40 && width > 0 && height > 0 && end <= dib.len())
        .then_some((width, height, start, end))
}

// Saves a copied picture and returns its history entry
fn keep_image(mut dib: Vec<u8>) -> Option<String> {
    let (.., end) = layout(&dib)?;
    dib.truncate(end); // the memory block can be padded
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
        // password managers set this so history tools skip the secret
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
        // text wins: Office apps add a picture of the text too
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

pub fn capture() {
    let Some(entry) = read_entry() else { return };
    ITEMS.with_borrow_mut(|items| {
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
    SCROLL.set(0);
}

// Replaces the clipboard with one format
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
            // on success Windows owns the memory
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

// GDI does the decoding and shrinking, whatever the bit depth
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
            biHeight: -size.1, // top-down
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
            pixel[3] = 255; // screenshots often carry no alpha
        }
        SelectObject(dc, old);
        let _ = DeleteDC(dc);
        let _ = DeleteObject(bitmap.into());
        Some(Thumb {
            size,
            original: (width, height),
            pixels,
        })
    }
}

fn draw_thumb(target: &ID2D1RenderTarget, thumb: &Thumb, x: f32, y: f32, alpha: f32) {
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
        let (w, h) = (w as f32 / 2.0, h as f32 / 2.0);
        let top = y + (24.0 - h) / 2.0;
        let area = D2D_RECT_F {
            left: x,
            top,
            right: x + w,
            bottom: top + h,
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
    text("‹ Back", &fonts.date, 0x8bdfff, [PAD, 90.0, 90.0, 106.0]);

    ITEMS.with_borrow(|items| {
        if items.is_empty() {
            text(
                "Copy something and it shows up here",
                &fonts.date,
                0x888888,
                [PAD, 140.0, right, 180.0],
            );
            return;
        }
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
            if let Some(name) = item.strip_prefix(IMAGE) {
                // built once, then reused on every frame
                let thumb = THUMBS.with_borrow_mut(|t| {
                    t.entry(name.to_string())
                        .or_insert_with(|| thumbnail(name))
                        .clone()
                });
                let label = match &thumb {
                    Some(t) => {
                        draw_thumb(target, t, PAD + 10.0, y + 2.0, alpha);
                        format!("Image  {}×{}", t.original.0, t.original.1)
                    }
                    None => "Image (file missing)".to_string(),
                };
                text(
                    &label,
                    &fonts.date,
                    0xdddddd,
                    [PAD + 68.0, y + 6.0, right - 30.0, y + 22.0],
                );
                text(
                    "\u{E711}",
                    &fonts.icon,
                    0x777777,
                    [right - 22.0, y + 4.0, right - 8.0, y + 24.0],
                );
                continue;
            }
            // one line preview
            let preview: String = item.split_whitespace().flat_map(|w| [w, " "]).collect();
            let preview: String = preview.chars().take(120).collect();
            text(
                &preview,
                &fonts.date,
                0xdddddd,
                [PAD + 10.0, y + 6.0, right - 30.0, y + 22.0],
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

pub fn click(x: f32, y: f32, width: f32) {
    let right = width - PAD;
    if (86.0..108.0).contains(&y) && x >= right - 52.0 {
        ITEMS.with_borrow_mut(|items| {
            items.clear();
            save(items);
        });
        SCROLL.set(0);
    } else if y >= TOP && (PAD..=right).contains(&x) {
        let row = ((y - TOP) / ROW) as usize;
        let index = SCROLL.get() + row;
        let Some(entry) = ITEMS.with_borrow(|i| i.get(index).filter(|_| row < ROWS).cloned())
        else {
            return;
        };
        if x >= right - 30.0 {
            ITEMS.with_borrow_mut(|items| {
                items.remove(index);
                save(items);
            });
            scroll(false);
        } else if let Some(name) = entry.strip_prefix(IMAGE) {
            if let Some(dib) = image_path(name).and_then(|p| fs::read(p).ok()) {
                put(CF_DIB, &dib);
            }
        } else {
            copy(&entry);
        }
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
