// Draw on screen: one overlay across every monitor, with its own toolbar
use crate::ui::{Fonts, rgba, rounded, utf16};
use std::cell::{Cell, RefCell};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::*,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, Result, w},
};
use windows_numerics::Vector2;

const CLEAR: u32 = 0x0100_0000; // alpha 1/255: invisible, but still catches the mouse
const UNDO_PIXELS: usize = 30_000_000; // about 120 MB of history at most
const COLORS: [u32; 6] = [0xff5c6c, 0xffc94a, 0x5fe39a, 0x5cc8ff, 0xffffff, 0x141218];
const SIZES: [f32; 3] = [2.0, 4.0, 9.0]; // brush radius

#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Pen,
    Marker,
    Line,
    Arrow,
    Square,
    Circle,
    Eraser,
}

impl Tool {
    // shapes redraw themselves while you drag, the rest leave a trail
    fn shape(self) -> bool {
        matches!(self, Tool::Line | Tool::Arrow | Tool::Square | Tool::Circle)
    }
}

thread_local! {
    static OVERLAY: Cell<isize> = const { Cell::new(0) };
    static DOC: RefCell<Option<Doc>> = const { RefCell::new(None) };
    static BAR: RefCell<Option<BarArt>> = const { RefCell::new(None) };
    static TOOL: Cell<Tool> = const { Cell::new(Tool::Pen) };
    static COLOR: Cell<usize> = const { Cell::new(0) };
    static SIZE: Cell<usize> = const { Cell::new(1) };
    static HOVER: Cell<Option<usize>> = const { Cell::new(None) }; // toolbar item
}

type Point = (f32, f32);

// ---------------- the drawing ----------------

struct Patch {
    area: RECT,
    pixels: Vec<u32>,
}

struct Doc {
    dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u32, // what you see, premultiplied ARGB
    width: i32,
    height: i32,
    scale: f32,
    base: Vec<u32>, // the drawing without the stroke in progress
    mask: Vec<u8>,  // how much of each pixel that stroke covers
    touched: RECT,  // where the stroke has been
    inked: RECT,    // everywhere anything was ever drawn
    start: Point,
    last: Option<Point>,
    undo: Vec<Patch>,
    redo: Vec<Patch>,
}

const NOTHING: RECT = RECT {
    left: i32::MAX,
    top: i32::MAX,
    right: i32::MIN,
    bottom: i32::MIN,
};

fn empty(r: RECT) -> bool {
    r.left >= r.right || r.top >= r.bottom
}

