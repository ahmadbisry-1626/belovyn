use crate::{
    fx, lyrics_view,
    media::{self, Control, DEFAULT_TINT},
    ui::{Fonts, rgba, rounded, utf16},
    volume,
};
use std::{
    cell::{Cell, RefCell},
    sync::Arc,
};
use windows::Win32::{
    Foundation::LPARAM,
    Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
        Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
    },
};
use windows_numerics::{Matrix3x2, Vector2};

const PAD: f32 = 16.0;
const CARD_TOP: f32 = 90.0;
const CARD_H: f32 = 154.0;
const COVER: f32 = 130.0;
const COVER_X: f32 = PAD + 12.0;
const LEFT: f32 = COVER_X + COVER + 16.0; // text column
const BAR_Y: f32 = 154.0;
const BUTTON_Y: f32 = 196.0; // center of the buttons and the volume bar
const BUTTONS: [f32; 3] = [LEFT + 15.0, LEFT + 59.0, LEFT + 103.0];
const VOLUME_W: f32 = 110.0;
const INK_MAIN: u32 = 0xFFF6FA;
const INK_SUB: u32 = 0xC8C0D6;
const INK_DARK: u32 = 0x1E1B24;
const CHIP_BG: u32 = 0x302A3B;

// Static UTF-16 glyphs/labels (zero allocations per frame)
const ICON_NOTE: &[u16] = &[0xE8D6];
const ICON_PREV: &[u16] = &[0xE892];
const ICON_PLAY: &[u16] = &[0xE768];
const ICON_PAUSE: &[u16] = &[0xE769];
const ICON_NEXT: &[u16] = &[0xE893];
const ICON_MUTE: &[u16] = &[0xE74F];
const ICON_VOL_LOW: &[u16] = &[0xE993];
const ICON_VOL_HIGH: &[u16] = &[0xE995];
const LABEL_LYRICS: &[u16] = &[
    b'L' as u16,
    b'y' as u16,
    b'r' as u16,
    b'i' as u16,
    b'c' as u16,
    b's' as u16,
];

thread_local! {
    static DRAGGING: Cell<bool> = const { Cell::new(false) };
    static SEEK: Cell<Option<f32>> = const { Cell::new(None) };
    static WAVE_STYLE: RefCell<Option<ID2D1StrokeStyle>> = const { RefCell::new(None) };
    static COVER_CACHE: RefCell<Option<(u64, u32, ID2D1BitmapBrush)>> = const { RefCell::new(None) };
    static NOTCH_COVER_CACHE: RefCell<Option<(Arc<Vec<u8>>, u32, ID2D1BitmapBrush)>> = const { RefCell::new(None) };
}

fn right_edge(width: f32) -> f32 {
    width - PAD - 12.0
}

fn time(ms: u64) -> String {
    format!("{}:{:02}", ms / 60_000, ms / 1000 % 60)
}

fn wave_style(factory: &ID2D1Factory) -> Option<ID2D1StrokeStyle> {
    WAVE_STYLE.with_borrow_mut(|slot| {
        if let Some(style) = slot.as_ref() {
            return Some(style.clone());
        }
        let style = unsafe {
            factory
                .CreateStrokeStyle(
                    &D2D1_STROKE_STYLE_PROPERTIES {
                        startCap: D2D1_CAP_STYLE_ROUND,
                        endCap: D2D1_CAP_STYLE_ROUND,
                        lineJoin: D2D1_LINE_JOIN_ROUND,
                        ..Default::default()
                    },
                    None,
                )
                .ok()?
        };
        *slot = Some(style.clone());
        Some(style)
    })
}

