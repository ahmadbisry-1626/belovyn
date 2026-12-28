use crate::ui::{Fonts, rgba, rounded, utf16};
use std::cell::RefCell;
use windows::Win32::Graphics::{
    Direct2D::{Common::*, *},
    DirectWrite::*,
};

const PAD: f32 = 16.0;
const KEYS: [&str; 20] = [
    "7", "8", "9", "÷", "C", //
    "4", "5", "6", "×", "⌫", //
    "1", "2", "3", "−", "±", //
    "0", ".", "%", "+", "=",
];

#[derive(Default)]
struct Calc {
    entry: String,
    total: Option<f64>,
    op: Option<&'static str>,
    done: bool, // showing a result, the next digit starts fresh
}

thread_local!(static CALC: RefCell<Calc> = RefCell::default());

fn number(value: f64) -> String {
    if value.is_finite() { format!("{}", (value * 1e10).round() / 1e10) } else { "Error".into() }
}

impl Calc {
    fn value(&self) -> Option<f64> {
        self.entry.parse().ok()
    }

    // Finish the pending operation with what's typed
    fn resolve(&mut self) {
        let Some(right) = self.value() else { return };
        let result = match (self.total, self.op) {
            (Some(left), Some("+")) => left + right,
            (Some(left), Some("−")) => left - right,
            (Some(left), Some("×")) => left * right,
            (Some(left), Some("÷")) => left / right,
            _ => right,
        };
        self.total = Some(result);
        self.entry.clear();
    }

    fn press(&mut self, key: &'static str) {
        let digit = key == "." || key.chars().all(|c| c.is_ascii_digit());
        if std::mem::take(&mut self.done) && digit {
            self.entry.clear();
        }
        match key {
            "C" => *self = Self::default(),
            "⌫" => drop(self.entry.pop()),
            "±" => {
                if let Some(v) = self.value() {
                    self.entry = number(-v);
                }
            }
            "%" => {
                if let Some(v) = self.value() {
                    self.entry = number(v / 100.0);
                }
            }
            "+" | "−" | "×" | "÷" => {
                self.resolve();
                self.op = Some(key);
            }
            "=" => {
                self.resolve();
                if let Some(total) = self.total.take() {
                    self.entry = number(total);
                }
                self.op = None;
                self.done = true;
            }
            "." if self.entry.contains('.') => {}
            _ if self.entry.len() < 15 => self.entry.push_str(key),
            _ => {}
        }
    }

    fn display(&self) -> String {
        let pending = match (self.total, self.op) {
            (Some(total), Some(op)) => format!("{} {op} ", number(total)),
            _ => String::new(),
        };
        let typed = match (self.entry.as_str(), &self.op) {
            ("", None) => "0",
            (entry, _) => entry,
        };
        format!("{pending}{typed}")
    }
}

// A labelled rounded button (the timer page uses it too)
pub fn button(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    [x, y, w, h]: [f32; 4],
    label: &str,
    accent: bool,
    alpha: f32,
) {
    let (color, opacity) = if accent { (0x8bdfff, 0.15) } else { (0xffffff, 0.06) };
    unsafe {
        brush.SetColor(&rgba(color, opacity * alpha));
        target.FillRoundedRectangle(&rounded(x, y, w, h, 8.0), brush);
        brush.SetColor(&rgba(if accent { 0x8bdfff } else { 0xdddddd }, alpha));
        target.DrawText(
            &utf16(label),
            &fonts.body,
            &D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h },
            brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

fn key_rect(i: usize, width: f32) -> [f32; 4] {
    let w = (width - PAD * 2.0 - 4.0 * 4.0) / 5.0;
    [PAD + (w + 4.0) * (i % 5) as f32, 114.0 + 30.0 * (i / 5) as f32, w, 27.0]
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    let display = CALC.with_borrow(Calc::display);
    unsafe {
        brush.SetColor(&rgba(0xffffff, alpha));
        target.DrawText(
            &utf16(&display),
            &fonts.body,
            &D2D_RECT_F { left: 90.0, top: 88.0, right: width - 90.0, bottom: 110.0 },
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
    // tools.rs doesn't draw a back link for this page
    unsafe {
        brush.SetColor(&rgba(0x8bdfff, alpha));
        target.DrawText(
            &utf16("‹ Back"),
            &fonts.date,
            &D2D_RECT_F { left: PAD, top: 90.0, right: 90.0, bottom: 106.0 },
            brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
    for (i, key) in KEYS.iter().enumerate() {
        button(target, brush, fonts, key_rect(i, width), key, *key == "=", alpha);
    }
}

pub fn click(x: f32, y: f32, width: f32) {
    let hit = (0..KEYS.len()).find(|&i| {
        let [left, top, w, h] = key_rect(i, width);
        (left..left + w).contains(&x) && (top..top + h).contains(&y)
    });
    if let Some(i) = hit {
        CALC.with_borrow_mut(|c| c.press(KEYS[i]));
    }
}
