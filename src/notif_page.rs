use crate::{
    banners, fx,
    media_page::build_cover_brush,
    notifs::{self, Item},
    prefs,
    ui::{Fonts, rgba, rounded, utf16},
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::LPARAM,
    Graphics::{Direct2D::*, DirectWrite::*},
};
use windows_numerics::{Matrix3x2, Vector2};

const PAD: f32 = 16.0;
const HEAD: f32 = 86.0;
const TOP: f32 = 114.0;
const ROW: f32 = 46.0;
const ROW_H: f32 = 42.0;
const ROWS: usize = 5;

const INK: u32 = 0xFFF6FA;
const MUTED: u32 = 0x9A93A8;
const ACCENT: u32 = 0xD8BBFF;
const MINT: u32 = 0x9DF3C4;
const RED: u32 = 0xFF8A94;
const AVATARS: [u32; 5] = [0xD8BBFF, 0xFFB3D9, 0x9DF3C4, 0x9ED8FF, 0xFFD98A];

type LayoutKey = (String, usize, u32, i32);

thread_local! {
    static LAYOUTS: RefCell<HashMap<LayoutKey, IDWriteTextLayout>> = RefCell::new(HashMap::new());
        static OPEN: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
    static ICONS: RefCell<HashMap<usize, ID2D1BitmapBrush>> = RefCell::new(HashMap::new());
}

// ---- animation ----

const IN_MS: f32 = 260.0;
const OUT_MS: f32 = 200.0;
const STAGGER_MS: f32 = 35.0; // "Clear all" leaves one by one

struct Card {
    item: Item,
    count: usize,
    from: f32, // row it is sliding from
    to: f32,   // row it belongs to
    moved: Instant,
    born: Option<(Instant, bool)>, // true: new message, slides in
    gone: Option<(Instant, bool)>, // true: deleted, slides out
}

impl Card {
    fn row(&self) -> f32 {
        self.from + (self.to - self.from) * ease(self.moved, IN_MS)
    }

    // (opacity, x offset)
    fn look(&self) -> (f32, f32) {
        if let Some((since, slide)) = self.gone {
            let t = ease(since, OUT_MS);
            (1.0 - t, if slide { 90.0 * t } else { 0.0 })
        } else if let Some((since, slide)) = self.born {
            let t = ease(since, IN_MS);
            (t, if slide { 60.0 * (1.0 - t) } else { 0.0 })
        } else {
            (1.0, 0.0)
        }
    }
}

#[derive(Default)]
struct Motion {
    cards: Vec<Card>,
    known: Vec<u32>, // ids from the last frame
    emptied: Option<Instant>,
    until: Option<Instant>,
    ready: bool,
}

thread_local!(static MOTION: RefCell<Motion> = RefCell::default());

fn millis(ms: f32) -> Duration {
    Duration::from_secs_f32(ms / 1000.0)
}

// 0 to 1, ease out
fn ease(since: Instant, ms: f32) -> f32 {
    let t = (since.elapsed().as_secs_f32() * 1000.0 / ms).min(1.0);
    1.0 - (1.0 - t).powi(3)
}

pub fn animating() -> bool {
    MOTION.with_borrow(|m| m.until.is_some_and(|end| Instant::now() < end))
}

// So old changes don't replay when you come back to this tab
pub fn settle() {
    MOTION.with_borrow_mut(|m| *m = Motion::default());
}