fn union(a: RECT, b: RECT) -> RECT {
    RECT {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

// Blends the stroke over one premultiplied pixel
fn blend(under: u32, cover: u8) -> u32 {
    let tool = TOOL.get();
    let strength = if tool == Tool::Marker { 0.38 } else { 1.0 };
    let amount = f32::from(cover) / 255.0 * strength;
    let color = COLORS[COLOR.get()];
    let ink = [color & 0xff, (color >> 8) & 0xff, (color >> 16) & 0xff, 255];
    let old = under.to_le_bytes();
    let new = u32::from_le_bytes(std::array::from_fn(|i| {
        let ink = if tool == Tool::Eraser {
            0.0
        } else {
            ink[i] as f32
        };
        (ink * amount + f32::from(old[i]) * (1.0 - amount)).round() as u8
    }));
    if new >> 24 == 0 { CLEAR } else { new }
}

// The straight pieces a shape is made of
fn outline(tool: Tool, a: Point, b: Point, head: f32) -> Vec<(Point, Point)> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    match tool {
        Tool::Square => {
            let (c, d) = ((b.0, a.1), (a.0, b.1));
            vec![(a, c), (c, b), (b, d), (d, a)]
        }
        Tool::Circle => {
            let center = (a.0 + dx / 2.0, a.1 + dy / 2.0);
            let at = |i: i32| {
                let angle = i as f32 / 96.0 * std::f32::consts::TAU;
                (
                    center.0 + angle.cos() * dx.abs() / 2.0,
                    center.1 + angle.sin() * dy.abs() / 2.0,
                )
            };
            (0..96).map(|i| (at(i), at(i + 1))).collect()
        }
        Tool::Arrow => {
            let angle = dy.atan2(dx);
            let head = head.min(dx.hypot(dy) * 0.5);
            let wing = |turn: f32| {
                let way = angle + std::f32::consts::PI + turn;
                (b.0 + way.cos() * head, b.1 + way.sin() * head)
            };
            vec![(a, b), (b, wing(0.5)), (b, wing(-0.5))]
        }
        _ => vec![(a, b)],
    }
}

// Holding Shift: 45 degree lines, perfect squares and circles
fn constrain(tool: Tool, a: Point, b: Point) -> Point {
    if unsafe { GetKeyState(i32::from(VK_SHIFT.0)) } >= 0 {
        return b;
    }
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    if matches!(tool, Tool::Square | Tool::Circle) {
        let side = dx.abs().max(dy.abs());
        (a.0 + side * dx.signum(), a.1 + side * dy.signum())
    } else {
        let step = std::f32::consts::FRAC_PI_4;
        let angle = (dy.atan2(dx) / step).round() * step;
        let length = dx.hypot(dy);
        (a.0 + angle.cos() * length, a.1 + angle.sin() * length)
    }
}

impl Doc {
    fn pixels(&self) -> &'static mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.width * self.height) as usize) }
    }

    fn rows(&self, area: RECT) -> impl Iterator<Item = std::ops::Range<usize>> + use<> {
        let width = self.width;
        (area.top..area.bottom)
            .map(move |y| (y * width + area.left) as usize..(y * width + area.right) as usize)
    }

    // Round-capped, antialiased lines. Returns the area they cover.
    fn paint(&mut self, lines: &[(Point, Point)], radius: f32) -> RECT {
        let pixels = self.pixels();
        let mut all = NOTHING;
        for &(from, to) in lines {
            // short pieces keep the boxes we scan small
            let parts = ((to.0 - from.0).hypot(to.1 - from.1) / 48.0)
                .ceil()
                .max(1.0) as i32;
            let at = |i: i32| {
                let t = i as f32 / parts as f32;
                (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t)
            };
            for part in 0..parts {
                let (a, b) = (at(part), at(part + 1));
                let reach = radius + 1.0;
                let area = RECT {
                    left: ((a.0.min(b.0) - reach) as i32).max(0),
                    top: ((a.1.min(b.1) - reach) as i32).max(0),
                    right: ((a.0.max(b.0) + reach) as i32 + 1).min(self.width),
                    bottom: ((a.1.max(b.1) + reach) as i32 + 1).min(self.height),
                };
                if empty(area) {
                    continue;
                }
                all = union(all, area);
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let length = (dx * dx + dy * dy).max(f32::EPSILON);
                for y in area.top..area.bottom {
                    for x in area.left..area.right {
                        let (px, py) = (x as f32 - a.0, y as f32 - a.1);
                        let t = ((px * dx + py * dy) / length).clamp(0.0, 1.0);
                        let distance = (px - dx * t).hypot(py - dy * t);
                        let cover = ((radius + 0.5 - distance).clamp(0.0, 1.0) * 255.0) as u8;
                        let i = (y * self.width + x) as usize;
                        // overlapping pieces never stack up
                        if cover > self.mask[i] {
                            self.mask[i] = cover;
                            pixels[i] = blend(self.base[i], cover);
                        }
                    }
                }
            }
        }
        all
    }

    // Follows the mouse, returns what needs to reach the screen
    fn drag(&mut self, to: Point) -> RECT {
        let Some(last) = self.last else {
            return NOTHING;
        };
        let tool = TOOL.get();
        let wider = match tool {
            Tool::Marker => 3.5,
            Tool::Eraser => 5.0,
            _ => 1.0,
        };
        let radius = SIZES[SIZE.get()] * self.scale * wider;
        if tool.shape() {
            // take the old preview away, then draw the new one
            let old = self.touched;
            let pixels = self.pixels();
            if !empty(old) {
                for row in self.rows(old) {
                    pixels[row.clone()].copy_from_slice(&self.base[row.clone()]);
                    self.mask[row].fill(0);
                }
            }
            let to = constrain(tool, self.start, to);
            let lines = outline(tool, self.start, to, radius * 3.0 + 14.0 * self.scale);
            self.touched = self.paint(&lines, radius);
            union(old, self.touched)
        } else {
            let area = self.paint(&[(last, to)], radius);
            self.touched = union(self.touched, area);
            self.last = Some(to);
            area
        }
    }

    // Turns what is on screen inside `touched` into one undo step
    fn commit(&mut self) {
        let area = std::mem::replace(&mut self.touched, NOTHING);
        if empty(area) {
            return;
        }
        let pixels = self.pixels();
        let mut before = Vec::new();
        for row in self.rows(area) {
            before.extend_from_slice(&self.base[row.clone()]);
            self.base[row.clone()].copy_from_slice(&pixels[row.clone()]);
            self.mask[row].fill(0);
        }
        self.inked = union(self.inked, area);
        self.undo.push(Patch {
            area,
            pixels: before,
        });
        self.redo.clear();
        while self.undo.iter().map(|p| p.pixels.len()).sum::<usize>() > UNDO_PIXELS {
            self.undo.remove(0);
        }
    }

    // Undo and redo: swap a saved patch with what is there now
    fn step(&mut self, forward: bool) -> RECT {
        let list = if forward {
            &mut self.redo
        } else {
            &mut self.undo
        };
        let Some(mut patch) = list.pop() else {
            return NOTHING;
        };
        let pixels = self.pixels();
        let length = (patch.area.right - patch.area.left) as usize;
        for (row, saved) in self.rows(patch.area).zip(patch.pixels.chunks_mut(length)) {
            self.base[row.clone()].swap_with_slice(saved);
            pixels[row.clone()].copy_from_slice(&self.base[row]);
        }
        let area = patch.area;
        if forward {
            self.undo.push(patch);
        } else {
            self.redo.push(patch);
        }
        area
    }

    fn wipe(&mut self) -> RECT {
        let area = self.inked;
        if empty(area) {
            return area;
        }
        let pixels = self.pixels();
        for row in self.rows(area) {
            pixels[row].fill(CLEAR);
        }
        self.touched = area;
        self.commit();
        area
    }

    // Push only the changed rectangle to the screen
    fn present(&self, area: RECT) {
        if empty(area) {
            return;
        }
        let size = SIZE {
            cx: self.width,
            cy: self.height,
        };
        let origin = POINT::default();
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        let info = UPDATELAYEREDWINDOWINFO {
            cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            psize: &size,
            hdcSrc: self.dc,
            pptSrc: &origin,
            pblend: &blend,
            dwFlags: ULW_ALPHA,
            prcDirty: &area,
            ..Default::default()
        };
        unsafe {
            let _ = UpdateLayeredWindowIndirect(HWND(OVERLAY.get() as *mut _), &info);
        }
    }
}