// The played part of the song, as a line that ripples while it plays
fn squiggle(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    from: f32,
    to: f32,
    energy: f32,
) -> windows::core::Result<()> {
    if energy <= 0.001 {
        unsafe {
            target.FillRoundedRectangle(&rounded(from, BAR_Y - 1.75, to - from, 3.5, 1.75), brush);
        }
        return Ok(());
    }
    let phase = fx::seconds() * 6.0;
    let point = |x: f32| {
        let ease = ((x - from).min(to - x) / 14.0).clamp(0.0, 1.0);
        let wave = ((x - from) / 4.2 - phase).sin();
        Vector2 {
            X: x,
            Y: BAR_Y + wave * 3.2 * energy * ease,
        }
    };
    unsafe {
        let factory = target.GetFactory()?;
        let path = factory.CreatePathGeometry()?;
        let sink = path.Open()?;
        sink.BeginFigure(point(from), D2D1_FIGURE_BEGIN_HOLLOW);
        let mut x = from;
        while x < to {
            x = (x + 3.0).min(to);
            sink.AddLine(point(x));
        }
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        if let Some(style) = wave_style(&factory) {
            target.DrawGeometry(&path, brush, 3.5, &style);
        }
    }
    Ok(())
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    if lyrics_view::is_open() {
        return lyrics_view::draw(target, brush, fonts, width, alpha);
    }
    let draw_u16 = |s: &[u16], format: &IDWriteTextFormat, color: u32, rect: [f32; 4]| unsafe {
        let [left, top, right, bottom] = rect;
        brush.SetColor(&rgba(color, alpha));
        target.DrawText(
            s,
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
    let text = |s: &str, format: &IDWriteTextFormat, color: u32, rect: [f32; 4]| {
        draw_u16(&utf16(s), format, color, rect);
    };
    let fill = |x: f32, y: f32, w: f32, h: f32, r: f32, color: u32, opacity: f32| unsafe {
        brush.SetColor(&rgba(color, opacity * alpha));
        target.FillRoundedRectangle(&rounded(x, y, w, h, r), brush);
    };

    let guard = media::now();
    let tint = guard.as_ref().map_or(DEFAULT_TINT, |t| t.tint);
    let playing = guard.as_ref().is_some_and(|t| t.playing);
    let energy = fx::energy(playing);
    let right = right_edge(width);
    let (mouse_x, _) = fx::mouse_pos();

    // card tinted by the album cover
    fill(PAD, CARD_TOP, width - PAD * 2.0, CARD_H, 16.0, tint, 0.13);
    unsafe {
        brush.SetColor(&rgba(tint, 0.34 * alpha));
        let card = rounded(PAD, CARD_TOP, width - PAD * 2.0, CARD_H, 16.0);
        target.DrawRoundedRectangle(&card, brush, 1.0, None);
    }

    // cover (cached bitmap brush keyed by track.art_id)
    let cover = rounded(COVER_X, CARD_TOP + 12.0, COVER, COVER, 14.0);
    fill(COVER_X, CARD_TOP + 12.0, COVER, COVER, 14.0, 0xFFFFFF, 0.06);
    match guard
        .as_ref()
        .and_then(|t| Some((t.art.as_ref()?, t.art_id)))
    {
        Some((pixels, art_id)) => cover_art_cached(target, pixels, art_id, &cover, alpha),
        None => draw_u16(
            ICON_NOTE,
            &fonts.icon_centered,
            INK_SUB,
            [
                COVER_X,
                CARD_TOP + 12.0,
                COVER_X + COVER,
                CARD_TOP + 12.0 + COVER,
            ],
        ),
    }

    if let Some(track) = guard.as_ref() {
        text(
            &track.title,
            &fonts.time,
            INK_MAIN,
            [LEFT, 100.0, right, 122.0],
        );
        text(
            &track.artist,
            &fonts.date,
            INK_SUB,
            [LEFT, 122.0, right, 140.0],
        );

        let done = SEEK
            .get()
            .unwrap_or_else(|| track.position() as f32 / track.duration_ms.max(1) as f32);
        let knob = LEFT + (right - LEFT) * done;
        let seek = fx::zone([LEFT, BAR_Y - 8.0, right - LEFT, 16.0]);
        fill(knob, BAR_Y - 1.5, right - knob, 3.0, 1.5, 0xFFFFFF, 0.14);
        unsafe { brush.SetColor(&rgba(tint, alpha)) };
        if knob - LEFT > 1.0 {
            let _ = squiggle(target, brush, LEFT, knob, energy);
        }
        let tall = 14.0 + 6.0 * seek.amount;
        fill(
            knob - 2.5,
            BAR_Y - tall / 2.0,
            5.0,
            tall,
            2.5,
            INK_MAIN,
            1.0,
        );

        text(
            &time((track.duration_ms as f32 * done) as u64),
            &fonts.date,
            INK_SUB,
            [LEFT, 160.0, LEFT + 50.0, 174.0],
        );
        text(
            &time(track.duration_ms),
            &fonts.date,
            INK_SUB,
            [right - 28.0, 160.0, right, 174.0],
        );

        if seek.amount > 0.0 {
            let part = ((mouse_x - LEFT) / (right - LEFT)).clamp(0.0, 1.0);
            let x = (mouse_x - 22.0).clamp(LEFT, right - 44.0);
            let lift = 4.0 * (1.0 - seek.amount);
            fill(x, BAR_Y - 32.0 + lift, 44.0, 19.0, 9.5, tint, seek.amount);
            let target_time = time((track.duration_ms as f32 * part) as u64);
            text(
                &target_time,
                &fonts.mini_label,
                INK_DARK,
                [x, BAR_Y - 32.0 + lift, x + 44.0, BAR_Y - 13.0 + lift],
            );
        }

        if let Some(line) = crate::lyrics::line(track) {
            let hot = fx::zone([LEFT, 219.0, right - LEFT, 21.0]);
            hot.glow(target, brush, 10.0, alpha);
            unsafe { brush.SetColor(&rgba(tint, alpha)) };
            let middle = (LEFT + right) / 2.0;
            fx::wave_text(
                target,
                brush,
                &fonts.body,
                &line,
                (middle, 219.0, 21.0),
                true,
                crate::lyrics::sung(track),
                energy,
            );

            let chip = fx::zone([LEFT + 136.0, BUTTON_Y - 10.0, 60.0, 20.0]);
            let [x, y, w, h] = chip.rect;
            fill(x, y, w, h, h / 2.0, CHIP_BG, 1.0);
            chip.glow(target, brush, h / 2.0, alpha);
            draw_u16(LABEL_LYRICS, &fonts.mini_label, tint, [x, y, x + w, y + h]);
        }
    } else {
        text(
            "Nothing is playing",
            &fonts.time,
            INK_MAIN,
            [LEFT, 112.0, right, 136.0],
        );
        text(
            "Start a song and it shows up here",
            &fonts.date,
            INK_SUB,
            [LEFT, 136.0, right, 154.0],
        );
    }

    // previous, play or pause, next
    let play = if playing { ICON_PAUSE } else { ICON_PLAY };
    for (i, (center, glyph)) in BUTTONS.iter().zip([ICON_PREV, play, ICON_NEXT]).enumerate() {
        let (size, color, ink) = if i == 1 {
            (34.0, tint, INK_DARK)
        } else {
            (28.0, CHIP_BG, INK_MAIN)
        };
        let hot = fx::zone([center - size / 2.0, BUTTON_Y - size / 2.0, size, size]);
        let [x, y, w, h] = hot.rect;
        fill(x, y, w, h, h / 2.0, color, 1.0);
        hot.glow(target, brush, h / 2.0, alpha);
        draw_u16(glyph, &fonts.icon_centered, ink, [x, y, x + w, y + h]);
    }

    // speaker icon (click to mute) and volume slider
    let (level, muted) = volume::get();
    let start = right - VOLUME_W;
    let icon = if muted || level == 0.0 {
        ICON_MUTE
    } else if level < 0.5 {
        ICON_VOL_LOW
    } else {
        ICON_VOL_HIGH
    };
    let speaker = fx::zone([start - 30.0, BUTTON_Y - 11.0, 22.0, 22.0]);
    speaker.glow(target, brush, 11.0, alpha);
    draw_u16(
        icon,
        &fonts.icon_centered,
        INK_MAIN,
        [start - 30.0, BUTTON_Y - 11.0, start - 8.0, BUTTON_Y + 11.0],
    );
    let slider = fx::zone([start - 6.0, BUTTON_Y - 11.0, VOLUME_W + 12.0, 22.0]);
    let shown = if muted { 0.0 } else { level };
    let thick = 6.0 + 3.0 * slider.amount;
    let dot = 10.0 + 4.0 * slider.amount;
    fill(
        start,
        BUTTON_Y - thick / 2.0,
        VOLUME_W,
        thick,
        thick / 2.0,
        0xFFFFFF,
        0.11,
    );
    fill(
        start,
        BUTTON_Y - thick / 2.0,
        (VOLUME_W * shown).max(thick),
        thick,
        thick / 2.0,
        tint,
        1.0,
    );
    fill(
        start + VOLUME_W * shown - dot / 2.0,
        BUTTON_Y - dot / 2.0,
        dot,
        dot,
        dot / 2.0,
        INK_MAIN,
        1.0,
    );
}

pub(crate) fn build_cover_brush(
    target: &ID2D1RenderTarget,
    pixels: &[u8],
    side: f32,
) -> Option<ID2D1BitmapBrush> {
    let art = (pixels.len() / 4).isqrt() as u32; // album art and icons differ in size
    let dpi = 96.0 * art as f32 / side.max(1.0);
    let properties = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: dpi,
        dpiY: dpi,
    };
    unsafe {
        let size = D2D_SIZE_U {
            width: art,
            height: art,
        };
        let data = Some(pixels.as_ptr().cast());
        let bitmap = target.CreateBitmap(size, data, art * 4, &properties).ok()?;
        target.CreateBitmapBrush(&bitmap, None, None).ok()
    }
}

fn cover_art_cached(
    target: &ID2D1RenderTarget,
    pixels: &[u8],
    art_id: u64,
    shape: &D2D1_ROUNDED_RECT,
    alpha: f32,
) {
    let rect = shape.rect;
    let side = rect.right - rect.left;
    let side_bits = side.to_bits();
    COVER_CACHE.with_borrow_mut(|slot| {
        let needs_rebuild =
            !matches!(slot.as_ref(), Some((id, sb, _)) if *id == art_id && *sb == side_bits);
        if needs_rebuild {
            *slot = build_cover_brush(target, pixels, side).map(|b| (art_id, side_bits, b));
        }
        if let Some((_, _, paint)) = slot.as_ref() {
            unsafe {
                paint.SetTransform(&Matrix3x2::translation(rect.left, rect.top));
                paint.SetOpacity(alpha);
                target.FillRoundedRectangle(shape, paint);
            }
        }
    });
}

// Draws the cover into any rounded square (used by the notch)
pub fn cover_art(
    target: &ID2D1RenderTarget,
    pixels: &Arc<Vec<u8>>,
    shape: &D2D1_ROUNDED_RECT,
    alpha: f32,
) {
    let rect = shape.rect;
    let side = rect.right - rect.left;
    let side_bits = side.to_bits();
    NOTCH_COVER_CACHE.with_borrow_mut(|slot| {
        let needs_rebuild =
            !matches!(slot.as_ref(), Some((k, sb, _)) if Arc::ptr_eq(k, pixels) && *sb == side_bits);
        if needs_rebuild {
            *slot = build_cover_brush(target, pixels, side).map(|b| (pixels.clone(), side_bits, b));
        }
        if let Some((_, _, paint)) = slot.as_ref() {
            unsafe {
                paint.SetTransform(&Matrix3x2::translation(rect.left, rect.top));
                paint.SetOpacity(alpha);
                target.FillRoundedRectangle(shape, paint);
            }
        }
    });
}

fn point(lp: LPARAM, scale: f32) -> (f32, f32) {
    (
        f32::from(lp.0 as i16) / scale,
        f32::from((lp.0 >> 16) as i16) / scale,
    )
}

fn slide(x: f32, width: f32) {
    volume::set((x - (right_edge(width) - VOLUME_W)) / VOLUME_W);
}

fn seek_part(x: f32, width: f32) -> f32 {
    ((x - LEFT) / (right_edge(width) - LEFT)).clamp(0.0, 1.0)
}

pub fn press(lp: LPARAM, scale: f32, width: f32) -> bool {
    let (x, y) = point(lp, scale);
    let right = right_edge(width);
    let page = !lyrics_view::is_open();
    let on_volume =
        page && (y - BUTTON_Y).abs() <= 11.0 && (right - VOLUME_W - 6.0..=right + 6.0).contains(&x);
    let on_bar = page
        && media::now().is_some()
        && (y - BAR_Y).abs() <= 8.0
        && (LEFT - 4.0..=right + 4.0).contains(&x);
    DRAGGING.set(on_volume);
    SEEK.set(on_bar.then(|| seek_part(x, width)));
    if on_volume {
        slide(x, width);
    }
    on_volume || on_bar
}

// Mouse moved with the button held
pub fn drag(lp: LPARAM, scale: f32, width: f32) -> bool {
    let x = point(lp, scale).0;
    if DRAGGING.get() {
        slide(x, width);
    }
    if SEEK.get().is_some() {
        SEEK.set(Some(seek_part(x, width)));
    }
    DRAGGING.get() || SEEK.get().is_some()
}

// Jumps to where the bar was let go. False if it wasn't being dragged.
pub fn release() -> bool {
    let Some(part) = SEEK.take() else {
        return false;
    };
    let duration = media::now().as_ref().map_or(0, |t| t.duration_ms);
    media::send(Control::Seek((duration as f32 * part) as u64));
    true
}

pub fn click(lp: LPARAM, scale: f32, width: f32) {
    let (x, y) = point(lp, scale);
    if lyrics_view::is_open() {
        return lyrics_view::click(x, y);
    }
    let right = right_edge(width);
    let speaker = right - VOLUME_W - 30.0..right - VOLUME_W - 8.0;

    let has_lyrics = media::now()
        .as_ref()
        .and_then(crate::lyrics::line)
        .is_some();
    let chip = (LEFT + 136.0..LEFT + 196.0).contains(&x) && (y - BUTTON_Y).abs() <= 11.0;
    let line = (LEFT..right).contains(&x) && (218.0..240.0).contains(&y);
    if has_lyrics && (chip || line) {
        return lyrics_view::open();
    }

    if (y - BUTTON_Y).abs() <= 17.0 {
        if speaker.contains(&x) {
            volume::toggle_mute();
            return;
        }
        match BUTTONS.iter().position(|b| (x - b).abs() <= 17.0) {
            Some(0) => media::send(Control::Prev),
            Some(1) => media::send(Control::Toggle),
            Some(2) => media::send(Control::Next),
            _ => {}
        }
    }
}