// Compare with the last frame and start whatever changed
fn sync(m: &mut Motion, items: &[Item], shown: &[(usize, usize)], animate: bool) {
    let now = Instant::now();
    if !animate {
        // Snap in place without wiping/re-cloning every card during panel open/close
        m.cards.retain(|c| c.gone.is_none());
        m.cards
            .retain(|c| shown.iter().any(|&(i, _)| items[i].id == c.item.id));
        for (row, &(index, count)) in shown.iter().enumerate() {
            let (to, item) = (row as f32, &items[index]);
            if let Some(c) = m.cards.iter_mut().find(|c| c.item.id == item.id) {
                c.count = count;
                c.from = to;
                c.to = to;
                c.born = None;
                c.gone = None;
            } else {
                m.cards.push(Card {
                    item: item.clone(),
                    count,
                    from: to,
                    to,
                    moved: now,
                    born: None,
                    gone: None,
                });
            }
        }
        m.known.clear();
        m.known.extend(items.iter().map(|i| i.id));
        m.until = None;
        m.emptied = None;
        m.ready = false;
        return;
    }

    let changed = m.ready && !m.known.iter().copied().eq(items.iter().map(|i| i.id));
    let exists = |id: u32| items.iter().any(|i| i.id == id);
    let removed = changed && m.known.iter().any(|&id| !exists(id));
    // let the deleted card get out of the way first
    let wait = millis(if removed { 80.0 } else { 0.0 });

    if changed {
        m.emptied = items.is_empty().then(|| now + millis(300.0));
    }

    m.cards.retain_mut(|c| {
        if let Some((since, _)) = c.gone {
            return now.saturating_duration_since(since) < millis(OUT_MS);
        }
        if shown.iter().any(|&(i, _)| items[i].id == c.item.id) {
            return true;
        }
        if !changed {
            return false;
        }
        c.from = c.row();
        c.moved = now;
        if exists(c.item.id) {
            // pushed off the bottom by a new message
            c.to = c.from + 1.0;
            c.gone = Some((now, false));
        } else {
            let delay = if items.is_empty() {
                c.to * STAGGER_MS
            } else {
                0.0
            };
            c.to = c.from;
            c.gone = Some((now + millis(delay), true));
        }
        true
    });

    for (row, &(index, count)) in shown.iter().enumerate() {
        let (to, item) = (row as f32, &items[index]);
        let found = m
            .cards
            .iter_mut()
            .find(|c| c.gone.is_none() && c.item.id == item.id);
        if let Some(c) = found {
            c.count = count;
            if c.to != to {
                // scrolling snaps, adding and deleting slide
                c.from = if changed { c.row() } else { to };
                c.to = to;
                c.moved = now + wait;
            }
        } else {
            let new = !m.known.contains(&item.id);
            m.cards.push(Card {
                item: item.clone(), // only once per card, not every frame
                count,
                from: if changed && !new { to + 1.0 } else { to },
                to,
                moved: now + wait,
                born: changed.then_some((now + wait, new)),
                gone: None,
            });
        }
    }

    // Compute exact animation end instead of always burning 750ms of 15ms frames
    let mut end: Option<Instant> = m.emptied.map(|at| at + millis(IN_MS));
    for c in &m.cards {
        if c.from != c.to {
            let t = c.moved + millis(IN_MS);
            end = Some(end.map_or(t, |e| e.max(t)));
        }
        if let Some((since, _)) = c.born {
            let t = since + millis(IN_MS);
            end = Some(end.map_or(t, |e| e.max(t)));
        }
        if let Some((since, _)) = c.gone {
            let t = since + millis(OUT_MS);
            end = Some(end.map_or(t, |e| e.max(t)));
        }
    }
    m.until = end.filter(|&t| t > now);

    m.known.clear();
    m.known.extend(items.iter().map(|i| i.id));
    m.ready = true;
}

// ---- shared by draw and click ----

fn popups_rect(width: f32) -> [f32; 4] {
    [width - PAD - 158.0, HEAD, 76.0, 22.0]
}

fn privacy_rect(width: f32) -> [f32; 4] {
    [width - PAD - 76.0, HEAD, 76.0, 22.0]
}

fn clear_rect(width: f32) -> [f32; 4] {
    [width - PAD - 224.0, HEAD, 58.0, 22.0]
}

fn row_rect(row: usize, width: f32) -> [f32; 4] {
    [PAD, TOP + ROW * row as f32, width - PAD * 2.0, ROW_H]
}

fn bell_rect(row: usize, width: f32) -> [f32; 4] {
    [width - PAD - 62.0, TOP + ROW * row as f32 + 9.0, 24.0, 24.0]
}