fn with_doc(f: impl FnOnce(&mut Doc) -> RECT) {
    DOC.with_borrow_mut(|doc| {
        if let Some(doc) = doc {
            let area = f(doc);
            doc.present(area);
        }
    });
}

// ---------------- the toolbar ----------------

#[derive(Clone, Copy)]
enum Item {
    Grip,
    Line, // separator
    Pick(Tool),
    Ink(usize),
    Width(usize),
    Undo,
    Redo,
    Wipe,
    Close,
}

const MARGIN: f32 = 12.0; // room for the shadow
const HIGH: f32 = 52.0;
const BAR_W: f32 = 720.0;
const WIN: (f32, f32) = (BAR_W + MARGIN * 2.0, MARGIN + HIGH + 34.0);

// every item with its left edge and width
fn layout() -> Vec<(Item, f32, f32)> {
    use Item::*;
    let mut items = vec![(Grip, 16.0), (Line, 13.0)];
    let tools = [
        Tool::Pen,
        Tool::Marker,
        Tool::Line,
        Tool::Arrow,
        Tool::Square,
        Tool::Circle,
        Tool::Eraser,
    ];
    items.extend(tools.map(|t| (Pick(t), 36.0)));
    items.push((Line, 13.0));
    items.extend((0..COLORS.len()).map(|i| (Ink(i), 26.0)));
    items.push((Line, 13.0));
    items.extend((0..SIZES.len()).map(|i| (Width(i), 28.0)));
    items.push((Line, 13.0));
    items.extend([Undo, Redo, Wipe, Close].map(|i| (i, 36.0)));

    let mut x = MARGIN + 8.0;
    items
        .into_iter()
        .map(|(item, w)| {
            x += w;
            (item, x - w, w)
        })
        .collect()
}

