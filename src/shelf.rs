// The Shelf: pinned files as a row of tiles with their real Windows icons
use crate::{
    fx,
    ui::{Fonts, rgba, rounded, utf16},
};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    thread,
    time::Instant,
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, SIZE, WPARAM},
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::*,
        },
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
        UI::{
            Shell::{
                IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_RESIZETOFIT,
                ShellExecuteW,
            },
            WindowsAndMessaging::{PostMessageW, SW_SHOWNORMAL, WM_APP},
        },
    },
    core::{PCWSTR, Result, w},
};
use windows_numerics::Vector2;

pub const WM_SHELF: u32 = WM_APP + 26;

const KEEP: usize = 50;
const PAD: f32 = 16.0;
const TOP: f32 = 116.0; // tiles
const TALL: f32 = 110.0;
const GAP: f32 = 10.0;
const SHOWN: usize = 6; // tiles in view
const ICON: i32 = 96; // pixels asked from Windows
const ART: f32 = 52.0; // size on screen

const INK: u32 = 0xfff6fa;
const MUTED: u32 = 0x9a93a8;
const ACCENT: u32 = 0xd8bbff;
const PINK: u32 = 0xffb3d9;
const RED: u32 = 0xff8a94;

pub(crate) struct Icon {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Vec<u8>, // premultiplied BGRA
}

struct Item {
    path: String,
    folder: bool,
    missing: bool,
    icon: Option<Option<Icon>>, // None = not asked yet
    bitmap: Option<ID2D1Bitmap>,
    caption: Option<(f32, IDWriteTextLayout)>,
    added: Option<Instant>,
    lift: f32, // 0 = resting, 1 = hovered
    at: Option<f32>,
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
            icon: None,
            bitmap: None,
            caption: None,
            added: None,
            lift: 0.0,
            at: None,
        }
    }

    fn name(&self) -> String {
        let name = Path::new(&self.path)
            .file_name()
            .map_or_else(|| self.path.clone(), |n| n.to_string_lossy().into_owned());
        if name.chars().count() > 30 {
            name.chars().take(28).collect::<String>() + "…"
        } else {
            name
        }
    }
}

static TARGET_HWND: OnceLock<isize> = OnceLock::new();
static ICON_QUEUE: Mutex<Vec<(String, Option<Icon>)>> = Mutex::new(Vec::new());

thread_local! {
    static ITEMS: RefCell<Vec<Item>> = const { RefCell::new(Vec::new()) }; // newest first
    static LOADING: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static SCROLL: Cell<usize> = const { Cell::new(0) };
    static SLIDE: Cell<f32> = const { Cell::new(0.0) }; // follows SCROLL smoothly
    static DRAGGING: Cell<bool> = const { Cell::new(false) };
    static MOVING: Cell<bool> = const { Cell::new(false) };
    static DRAWN: Cell<Option<Instant>> = const { Cell::new(None) };
}

#[derive(Clone, Copy)]
struct Held {
    index: usize,
    start: f32, // where the press began
    grab: f32,  // distance from the tile's left edge
    moved: bool,
}

thread_local!(static HELD: Cell<Option<Held>> = const { Cell::new(None) });

pub fn press(x: f32, y: f32, width: f32) {
    HELD.set(None);
    if !(TOP - 4.0..TOP + TALL).contains(&y) || !(PAD..width - PAD).contains(&x) {
        return;
    }
    let w = tile_width(width);
    let place = (x - PAD) / (w + GAP) + SLIDE.get();
    let index = place as usize;
    let grab = (place - index as f32) * (w + GAP);
    let on_button = y < TOP + 22.0 && (grab <= 26.0 || grab >= w - 26.0);
    if grab <= w && !on_button && index < ITEMS.with_borrow(Vec::len) {
        HELD.set(Some(Held {
            index,
            start: x,
            grab,
            moved: false,
        }));
    }
}