fn close_rect(row: usize, width: f32) -> [f32; 4] {
    [width - PAD - 32.0, TOP + ROW * row as f32 + 9.0, 24.0, 24.0]
}

fn contains([x, y, w, h]: [f32; 4], (px, py): (f32, f32)) -> bool {
    (x..x + w).contains(&px) && (y..y + h).contains(&py)
}

// One card per notification: (index, 1)
fn stacks(items: &[Item]) -> Vec<(usize, usize)> {
    (0..items.len()).map(|i| (i, 1)).collect()
}

// Stacks, with the opened one spread out. Count 0 marks the card that closes it
fn rows(items: &[Item]) -> Vec<(usize, usize)> {
    let mut list = stacks(items);
    OPEN.with_borrow(|open| {
        let Some((app, title)) = open else { return };
        let same = |m: &Item| m.app_id == *app && m.title == *title;
        let Some(at) = list.iter().position(|&(i, n)| n > 1 && same(&items[i])) else {
            return;
        };
        let spread = items
            .iter()
            .enumerate()
            .filter(|(_, m)| same(m))
            .enumerate()
            .map(|(n, (i, _))| (i, usize::from(n > 0)));
        list.splice(at..=at, spread);
    });
    list
}

fn age(time: i64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    match (now - time).max(0) {
        0..60 => "now".into(),
        s @ 60..3600 => format!("{}m", s / 60),
        s @ 3600..86400 => format!("{}h", s / 3600),
        s => format!("{}d", s / 86400),
    }
}

// Single line with "…", cached so hovering never lays text out again
pub(crate) fn layout(
    fonts: &Fonts,
    s: &str,
    format: &IDWriteTextFormat,
    w: f32,
    h: f32,
    align: DWRITE_TEXT_ALIGNMENT,
) -> Option<IDWriteTextLayout> {
    let key = (
        s.to_string(),
        format as *const _ as usize,
        w.to_bits(),
        align.0,
    );
    LAYOUTS.with_borrow_mut(|cache| {
        if let Some(found) = cache.get(&key) {
            return Some(found.clone());
        }
        let made = unsafe {
            let made = fonts
                .dwrite
                .CreateTextLayout(&utf16(&s.replace(['\r', '\n'], " ")), format, w, h)
                .ok()?;
            made.SetTextAlignment(align).ok()?;
            let dots = fonts.dwrite.CreateEllipsisTrimmingSign(format).ok()?;
            let trim = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                ..Default::default()
            };
            made.SetTrimming(&trim, &dots).ok()?;
            made
        };
        if cache.len() > 192 {
            cache.clear();
        }
        cache.insert(key, made.clone());
        Some(made)
    })
}