fn hint(item: Item) -> Option<&'static str> {
    Some(match item {
        Item::Pick(Tool::Pen) => "Pen  (P)",
        Item::Pick(Tool::Marker) => "Highlighter  (H)",
        Item::Pick(Tool::Line) => "Line  (L)",
        Item::Pick(Tool::Arrow) => "Arrow  (A)",
        Item::Pick(Tool::Square) => "Rectangle  (R)",
        Item::Pick(Tool::Circle) => "Ellipse  (O)",
        Item::Pick(Tool::Eraser) => "Eraser  (E)",
        Item::Width(0) => "Thin  (1)",
        Item::Width(1) => "Medium  (2)",
        Item::Width(_) => "Thick  (3)",
        Item::Undo => "Undo  (Ctrl+Z)",
        Item::Redo => "Redo  (Ctrl+Y)",
        Item::Wipe => "Clear all",
        Item::Close => "Close  (Esc)",
        _ => return None,
    })
}

struct BarArt {
    target: ID2D1DCRenderTarget,
    fonts: Fonts,
    dc: HDC,
    bitmap: HBITMAP,
}

impl BarArt {
    fn new(width: i32, height: i32) -> Result<Self> {
        unsafe {
            thread_local! {
                static D2D: std::cell::OnceCell<Option<ID2D1Factory>> = const { std::cell::OnceCell::new() };
            }
            let factory = D2D
                .with(|c| {
                    c.get_or_init(|| D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok())
                        .clone()
                })
                .ok_or_else(windows::core::Error::from_win32)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                ..Default::default()
            };
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let dc = CreateCompatibleDC(None);
            SelectObject(dc, bitmap.into());
            Ok(Self {
                target: factory.CreateDCRenderTarget(&props)?,
                fonts: Fonts::new()?,
                dc,
                bitmap,
            })
        }
    }

    fn draw(&self, hwnd: HWND) -> Result<()> {
        let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
        let size = SIZE {
            cx: (WIN.0 * scale).round() as i32,
            cy: (WIN.1 * scale).round() as i32,
        };
        let target = &self.target;
        unsafe {
            let area = RECT {
                left: 0,
                top: 0,
                right: size.cx,
                bottom: size.cy,
            };
            target.BindDC(self.dc, &area)?;
            target.SetDpi(96.0 * scale, 96.0 * scale);
            target.BeginDraw();
            target.Clear(Some(&rgba(0x000000, 0.0)));
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = target.CreateSolidColorBrush(&rgba(0x1e1b24, 1.0), None)?;

            let panel = |x: f32, y: f32, w: f32, h: f32, r: f32, color: u32, a: f32| {
                brush.SetColor(&rgba(color, a));
                target.FillRoundedRectangle(&rounded(x, y, w, h, r), &brush);
            };
            let dot = |x: f32, y: f32, r: f32, color: u32, a: f32, fill: bool| {
                brush.SetColor(&rgba(color, a));
                let shape = D2D1_ELLIPSE {
                    point: Vector2 { X: x, Y: y },
                    radiusX: r,
                    radiusY: r,
                };
                if fill {
                    target.FillEllipse(&shape, &brush);
                } else {
                    target.DrawEllipse(&shape, &brush, 1.6, None);
                }
            };
            let line = |a: Point, b: Point, color: u32| {
                brush.SetColor(&rgba(color, 1.0));
                let a = Vector2 { X: a.0, Y: a.1 };
                let b = Vector2 { X: b.0, Y: b.1 };
                target.DrawLine(a, b, &brush, 1.8, None);
            };
            let text = |s: &str, format: &IDWriteTextFormat, color: u32, r: [f32; 4]| {
                brush.SetColor(&rgba(color, 1.0));
                target.DrawText(
                    &utf16(s),
                    format,
                    &D2D_RECT_F {
                        left: r[0],
                        top: r[1],
                        right: r[2],
                        bottom: r[3],
                    },
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            };

            // soft shadow, then the bar with a thin lavender edge
            for grow in [8.0, 5.0, 2.0] {
                panel(
                    MARGIN - grow,
                    MARGIN - grow + 3.0,
                    BAR_W + grow * 2.0,
                    HIGH + grow * 2.0,
                    18.0 + grow,
                    0x000000,
                    0.09,
                );
            }
            panel(MARGIN, MARGIN, BAR_W, HIGH, 18.0, 0x1e1b24, 0.98);
            brush.SetColor(&rgba(0xd8bbff, 0.18));
            let edge = rounded(MARGIN + 0.5, MARGIN + 0.5, BAR_W - 1.0, HIGH - 1.0, 17.5);
            target.DrawRoundedRectangle(&edge, &brush, 1.0, None);

            let cy = MARGIN + HIGH / 2.0;
            for (index, (item, x, w)) in layout().into_iter().enumerate() {
                let cx = x + w / 2.0;
                let over = HOVER.get() == Some(index);
                let chosen = matches!(item, Item::Pick(t) if t == TOOL.get());
                let button = !matches!(item, Item::Grip | Item::Line | Item::Ink(_));
                if chosen {
                    panel(x + 1.0, cy - 17.0, w - 2.0, 34.0, 11.0, 0xd8bbff, 1.0);
                } else if button && over {
                    panel(x + 1.0, cy - 17.0, w - 2.0, 34.0, 11.0, 0xffffff, 0.10);
                }
                let color = if chosen { 0x1e1b24 } else { 0xe8e3f2 };
                let glyph = |code: &str, color: u32| {
                    let area = [x, cy - 12.0, x + w, cy + 12.0];
                    text(code, &self.fonts.icon_centered, color, area);
                };
                match item {
                    Item::Grip => {
                        for i in 0..6 {
                            let gx = cx - 3.0 + (i % 2) as f32 * 6.0;
                            let gy = cy - 6.0 + (i / 2) as f32 * 6.0;
                            dot(gx, gy, 1.5, 0x8a8398, 1.0, true);
                        }
                    }
                    Item::Line => panel(cx - 0.5, cy - 13.0, 1.0, 26.0, 0.0, 0xffffff, 0.12),
                    Item::Pick(Tool::Pen) => glyph("\u{E70F}", color),
                    Item::Pick(Tool::Marker) => glyph("\u{E7E6}", color),
                    Item::Pick(Tool::Eraser) => glyph("\u{E75C}", color),
                    Item::Pick(Tool::Line) => {
                        line((cx - 7.0, cy + 7.0), (cx + 7.0, cy - 7.0), color)
                    }
                    Item::Pick(Tool::Arrow) => {
                        line((cx - 7.0, cy + 7.0), (cx + 7.0, cy - 7.0), color);
                        line((cx + 7.0, cy - 7.0), (cx - 1.0, cy - 6.0), color);
                        line((cx + 7.0, cy - 7.0), (cx + 6.0, cy + 1.0), color);
                    }
                    Item::Pick(Tool::Square) => {
                        brush.SetColor(&rgba(color, 1.0));
                        let shape = rounded(cx - 8.0, cy - 6.5, 16.0, 13.0, 3.0);
                        target.DrawRoundedRectangle(&shape, &brush, 1.8, None);
                    }
                    Item::Pick(Tool::Circle) => dot(cx, cy, 8.0, color, 1.0, false),
                    Item::Ink(i) => {
                        if COLOR.get() == i {
                            dot(cx, cy, 11.5, 0xffffff, 0.95, false);
                        }
                        let radius = if over { 9.0 } else { 8.0 };
                        dot(cx, cy, radius, COLORS[i], 1.0, true);
                        dot(cx, cy, radius, 0xffffff, 0.22, false);
                    }
                    Item::Width(i) => {
                        let on = SIZE.get() == i;
                        let color = if on { 0xd8bbff } else { 0x8a8398 };
                        dot(cx, cy, [2.5, 4.5, 7.0][i], color, 1.0, true);
                    }
                    Item::Undo => glyph("\u{E7A7}", color),
                    Item::Redo => glyph("\u{E7A6}", color),
                    Item::Wipe => glyph("\u{E74D}", color),
                    Item::Close => glyph("\u{E711}", 0xff8a94),
                }
                // the name of what you point at, under the bar
                if let Some(name) = hint(item).filter(|_| over) {
                    let top = MARGIN + HIGH + 6.0;
                    let left = (cx - 58.0).clamp(MARGIN, MARGIN + BAR_W - 116.0);
                    panel(left, top, 116.0, 22.0, 11.0, 0x1e1b24, 0.96);
                    let area = [left, top, left + 116.0, top + 21.0];
                    text(name, &self.fonts.body, 0xfff6fa, area);
                }
            }
            target.EndDraw(None, None)?;

            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
                ..Default::default()
            };
            UpdateLayeredWindow(
                hwnd,
                None,
                None,
                Some(&size),
                Some(self.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        }
    }
}

fn redraw_bar(hwnd: HWND) {
    BAR.with_borrow(|bar| {
        if let Some(Err(e)) = bar.as_ref().map(|b| b.draw(hwnd)) {
            eprintln!("toolbar failed: {e}");
        }
    });
}

// ---------------- windows and input ----------------

pub fn start() {
    if OVERLAY.get() == 0 {
        if let Err(e) = open() {
            eprintln!("draw failed: {e}");
        }
    }
}

fn close() {
    let overlay = HWND(OVERLAY.get() as *mut _);
    unsafe {
        let _ = DestroyWindow(overlay); // takes the toolbar with it
    }
}

fn open() -> Result<()> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let canvas = WNDCLASSW {
            lpfnWndProc: Some(overlay_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_CROSS)?,
            lpszClassName: w!("BelovynDraw"),
            ..Default::default()
        };
        let bar = WNDCLASSW {
            lpfnWndProc: Some(bar_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("BelovynDrawBar"),
            ..Default::default()
        };
        // fail harmlessly the second time
        RegisterClassW(&canvas);
        RegisterClassW(&bar);

        // the rectangle around every monitor
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let height = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        let overlay = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            canvas.lpszClassName,
            w!("Draw"),
            WS_POPUP,
            left,
            top,
            width,
            height,
            None,
            None,
            Some(instance),
            None,
        )?;
        OVERLAY.set(overlay.0 as isize);

        // the toolbar starts on the monitor you are using
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(
            MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        );
        let work = monitor.rcWork;
        let toolbar = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            bar.lpszClassName,
            PCWSTR::null(),
            WS_POPUP,
            work.left,
            work.top,
            1,
            1,
            Some(overlay), // owned, so it always stays above the drawing
            None,
            Some(instance),
            None,
        )?;
        // it is on the right monitor now, so its DPI is right
        let scale = GetDpiForWindow(toolbar) as f32 / 96.0;
        let (bar_w, bar_h) = ((WIN.0 * scale) as i32, (WIN.1 * scale) as i32);
        let _ = SetWindowPos(
            toolbar,
            None,
            (work.left + work.right - bar_w) / 2,
            work.top + (12.0 * scale) as i32,
            bar_w,
            bar_h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );

        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top-down
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let dc = CreateCompatibleDC(None);
        SelectObject(dc, bitmap.into());
        let count = (width * height) as usize;
        let doc = Doc {
            dc,
            bitmap,
            bits: bits.cast(),
            width,
            height,
            scale,
            base: vec![CLEAR; count],
            mask: vec![0; count],
            touched: NOTHING,
            inked: NOTHING,
            start: (0.0, 0.0),
            last: None,
            undo: Vec::new(),
            redo: Vec::new(),
        };
        doc.pixels().fill(CLEAR);
        doc.present(RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        });
        DOC.set(Some(doc));

        BAR.set(Some(BarArt::new(bar_w + 2, bar_h + 2)?));
        HOVER.set(None);
        redraw_bar(toolbar);
        let _ = ShowWindow(overlay, SW_SHOW);
        let _ = ShowWindow(toolbar, SW_SHOWNA);
        let _ = SetForegroundWindow(overlay);
    }
    Ok(())
}