pub fn drag(x: f32, width: f32) -> bool {
    let Some(mut held) = HELD.get() else {
        return false;
    };
    held.moved |= (x - held.start).abs() > 6.0;
    if held.moved {
        let w = tile_width(width);
        let place = (x - held.grab + w / 2.0 - PAD) / (w + GAP) + SLIDE.get();
        ITEMS.with_borrow_mut(|items| {
            let to = (place.max(0.0) as usize).min(items.len().saturating_sub(1));
            if to != held.index && held.index < items.len() {
                let item = items.remove(held.index);
                items.insert(to, item);
                held.index = to;
            }
        });
    }
    HELD.set(Some(held));
    held.moved
}

// True if a tile was dragged, so it doesn't also open
pub fn release() -> bool {
    let moved = HELD.take().is_some_and(|h| h.moved);
    if moved {
        ITEMS.with_borrow(|items| save(items));
    }
    moved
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

pub fn start(hwnd: HWND) {
    let _ = TARGET_HWND.set(hwnd.0 as isize);
    let Some(data) = file().and_then(|p| fs::read_to_string(p).ok()) else {
        return;
    };
    let items = data
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(|p| Item::new(p.to_string()));
    ITEMS.set(items.collect());
}

pub fn drain_icons() {
    let ready = {
        let Ok(mut queue) = ICON_QUEUE.lock() else {
            return;
        };
        std::mem::take(&mut *queue)
    };
    if ready.is_empty() {
        return;
    }
    LOADING.with_borrow_mut(|loading| {
        ITEMS.with_borrow_mut(|items| {
            for (path, icon) in ready {
                loading.remove(&path);
                if let Some(item) = items.iter_mut().find(|i| i.path == path) {
                    item.icon = Some(icon);
                    item.bitmap = None;
                }
            }
        });
    });
}

// Files dropped on the island. Only their paths are kept, nothing is copied.
pub fn add(paths: Vec<String>) {
    ITEMS.with_borrow_mut(|items| {
        for path in paths.into_iter().rev() {
            items.retain(|i| i.path != path);
            let mut item = Item::new(path);
            item.added = Some(Instant::now());
            items.insert(0, item);
        }
        items.truncate(KEEP);
        save(items);
    });
    SCROLL.set(0);
}

pub fn dragging() -> bool {
    DRAGGING.get()
}

pub fn set_dragging(on: bool) {
    DRAGGING.set(on);
}

pub fn animating() -> bool {
    MOVING.get() || DRAGGING.get()
}

pub(crate) fn load_icon(path: &str) -> Result<Icon> {
    load_icon_sized(path, ICON)
}

pub(crate) fn load_icon_sized(path: &str, size: i32) -> Result<Icon> {
    let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
    unsafe {
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None)?;
        let bitmap = factory.GetImage(SIZE { cx: size, cy: size }, SIIGBF_RESIZETOFIT)?;

        let mut shape = BITMAP::default();
        GetObjectW(
            bitmap.into(),
            size_of::<BITMAP>() as i32,
            Some((&raw mut shape).cast()),
        );
        let (width, height) = (shape.bmWidth, shape.bmHeight);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top row first
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        let dc = CreateCompatibleDC(None);
        GetDIBits(
            dc,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(dc);
        let _ = DeleteObject(bitmap.into());

        // some thumbnails come without any transparency information
        if pixels.chunks_exact(4).all(|p| p[3] == 0) {
            pixels.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        }
        Ok(Icon {
            width: width as u32,
            height: height as u32,
            pixels,
        })
    }
}

// Asks Windows only for tiles in view on a worker thread so the UI never freezes
fn load_visible() {
    let wanted: Vec<String> = LOADING.with_borrow_mut(|loading| {
        ITEMS.with_borrow(|items| {
            items
                .iter()
                .skip(SCROLL.get())
                .take(SHOWN)
                .filter_map(|i| {
                    (i.icon.is_none() && loading.insert(i.path.clone())).then(|| i.path.clone())
                })
                .collect()
        })
    });
    if wanted.is_empty() {
        return;
    }
    thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let hwnd = TARGET_HWND.get().copied().unwrap_or(0);
        for path in wanted {
            let icon = load_icon(&path).ok();
            if let Ok(mut queue) = ICON_QUEUE.lock() {
                queue.push((path, icon));
            }
            if hwnd != 0 {
                unsafe {
                    let _ =
                        PostMessageW(Some(HWND(hwnd as *mut _)), WM_SHELF, WPARAM(0), LPARAM(0));
                }
            }
        }
        unsafe { CoUninitialize() };
    });
}