fn app_icon(target: &ID2D1RenderTarget, pixels: &[u8], shape: &D2D1_ROUNDED_RECT, alpha: f32) {
    ICONS.with_borrow_mut(|cache| {
        let key = pixels.as_ptr() as usize;
        if !cache.contains_key(&key) {
            let side = shape.rect.right - shape.rect.left;
            let Some(brush) = build_cover_brush(target, pixels, side) else {
                return;
            };
            if cache.len() > 64 {
                cache.clear();
            }
            cache.insert(key, brush);
        }
        if let Some(brush) = cache.get(&key) {
            unsafe {
                brush.SetTransform(&Matrix3x2::translation(shape.rect.left, shape.rect.top));
                brush.SetOpacity(alpha);
                target.FillRoundedRectangle(shape, brush);
            }
        }
    });
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    let text = |s: &str,
                format: &IDWriteTextFormat,
                align: DWRITE_TEXT_ALIGNMENT,
                color: u32,
                [x, y, w, h]: [f32; 4]| {
        let Some(made) = layout(fonts, s, format, w, h, align) else {
            return;
        };
        unsafe {
            brush.SetColor(&rgba(color, alpha));
            target.DrawTextLayout(
                Vector2 { X: x, Y: y },
                &made,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
    };
    let fill = |[x, y, w, h]: [f32; 4], radius: f32, color: u32, a: f32| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
        target.FillRoundedRectangle(&rounded(x, y, w, h, radius), brush);
    };
    let button = |rect: [f32; 4], color: u32, a: f32| {
        let hot = fx::zone(rect);
        fill(hot.rect, 11.0, color, a + 0.08 * hot.amount);
        hot.glow(target, brush, 11.0, alpha);
    };
    let left = DWRITE_TEXT_ALIGNMENT_LEADING;
    let right = DWRITE_TEXT_ALIGNMENT_TRAILING;
    let center = DWRITE_TEXT_ALIGNMENT_CENTER;

    let mut state = notifs::state();
    state.unread = false;
    let (hide, privacy, anims_on) = prefs::read(|p| (p.hide_popups, p.privacy, p.animations));
    let cards = rows(&state.items);

    // ---- header ----
    let title_layout = layout(fonts, "Notifications", &fonts.time, 110.0, 22.0, left);
    if let Some(title) = &title_layout {
        unsafe {
            brush.SetColor(&rgba(INK, alpha));
            target.DrawTextLayout(
                Vector2 {
                    X: PAD + 2.0,
                    Y: HEAD,
                },
                title,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
    }
    if !cards.is_empty() {
        let mut size = DWRITE_TEXT_METRICS::default();
        if let Some(title) = &title_layout {
            unsafe {
                let _ = title.GetMetrics(&mut size);
            }
        }
        let badge = [PAD + 8.0 + size.width, HEAD + 3.0, 22.0, 16.0];
        fill(badge, 8.0, ACCENT, 0.22);
        text(
            &state.items.len().to_string(),
            &fonts.tile_sub,
            center,
            ACCENT,
            badge,
        );
    }
    for (rect, icon, label, on) in [
        (popups_rect(width), "\u{E8BD}", "Popups", !hide),
        (privacy_rect(width), "\u{E72E}", "Privacy", privacy),
    ] {
        let color = if on { MINT } else { MUTED };
        button(
            rect,
            if on { MINT } else { 0xFFFFFF },
            if on { 0.14 } else { 0.05 },
        );
        let [x, y, w, h] = rect;
        text(
            icon,
            &fonts.icon_centered,
            center,
            color,
            [x + 6.0, y, 18.0, h],
        );
        text(
            label,
            &fonts.tile_title,
            center,
            color,
            [x + 22.0, y, w - 26.0, h],
        );
    }

    // ---- cards ----
    let first = state.scroll.min(cards.len().saturating_sub(ROWS));
    state.scroll = first;
    let shown = &cards[first..(first + ROWS).min(cards.len())];
    let animate = alpha > 0.99 && anims_on;

    MOTION.with_borrow_mut(|m| {
        sync(m, &state.items, shown, animate);

        if m.cards.is_empty() {
            let mid = width / 2.0;
            let circle = [mid - 32.0, 180.0, 64.0, 64.0];
            unsafe { brush.SetOpacity(m.emptied.map_or(1.0, |at| ease(at, IN_MS))) };
            fill([mid - 44.0, 168.0, 88.0, 88.0], 44.0, ACCENT, 0.06);
            fill(circle, 32.0, ACCENT, 0.14);
            text("\u{EA8F}", &fonts.icon_centered, center, ACCENT, circle);
            text(
                "All caught up",
                &fonts.time,
                center,
                INK,
                [PAD, 268.0, width - PAD * 2.0, 22.0],
            );
            text(
                "New notifications will land here",
                &fonts.date,
                center,
                MUTED,
                [PAD, 290.0, width - PAD * 2.0, 18.0],
            );
        }

        // leaving cards first, so they stay underneath
        let leaving = m.cards.iter().filter(|c| c.gone.is_some());
        for card in leaving.chain(m.cards.iter().filter(|c| c.gone.is_none())) {
            let item = &card.item;
            let count = card.count;
            let (fade, dx) = card.look();
            let [x, _, w, h] = row_rect(0, width);
            let (x, y) = (x + dx, TOP + ROW * card.row());
            let rect = [x, y, w, h];
            let live = card.gone.is_none();
            let settled = dx.abs() < 0.5 && (y - (TOP + ROW * card.to)).abs() < 0.5;
            if live && settled {
                fx::zone(rect); // redraws when the mouse enters or leaves
            }
            let hovered = live && contains(rect, fx::mouse_pos());
            unsafe { brush.SetOpacity(fade) };
            fill(rect, 14.0, 0xFFFFFF, if hovered { 0.09 } else { 0.045 });

            let icon = [x + 8.0, y + 6.0, 30.0, 30.0];
            let shape = rounded(icon[0], icon[1], icon[2], icon[3], 9.0);
            if let Some(pixels) = &item.icon {
                app_icon(target, pixels, &shape, alpha * fade);
            } else {
                let pick = item.app.bytes().map(usize::from).sum::<usize>() % AVATARS.len();
                fill(icon, 9.0, AVATARS[pick], 0.22);
                let initial: String = item
                    .app
                    .chars()
                    .take(1)
                    .flat_map(char::to_uppercase)
                    .collect();
                text(&initial, &fonts.time, center, AVATARS[pick], icon);
            }

            let tx = x + 48.0;
            text(
                &item.title,
                &fonts.tile_title,
                left,
                INK,
                [tx, y + 4.0, w - 176.0, 17.0],
            );
            text(
                &item.body,
                &fonts.date,
                left,
                MUTED,
                [tx, y + 21.0, w - 164.0, 17.0],
            );

            if hovered {
                let quiet = prefs::read(|p| p.muted.contains(&item.app_id));
                let at = |[bx, _, bw, bh]: [f32; 4]| [bx + dx, y + 9.0, bw, bh];
                for (rect, icon, color) in [
                    (
                        at(bell_rect(0, width)),
                        if quiet { "\u{E7ED}" } else { "\u{EA8F}" },
                        if quiet { 0xFFB38A } else { INK },
                    ),
                    (at(close_rect(0, width)), "\u{E711}", RED),
                ] {
                    button(rect, 0xFFFFFF, 0.08);
                    text(icon, &fonts.icon_centered, center, color, rect);
                }
            } else {
                let meta = if item.time > 0 {
                    format!("{}  ·  {}", item.app, age(item.time))
                } else {
                    item.app.clone()
                };
                text(
                    &meta,
                    &fonts.tile_sub,
                    right,
                    MUTED,
                    [x + w - 120.0, y + 4.0, 110.0, 17.0],
                );
            }

            if count != 1 {
                let shift = if hovered { 108.0 } else { 44.0 };
                let badge = [x + w - shift, y + 23.0, 34.0, 14.0];
                let label = if count == 0 {
                    "Less".to_string()
                } else {
                    format!("+{}", count - 1)
                };
                fill(badge, 7.0, ACCENT, 0.22);
                text(&label, &fonts.tile_sub, center, ACCENT, badge);
            }
        }
        unsafe { brush.SetOpacity(1.0) };
    });

    if !cards.is_empty() {
        button(clear_rect(width), RED, 0.10);
        text(
            "Clear all",
            &fonts.tile_title,
            center,
            RED,
            clear_rect(width),
        );
    }

    // slim scrollbar
    if cards.len() > ROWS {
        let track = ROW * ROWS as f32 - 4.0;
        let thumb = (track * ROWS as f32 / cards.len() as f32).max(18.0);
        let at = first as f32 / (cards.len() - ROWS) as f32 * (track - thumb);
        fill([width - 9.0, TOP + at, 3.0, thumb], 1.5, ACCENT, 0.5);
    }
}

pub fn click(lp: LPARAM, scale: f32, width: f32) {
    let at = (
        f32::from(lp.0 as i16) / scale,
        f32::from((lp.0 >> 16) as i16) / scale,
    );

    if contains(popups_rect(width), at) {
        prefs::update(|p| p.hide_popups = !p.hide_popups);
        banners::apply();
        return;
    }
    if contains(privacy_rect(width), at) {
        prefs::update(|p| p.privacy = !p.privacy);
        return;
    }
    if contains(clear_rect(width), at) {
        notifs::clear();
        return;
    }

    let Some(row) = (0..ROWS).find(|&row| contains(row_rect(row, width), at)) else {
        return;
    };
    let (app_id, title, ids, count) = {
        let state = notifs::state();
        let cards = rows(&state.items);
        let first = state.scroll.min(cards.len().saturating_sub(ROWS));
        let Some(&(index, count)) = cards.get(first + row) else {
            return;
        };
        let top = &state.items[index];
        // a closed stack is dismissed as a whole, an opened one message by message
        let ids: Vec<u32> = state
            .items
            .iter()
            .filter(|i| {
                i.id == top.id || (count > 1 && i.app_id == top.app_id && i.title == top.title)
            })
            .map(|i| i.id)
            .collect();
        (top.app_id.clone(), top.title.clone(), ids, count)
    };

    if contains(close_rect(row, width), at) {
        ids.into_iter().for_each(notifs::dismiss);
    } else if contains(bell_rect(row, width), at) {
        prefs::update(|p| match p.muted.iter().position(|m| *m == app_id) {
            Some(i) => drop(p.muted.remove(i)),
            None => p.muted.push(app_id),
        });
    } else if count != 1 {
        OPEN.with_borrow_mut(|open| {
            *open = (count > 1).then_some((app_id, title));
        });
    } else {
        open_app(&app_id);
        ids.into_iter().for_each(notifs::dismiss);
    }
}

thread_local!(static PEEKING: Cell<bool> = const { Cell::new(false) });

// Between the eyes and the gear
fn peek_rect(width: f32) -> [f32; 4] {
    let x = width / 2.0 + 44.0;
    [x, 8.0, width - PAD - 34.0 - x, 28.0]
}

pub fn peeking() -> bool {
    PEEKING.get()
}

pub fn peek_hit(x: f32, y: f32, width: f32) -> bool {
    PEEKING.get() && contains(peek_rect(width), (x, y))
}

pub fn peek(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    let alert = notifs::state()
        .alert()
        .map(|(item, _)| (item.id, item.app.clone(), item.title.clone()));
    PEEKING.set(alert.is_some());
    let Some((id, app, title)) = alert else {
        return;
    };

    let line = if id != 0 && prefs::read(|p| p.privacy) {
        format!("{app}: New notification")
    } else {
        format!("{app}: {title}")
    };
    let rect = peek_rect(width);
    let hot = fx::zone(rect);
    let [x, y, w, h] = hot.rect;
    unsafe {
        brush.SetColor(&rgba(MINT, 0.16 * alpha));
        target.FillRoundedRectangle(&rounded(x, y, w, h, 14.0), brush);
        hot.glow(target, brush, 14.0, alpha);
        brush.SetColor(&rgba(MINT, alpha));
        target.FillRoundedRectangle(&rounded(x + 10.0, y + 11.0, 6.0, 6.0, 3.0), brush);
        if let Some(text) = layout(
            fonts,
            &line,
            &fonts.tile_title,
            w - 32.0,
            h,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        ) {
            brush.SetColor(&rgba(INK, alpha));
            target.DrawTextLayout(
                Vector2 { X: x + 22.0, Y: y },
                &text,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
    }
}

pub fn scroll(down: bool) {
    let mut state = notifs::state();
    let last = rows(&state.items).len().saturating_sub(ROWS);
    state.scroll = if down {
        state.scroll + 1
    } else {
        state.scroll.saturating_sub(1)
    }
    .min(last);
}

fn open_app(app_id: &str) {
    use windows::{
        Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
        core::{HSTRING, PCWSTR, w},
    };
    let path = HSTRING::from(format!(r"shell:AppsFolder\{app_id}"));
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &path,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}