fn run(item: Item) {
    match item {
        Item::Pick(tool) => TOOL.set(tool),
        Item::Ink(i) => {
            COLOR.set(i);
            if TOOL.get() == Tool::Eraser {
                TOOL.set(Tool::Pen);
            }
        }
        Item::Width(i) => SIZE.set(i),
        Item::Undo => with_doc(|d| d.step(false)),
        Item::Redo => with_doc(|d| d.step(true)),
        Item::Wipe => with_doc(Doc::wipe),
        Item::Close => close(),
        Item::Grip | Item::Line => {}
    }
}

// Keyboard shortcuts, from the drawing or the toolbar
fn shortcut(key: u16) {
    let ctrl = unsafe { GetKeyState(i32::from(VK_CONTROL.0)) } < 0;
    let item = match (ctrl, key) {
        (true, 0x5A) => Item::Undo, // Z
        (true, 0x59) => Item::Redo, // Y
        (false, 0x50) => Item::Pick(Tool::Pen),
        (false, 0x48) => Item::Pick(Tool::Marker),
        (false, 0x4C) => Item::Pick(Tool::Line),
        (false, 0x41) => Item::Pick(Tool::Arrow),
        (false, 0x52) => Item::Pick(Tool::Square),
        (false, 0x4F) => Item::Pick(Tool::Circle),
        (false, 0x45) => Item::Pick(Tool::Eraser),
        (false, 0x31..=0x33) => Item::Width(usize::from(key - 0x31)),
        (false, k) if k == VK_ESCAPE.0 => Item::Close,
        _ => return,
    };
    run(item);
    // find the toolbar through its class to repaint it
    unsafe {
        if let Ok(bar) = FindWindowW(w!("BelovynDrawBar"), PCWSTR::null()) {
            redraw_bar(bar);
        }
    }
}

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let point = (f32::from(lp.0 as i16), f32::from((lp.0 >> 16) as i16));
    unsafe {
        match msg {
            WM_LBUTTONDOWN => {
                SetCapture(hwnd);
                with_doc(|doc| {
                    doc.start = point;
                    doc.last = Some(point);
                    doc.drag(point)
                });
            }
            WM_MOUSEMOVE => with_doc(|doc| doc.drag(point)),
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
            }
            // ends the stroke, also if something else steals the mouse
            WM_CAPTURECHANGED => with_doc(|doc| {
                if doc.last.take().is_some() {
                    doc.commit();
                }
                NOTHING
            }),
            WM_KEYDOWN => shortcut(wp.0 as u16),
            WM_DESTROY => {
                if let Some(doc) = DOC.take() {
                    let _ = DeleteDC(doc.dc);
                    let _ = DeleteObject(doc.bitmap.into());
                }
                OVERLAY.set(0);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    LRESULT(0)
}

// Which toolbar item sits at this window position
fn item_at(hwnd: HWND, x: i32, y: i32) -> Option<(usize, Item)> {
    let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
    let (x, y) = (x as f32 / scale, y as f32 / scale);
    if !(MARGIN..MARGIN + HIGH).contains(&y) {
        return None;
    }
    layout()
        .into_iter()
        .enumerate()
        .find(|(_, (_, left, w))| (*left..left + w).contains(&x))
        .map(|(i, (item, _, _))| (i, item))
        .filter(|(_, item)| !matches!(item, Item::Grip | Item::Line))
}

unsafe extern "system" fn bar_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = (i32::from(lp.0 as i16), i32::from((lp.0 >> 16) as i16));
    unsafe {
        match msg {
            // anywhere that isn't a button drags the toolbar
            WM_NCHITTEST => {
                let mut point = POINT { x, y };
                let _ = ScreenToClient(hwnd, &mut point);
                let button = item_at(hwnd, point.x, point.y).is_some();
                let hit = if button { HTCLIENT } else { HTCAPTION };
                return LRESULT(hit as isize);
            }
            WM_MOUSEMOVE => {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut track);
                let over = item_at(hwnd, x, y).map(|(i, _)| i);
                if HOVER.replace(over) != over {
                    redraw_bar(hwnd);
                }
            }
            // WM_MOUSELEAVE, and moving onto the draggable parts
            0x02A3 | WM_NCMOUSEMOVE => {
                if HOVER.take().is_some() {
                    redraw_bar(hwnd);
                }
            }
            WM_SETCURSOR if HOVER.get().is_some() => {
                if let Ok(hand) = LoadCursorW(None, IDC_HAND) {
                    SetCursor(Some(hand));
                    return LRESULT(1);
                }
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            WM_LBUTTONUP => {
                if let Some((_, item)) = item_at(hwnd, x, y) {
                    run(item);
                    if !matches!(item, Item::Close) {
                        redraw_bar(hwnd);
                    }
                }
            }
            WM_KEYDOWN => shortcut(wp.0 as u16),
            WM_DESTROY => {
                if let Some(art) = BAR.take() {
                    let _ = DeleteDC(art.dc);
                    let _ = DeleteObject(art.bitmap.into());
                }
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    LRESULT(0)
}