fn draw_icon(target: &ID2D1RenderTarget, item: &mut Item, (cx, cy): (f32, f32), alpha: f32) {
    let Some(Some(icon)) = &item.icon else {
        return;
    };
    if item.bitmap.is_none() {
        let properties = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let size = D2D_SIZE_U {
            width: icon.width,
            height: icon.height,
        };
        unsafe {
            let pixels = icon.pixels.as_ptr().cast();
            item.bitmap = target
                .CreateBitmap(size, Some(pixels), icon.width * 4, &properties)
                .ok();
        }
    }
    let Some(bitmap) = &item.bitmap else {
        return;
    };
    // keep the shape of photos and videos
    let fit = ART / icon.width.max(icon.height).max(1) as f32;
    let (w, h) = (icon.width as f32 * fit, icon.height as f32 * fit);
    let area = D2D_RECT_F {
        left: cx - w / 2.0,
        top: cy - h / 2.0,
        right: cx + w / 2.0,
        bottom: cy + h / 2.0,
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
}

// The name under a tile: centered, two lines at most
fn caption(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    item: &mut Item,
    (x, y, w): (f32, f32, f32),
) -> Result<()> {
    let needs_build = item
        .caption
        .as_ref()
        .is_none_or(|(cw, _)| (*cw - w).abs() > 0.5);
    if needs_build {
        let name = item.name();
        let layout = unsafe {
            let layout = fonts
                .dwrite
                .CreateTextLayout(&utf16(&name), &fonts.date, w, 30.0)?;
            layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
            layout
        };
        item.caption = Some((w, layout));
    }
    if let Some((_, layout)) = &item.caption {
        unsafe {
            target.DrawTextLayout(
                Vector2 { X: x, Y: y },
                layout,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
    }
    Ok(())
}

fn tile_width(width: f32) -> f32 {
    (width - PAD * 2.0 - GAP * (SHOWN - 1) as f32) / SHOWN as f32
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
    let panel = |x: f32, y: f32, w: f32, h: f32, r: f32, color: u32, a: f32| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
        target.FillRoundedRectangle(&rounded(x, y, w, h, r), brush);
    };
    let right = width - PAD;
    let middle = width / 2.0;

    load_visible();

    // time since the last frame, for the easing below
    let now = Instant::now();
    let step = DRAWN
        .replace(Some(now))
        .map_or(0.0, |l| (now - l).as_secs_f32().min(0.05));
    let animations = crate::prefs::read(|p| p.animations);
    let ease = if animations {
        (step * 14.0).min(1.0)
    } else {
        1.0
    };
    let mut moving = false;

    let count = ITEMS.with_borrow(Vec::len);

    // ---- header ----
    text(
        "Shelf",
        &fonts.time,
        INK,
        [PAD + 8.0, 88.0, PAD + 60.0, 108.0],
    );
    if count > 0 {
        let label = format!("{count} pinned");
        text(
            &label,
            &fonts.date,
            MUTED,
            [PAD + 58.0, 89.0, PAD + 200.0, 108.0],
        );
        let hot = fx::zone([right - 66.0, 88.0, 66.0, 20.0]);
        let [x, y, w, h] = hot.rect;
        panel(x, y, w, h, h / 2.0, RED, 0.12 + 0.12 * hot.amount);
        text(
            "Clear all",
            &fonts.body,
            RED,
            [right - 66.0, 88.0, right, 107.0],
        );
    }

    // ---- while files hover over the island ----
    if DRAGGING.get() {
        let t = fx::seconds();
        let pulse = 0.5 + 0.5 * (t * 4.0).sin();
        panel(
            PAD,
            TOP,
            right - PAD,
            128.0,
            20.0,
            ACCENT,
            0.10 + 0.07 * pulse,
        );
        let y = TOP + 26.0 + (t * 6.0).sin() * 4.0;
        panel(middle - 24.0, y, 48.0, 48.0, 24.0, PINK, 0.25);
        text(
            "\u{E896}",
            &fonts.icon_centered,
            INK,
            [middle - 24.0, y, middle + 24.0, y + 48.0],
        );
        text(
            "Let go to pin it here",
            &fonts.body,
            INK,
            [PAD, TOP + 92.0, right, TOP + 112.0],
        );
        MOVING.set(false);
        return;
    }

    if count == 0 {
        panel(PAD, TOP, right - PAD, 128.0, 20.0, 0xffffff, 0.04);
        panel(middle - 24.0, TOP + 24.0, 48.0, 48.0, 24.0, ACCENT, 0.16);
        text(
            "\u{E81E}",
            &fonts.icon_centered,
            ACCENT,
            [middle - 24.0, TOP + 24.0, middle + 24.0, TOP + 72.0],
        );
        text(
            "Drag files or folders onto the island",
            &fonts.body,
            INK,
            [PAD, TOP + 82.0, right, TOP + 102.0],
        );
        MOVING.set(false);
        return;
    }

    // ---- tiles ----
    let w = tile_width(width);
    let goal = SCROLL.get() as f32;
    let slide = SLIDE.get() + (goal - SLIDE.get()) * ease;
    let slide = if (goal - slide).abs() < 0.005 {
        goal
    } else {
        slide
    };
    SLIDE.set(slide);
    moving |= slide != goal;

    let (mx, my) = fx::mouse_pos();
    let mut hovered = None;

    let clip = D2D_RECT_F {
        left: PAD - 1.0,
        top: TOP - 8.0,
        right: right + 1.0,
        bottom: TOP + TALL + 8.0,
    };
    unsafe { target.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };

    ITEMS.with_borrow_mut(|items| {
        let held = HELD.get().filter(|h| h.moved);
        let mut order: Vec<usize> = (0..items.len()).collect();
        // the carried tile is drawn last, so it stays on top
        if let Some(h) = held
            && h.index < order.len()
        {
            order.remove(h.index);
            order.push(h.index);
        }
        for i in order {
            let item = &mut items[i];
            let carried = held.is_some_and(|h| h.index == i);
            let slot = i as f32;
            let mut at = item.at.unwrap_or(slot);
            if let Some(h) = held.filter(|_| carried) {
                at = (mx - h.grab - PAD) / (w + GAP) + slide;
            } else {
                at += (slot - at) * ease;
                if (slot - at).abs() < 0.005 {
                    at = slot;
                }
            }
            item.at = Some(at);
            moving |= carried || at != slot;
            let x = PAD + (at - slide) * (w + GAP);
            if x + w < PAD || x > right {
                continue;
            }
            let over =
                held.is_none() && (x..x + w).contains(&mx) && (TOP - 4.0..TOP + TALL).contains(&my);
            let lift_to = if over || carried { 1.0 } else { 0.0 };
            item.lift += (lift_to - item.lift) * ease;
            if (lift_to - item.lift).abs() < 0.01 {
                item.lift = lift_to;
            }
            moving |= item.lift != lift_to;

            // new arrivals rise into place
            let arrive = item.added.map_or(1.0, |a| {
                if animations {
                    (a.elapsed().as_secs_f32() / 0.45).min(1.0)
                } else {
                    1.0
                }
            });
            if arrive >= 1.0 {
                item.added = None;
            }
            moving |= arrive < 1.0;
            let fade = arrive * alpha;
            let y = TOP + (1.0 - arrive).powi(3) * 26.0 - 4.0 * item.lift;

            // soft shadow grows as the tile lifts
            panel(
                x + 8.0,
                TOP + TALL - 2.0,
                w - 16.0,
                6.0,
                3.0,
                0x000000,
                0.25 * item.lift,
            );
            panel(
                x,
                y,
                w,
                TALL,
                16.0,
                0xffffff,
                (0.05 + 0.05 * item.lift) * arrive,
            );
            fx::zone([x, y, w, TALL]);

            let center = (x + w / 2.0, y + 40.0);
            let dim = if item.missing { 0.35 } else { 1.0 };
            if matches!(&item.icon, Some(Some(_))) {
                draw_icon(target, item, center, fade * dim);
            } else {
                let glyph = if item.folder { "\u{E8B7}" } else { "\u{E7C3}" };
                let area = [x, y + 28.0, x + w, y + 52.0];
                text(glyph, &fonts.icon_centered, ACCENT, area);
            }
            let color = if item.missing { MUTED } else { INK };
            unsafe { brush.SetColor(&rgba(color, fade)) };
            if let Err(e) = caption(target, brush, fonts, item, (x + 6.0, y + 72.0, w - 12.0)) {
                eprintln!("shelf name failed: {e}");
            }

            if over {
                hovered = Some(item.path.clone());
                // show in Explorer on the left, unpin on the right
                for (bx, glyph, tint) in [
                    (x + 4.0, "\u{E838}", ACCENT),
                    (x + w - 24.0, "\u{E711}", RED),
                ] {
                    let hot = fx::zone([bx, y + 4.0, 20.0, 20.0]);
                    let [hx, hy, hw, hh] = hot.rect;
                    panel(hx, hy, hw, hh, hw / 2.0, 0x1e1b24, 0.85);
                    panel(hx, hy, hw, hh, hw / 2.0, tint, 0.16 + 0.25 * hot.amount);
                    text(
                        glyph,
                        &fonts.icon_centered,
                        tint,
                        [bx, y + 4.0, bx + 20.0, y + 24.0],
                    );
                }
            }
        }
    });
    unsafe { target.PopAxisAlignedClip() };
    MOVING.set(moving);

    // ---- footer: full path of the hovered file, and where you are ----
    let line = hovered.unwrap_or_else(|| "Click to open  ·  Scroll for more".into());
    text(
        &line,
        &fonts.date,
        MUTED,
        [PAD + 8.0, 232.0, right - 90.0, 248.0],
    );
    if count > SHOWN {
        let track = 70.0;
        let thumb = track * SHOWN as f32 / count as f32;
        let at = (track - thumb) * slide / (count - SHOWN) as f32;
        panel(right - track, 239.0, track, 4.0, 2.0, 0xffffff, 0.08);
        panel(right - track + at, 239.0, thumb, 4.0, 2.0, ACCENT, 0.8);
    }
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

pub fn click(lp: LPARAM, scale: f32, width: f32) {
    let x = f32::from(lp.0 as i16) / scale;
    let y = f32::from((lp.0 >> 16) as i16) / scale;
    let right = width - PAD;
    let count = ITEMS.with_borrow(Vec::len);

    if count > 0 && (88.0..108.0).contains(&y) && (right - 66.0..right).contains(&x) {
        ITEMS.with_borrow_mut(|items| {
            items.clear();
            save(items);
        });
        SCROLL.set(0);
        return;
    }
    if !(TOP - 4.0..TOP + TALL).contains(&y) || !(PAD..right).contains(&x) {
        return;
    }
    let w = tile_width(width);
    let place = (x - PAD) / (w + GAP) + SCROLL.get() as f32;
    let index = place as usize;
    let inside = (place - index as f32) * (w + GAP); // from the tile's left edge
    if inside > w {
        return; // the gap between tiles
    }
    let path = ITEMS.with_borrow(|i| i.get(index).map(|i| i.path.clone()));
    let Some(path) = path else { return };

    // a hovered tile sits 4px higher, and so do its buttons
    let top_row = y < TOP + 22.0;
    if top_row && inside >= w - 26.0 {
        ITEMS.with_borrow_mut(|items| {
            items.remove(index);
            save(items);
        });
        SCROLL.set(SCROLL.get().min((count - 1).saturating_sub(SHOWN)));
    } else if top_row && inside <= 26.0 {
        reveal(&path);
    } else {
        open(&path);
    }
}

pub fn scroll(down: bool) {
    let last = ITEMS.with_borrow(|i| i.len().saturating_sub(SHOWN));
    let next = if down {
        SCROLL.get() + 1
    } else {
        SCROLL.get().saturating_sub(1)
    };
    SCROLL.set(next.min(last));
}
