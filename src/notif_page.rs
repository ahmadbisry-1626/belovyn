use crate::{
    banners,
    media_page::cover_art,
    notifs, prefs,
    ui::{Fonts, rgba, rounded, utf16},
};
use windows::Win32::{
    Foundation::LPARAM,
    Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
    },
};

const PAD: f32 = 16.0;
const TOP: f32 = 110.0; // first row
const ROW: f32 = 40.0;
const ROWS: usize = 3;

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

    let mut state = notifs::state();
    state.unread = false;
    let right = width - PAD;
    let (hide, privacy, muted) = prefs::read(|p| (p.hide_popups, p.privacy, p.muted.clone()));
    let toggle = |on| if on { 0x8bdfff } else { 0x777777 };
    let popups = if hide {
        "Popups: hidden"
    } else {
        "Popups: shown"
    };
    let private = if privacy {
        "Privacy: on"
    } else {
        "Privacy: off"
    };
    text(
        popups,
        &fonts.date,
        toggle(hide),
        [PAD, 90.0, PAD + 100.0, 108.0],
    );
    text(
        private,
        &fonts.date,
        toggle(privacy),
        [PAD + 110.0, 90.0, PAD + 200.0, 108.0],
    );
    if state.items.is_empty() {
        text(
            "No notifications",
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
        [right - 46.0, 90.0, right, 108.0],
    );

    for (row, item) in state.items.iter().skip(state.scroll).take(ROWS).enumerate() {
        let y = TOP + ROW * row as f32;
        fill(rounded(PAD, y, right - PAD, ROW - 4.0, 9.0), 0xffffff, 0.05);
        let icon = rounded(PAD + 8.0, y + 6.0, 24.0, 24.0, 7.0);
        fill(icon, 0xffffff, 0.08);
        if let Some(pixels) = &item.icon {
            cover_art(target, pixels, &icon, alpha);
        }
        let heading = format!("{} · {}", item.app, item.title);
        text(
            &heading,
            &fonts.date,
            0xffffff,
            [PAD + 42.0, y + 3.0, right - 58.0, y + 19.0],
        );
        text(
            &item.body,
            &fonts.date,
            0x999999,
            [PAD + 42.0, y + 18.0, right - 58.0, y + 33.0],
        );
        let (bell, color) = if muted.contains(&item.app_id) {
            ("\u{E7ED}", 0xf0a070)
        } else {
            ("\u{EA8F}", 0x777777)
        };
        text(
            bell,
            &fonts.icon,
            color,
            [right - 48.0, y + 8.0, right - 34.0, y + 28.0],
        );
        text(
            "\u{E711}",
            &fonts.icon,
            0x777777,
            [right - 22.0, y + 8.0, right - 8.0, y + 28.0],
        );
    }
}

pub fn click(lp: LPARAM, scale: f32, width: f32) {
    let x = f32::from(lp.0 as i16) / scale;
    let y = f32::from((lp.0 >> 16) as i16) / scale;
    let right = width - PAD;

    if (90.0..108.0).contains(&y) {
        if x >= right - 52.0 {
            notifs::clear();
        } else if (PAD..PAD + 100.0).contains(&x) {
            prefs::update(|p| p.hide_popups = !p.hide_popups);
            banners::apply();
        } else if (PAD + 110.0..PAD + 200.0).contains(&x) {
            prefs::update(|p| p.privacy = !p.privacy);
        }
    } else if y >= TOP && x >= right - 56.0 && x <= right {
        let row = ((y - TOP) / ROW) as usize;
        let picked = {
            let state = notifs::state();
            let item = state.items.get(state.scroll + row).filter(|_| row < ROWS);
            item.map(|i| (i.id, i.app_id.clone()))
        };
        let Some((id, app_id)) = picked else { return };
        if x >= right - 28.0 {
            notifs::dismiss(id);
        } else {
            // bell: mute or unmute this app
            prefs::update(|p| match p.muted.iter().position(|m| *m == app_id) {
                Some(i) => drop(p.muted.remove(i)),
                None => p.muted.push(app_id),
            });
        }
    }
}

pub fn scroll(down: bool) {
    let mut state = notifs::state();
    let last = state.items.len().saturating_sub(ROWS);
    state.scroll = if down {
        state.scroll + 1
    } else {
        state.scroll.saturating_sub(1)
    }
    .min(last);
}
