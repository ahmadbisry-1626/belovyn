use crate::{
    media::{self, ART, Control},
    ui::{Fonts, rgba, rounded, utf16},
};
use windows::Win32::{
    Foundation::LPARAM,
    Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
        Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
    },
};
use windows_numerics::Matrix3x2;

const PAD: f32 = 16.0;
const COVER: f32 = 96.0;
const COVER_TOP: f32 = 102.0;
const LEFT: f32 = PAD + COVER + 16.0; // text column
const BAR_Y: f32 = 154.0;
const BUTTON_Y: f32 = 194.0; // center of the buttons
const SPACING: f32 = 48.0;

fn center(width: f32) -> f32 {
    (LEFT + width - PAD) / 2.0
}

fn time(ms: u64) -> String {
    format!("{}:{:02}", ms / 60_000, ms / 1000 % 60)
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
    let fill = |shape: D2D1_ROUNDED_RECT, color: u32, opacity: f32| unsafe {
        brush.SetColor(&rgba(color, opacity * alpha));
        target.FillRoundedRectangle(&shape, brush);
    };

    let guard = media::now();
    let Some(track) = guard.as_ref() else {
        text(
            "Nothing is playing",
            &fonts.date,
            0x888888,
            [PAD, 140.0, width - PAD, 180.0],
        );
        return;
    };

    let cover = rounded(PAD, COVER_TOP, COVER, COVER, 12.0);
    fill(cover, 0xffffff, 0.06);
    if let Some(pixels) = &track.art {
        cover_art(target, pixels, &cover, alpha);
    }

    let right = width - PAD;
    text(
        &track.title,
        &fonts.time,
        0xffffff,
        [LEFT, 103.0, right, 123.0],
    );
    text(
        &track.artist,
        &fonts.date,
        0x999999,
        [LEFT, 123.0, right, 140.0],
    );

    let done = track.position() as f32 / track.duration_ms.max(1) as f32;
    fill(
        rounded(LEFT, BAR_Y - 2.0, right - LEFT, 4.0, 2.0),
        0xffffff,
        0.1,
    );
    fill(
        rounded(LEFT, BAR_Y - 2.0, (right - LEFT) * done, 4.0, 2.0),
        0x8bdfff,
        1.0,
    );
    text(
        &time(track.position()),
        &fonts.date,
        0x777777,
        [LEFT, 160.0, LEFT + 50.0, 174.0],
    );
    text(
        &time(track.duration_ms),
        &fonts.date,
        0x777777,
        [right - 28.0, 160.0, right, 174.0],
    );

    // previous, play or pause, next
    let middle = center(width);
    fill(
        rounded(middle - 16.0, BUTTON_Y - 16.0, 32.0, 32.0, 16.0),
        0x8bdfff,
        0.15,
    );
    let play = if track.playing {
        "\u{E769}"
    } else {
        "\u{E768}"
    };
    for (step, glyph) in [(-1.0, "\u{E892}"), (0.0, play), (1.0, "\u{E893}")] {
        let x = middle + step * SPACING - 6.0;
        text(
            glyph,
            &fonts.icon,
            0xffffff,
            [x, BUTTON_Y - 10.0, x + 14.0, BUTTON_Y + 10.0],
        );
    }

    if let Some(line) = crate::lyrics::line(track) {
        text(&line, &fonts.body, 0xd7f3ff, [PAD, 214.0, right, 234.0]);
    }
}

// Draws the cover into any rounded square (also used by the notch)
pub fn cover_art(target: &ID2D1RenderTarget, pixels: &[u8], shape: &D2D1_ROUNDED_RECT, alpha: f32) {
    let rect = shape.rect;
    let dpi = 96.0 * ART as f32 / (rect.right - rect.left);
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
            width: ART,
            height: ART,
        };
        let data = Some(pixels.as_ptr().cast());
        if let Ok(bitmap) = target.CreateBitmap(size, data, ART * 4, &properties) {
            if let Ok(paint) = target.CreateBitmapBrush(&bitmap, None, None) {
                paint.SetTransform(&Matrix3x2::translation(rect.left, rect.top));
                paint.SetOpacity(alpha);
                target.FillRoundedRectangle(shape, &paint);
            }
        }
    }
}

pub fn click(lp: LPARAM, scale: f32, width: f32) {
    let x = f32::from(lp.0 as i16) / scale;
    let y = f32::from((lp.0 >> 16) as i16) / scale;

    if (y - BAR_Y).abs() <= 8.0 && (LEFT..width - PAD).contains(&x) {
        let part = (x - LEFT) / (width - PAD - LEFT);
        let duration = media::now().as_ref().map_or(0, |t| t.duration_ms);
        media::send(Control::Seek((duration as f32 * part) as u64));
    } else if (y - BUTTON_Y).abs() <= 18.0 {
        match ((x - center(width)) / SPACING).round() as i32 {
            -1 => media::send(Control::Prev),
            0 => media::send(Control::Toggle),
            1 => media::send(Control::Next),
            _ => {}
        }
    }
}
