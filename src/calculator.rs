use crate::{
    fx,
    ui::{Fonts, rgba, rounded, utf16},
};
use std::cell::RefCell;
use windows::Win32::Graphics::{
    Direct2D::{Common::*, *},
    DirectWrite::*,
};

const PAD: f32 = 16.0;
const CARD_W: f32 = 176.0;
const ACCENT: u32 = 0xD4BBFF;
const ACCENT_WARN: u32 = 0xF08A70;
const INK_MAIN: u32 = 0xFFF6FA;
const INK_SUB: u32 = 0xC8C0D6;
const INK_DARK: u32 = 0x1E1B24;
const CHIP_BG: u32 = 0x302A3B;
const LINE: usize = 22; // characters of the expression per line
const MAX_TOKENS: usize = 100;
const FUNCTIONS: [&str; 6] = ["sin(", "cos(", "tan(", "sqrt(", "ln(", "log("];

// (label, what it types), 6 per row
const KEYS: [(&str, &str); 30] = [
    ("sin", "sin("),
    ("cos", "cos("),
    ("tan", "tan("),
    ("√", "sqrt("),
    ("ln", "ln("),
    ("log", "log("),
    ("7", "7"),
    ("8", "8"),
    ("9", "9"),
    ("÷", "/"),
    ("(", "("),
    (")", ")"),
    ("4", "4"),
    ("5", "5"),
    ("6", "6"),
    ("×", "*"),
    ("π", "pi"),
    ("e", "e"),
    ("1", "1"),
    ("2", "2"),
    ("3", "3"),
    ("−", "-"),
    ("x²", "^2"),
    ("AC", "AC"),
    ("0", "0"),
    (".", "."),
    ("^", "^"),
    ("+", "+"),
    ("⌫", "DEL"),
    ("=", "="),
];

struct Calc {
    tokens: Vec<String>,         // one per key press, so ⌫ removes "sin(" in one go
    result: Option<Option<f64>>, // Some(None) is an error
    degrees: bool,
}

thread_local!(static CALC: RefCell<Calc> = const {
    RefCell::new(Calc { tokens: Vec::new(), result: None, degrees: true })
});

// Rounded to 12 significant digits, scientific only when very big or small
fn number(value: f64) -> String {
    let value: f64 = format!("{value:.11e}").parse().unwrap_or(value);
    if value == 0.0 {
        "0".into()
    } else if value.abs() >= 1e12 || value.abs() < 1e-9 {
        format!("{value:e}")
    } else {
        value.to_string()
    }
}

struct Parser<'a> {
    rest: &'a str,
    degrees: bool,
}

impl Parser<'_> {
    fn eat(&mut self, token: &str) -> bool {
        let Some(rest) = self.rest.strip_prefix(token) else {
            return false;
        };
        self.rest = rest;
        true
    }

    fn expression(&mut self) -> Option<f64> {
        let mut value = self.term()?;
        loop {
            if self.eat("+") {
                value += self.term()?;
            } else if self.eat("-") {
                value -= self.term()?;
            } else {
                return Some(value);
            }
        }
    }

    fn term(&mut self) -> Option<f64> {
        let mut value = self.unary()?;
        loop {
            if self.eat("*") {
                value *= self.unary()?;
            } else if self.eat("/") {
                value /= self.unary()?;
            } else {
                return Some(value);
            }
        }
    }

    fn unary(&mut self) -> Option<f64> {
        if self.eat("-") {
            return Some(-self.unary()?);
        }
        if self.eat("+") {
            return self.unary();
        }
        let base = self.primary()?;
        if self.eat("^") {
            Some(base.powf(self.unary()?))
        } else {
            Some(base)
        }
    }

    // What's inside brackets. A missing ")" at the very end is forgiven.
    fn group(&mut self) -> Option<f64> {
        let value = self.expression()?;
        (self.eat(")") || self.rest.is_empty()).then_some(value)
    }

    fn primary(&mut self) -> Option<f64> {
        if self.eat("(") {
            return self.group();
        }
        if self.eat("pi") {
            return Some(std::f64::consts::PI);
        }
        if self.eat("e") {
            return Some(std::f64::consts::E);
        }
        for name in FUNCTIONS {
            if self.eat(name) {
                let v = self.group()?;
                let angle = if self.degrees { v.to_radians() } else { v };
                // sin(180) should be 0, not 0.000000000000000122
                let clean = |r: f64| if r.abs() < 1e-12 { 0.0 } else { r };
                return Some(match name {
                    "sin(" => clean(angle.sin()),
                    "cos(" => clean(angle.cos()),
                    "tan(" => clean(angle.tan()),
                    "sqrt(" => v.sqrt(),
                    "ln(" => v.ln(),
                    _ => v.log10(),
                });
            }
        }
        self.number()
    }

    fn number(&mut self) -> Option<f64> {
        let digits = |s: &str| {
            s.len()
                - s.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.')
                    .len()
        };
        let mut end = digits(self.rest);
        // exponent, as in a previous result like 1.5e20
        if let Some(tail) = self.rest[end..].strip_prefix('e') {
            let unsigned = tail.strip_prefix(['+', '-']).unwrap_or(tail);
            let count = digits(unsigned);
            if end > 0 && count > 0 {
                end = self.rest.len() - unsigned.len() + count;
            }
        }
        let value = self.rest[..end].parse().ok()?;
        self.rest = &self.rest[end..];
        Some(value)
    }
}

fn evaluate(input: &str, degrees: bool) -> Option<f64> {
    let mut parser = Parser {
        rest: input,
        degrees,
    };
    let value = parser.expression()?;
    (parser.rest.is_empty() && value.is_finite()).then_some(value)
}

impl Calc {
    fn press(&mut self, key: &str) {
        match key {
            "AC" => {
                self.tokens.clear();
                self.result = None;
            }
            "DEL" => {
                if self.result.take().is_none() {
                    self.tokens.pop();
                }
            }
            "=" => {
                if !self.tokens.is_empty() {
                    self.result = Some(evaluate(&self.tokens.concat(), self.degrees));
                }
            }
            _ => {
                // after a result: an operator carries it on, anything else starts fresh
                if let Some(Some(value)) = self.result.take() {
                    self.tokens.clear();
                    if ["+", "-", "*", "/", "^", "^2"].contains(&key) {
                        let value = number(value);
                        if value.starts_with('-') {
                            self.tokens.push(format!("({value})"));
                        } else {
                            self.tokens.push(value);
                        }
                    }
                }
                if self.tokens.len() < MAX_TOKENS {
                    self.tokens.push(key.to_string());
                }
            }
        }
    }
}

// Keyboard input. Returns false for keys the calculator ignores.
pub fn key(c: char) -> bool {
    let value = match c {
        '\r' | '=' => "=".to_string(),
        '\u{8}' => "DEL".to_string(),
        '\u{1b}' => "AC".to_string(),
        ',' => ".".to_string(), // numpad on some layouts
        '0'..='9' | '.' | '+' | '-' | '*' | '/' | '^' | '(' | ')' => c.to_string(),
        _ => return false,
    };
    CALC.with_borrow_mut(|calc| calc.press(&value));
    true
}

// A labelled rounded button (the timer page uses it too)
pub fn button(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    rect: [f32; 4],
    label: &str,
    accent: bool,
    alpha: f32,
) {
    let (color, opacity) = if accent {
        (ACCENT, 0.96)
    } else {
        (CHIP_BG, 1.0)
    };
    let hot = fx::zone(rect);
    let [x, y, w, h] = hot.rect;
    unsafe {
        brush.SetColor(&rgba(color, opacity * alpha));
        target.FillRoundedRectangle(&rounded(x, y, w, h, 10.0), brush);
        hot.glow(target, brush, 10.0, alpha);
        brush.SetColor(&rgba(if accent { INK_DARK } else { INK_MAIN }, alpha));
        target.DrawText(
            &utf16(label),
            &fonts.body,
            &D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

fn key_rect(i: usize, width: f32) -> [f32; 4] {
    let left = PAD + CARD_W + 8.0;
    let w = (width - PAD - left - 4.0 * 5.0) / 6.0;
    [
        left + (w + 4.0) * (i % 6) as f32,
        92.0 + 31.2 * (i / 6) as f32,
        w,
        27.2,
    ]
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    let fill = |x: f32, y: f32, w: f32, h: f32, r: f32, color: u32, opacity: f32| unsafe {
        brush.SetColor(&rgba(color, opacity * alpha));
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

    fill(PAD, 88.0, 62.0, 20.0, 10.0, CHIP_BG, 1.0);
    text(
        "\u{2039} Back",
        &fonts.mini_label,
        INK_MAIN,
        [PAD, 88.0, PAD + 62.0, 108.0],
    );

    CALC.with_borrow(|calc| {
        // DEG | RAD switch
        fill(100.0, 88.0, 92.0, 20.0, 10.0, CHIP_BG, 1.0);
        let on = if calc.degrees { 100.0 } else { 146.0 };
        fill(on + 2.0, 90.0, 42.0, 16.0, 8.0, ACCENT, 0.96);
        for (label, x, active) in [("DEG", 100.0, calc.degrees), ("RAD", 146.0, !calc.degrees)] {
            let color = if active { INK_DARK } else { INK_SUB };
            text(label, &fonts.mini_label, color, [x, 88.0, x + 46.0, 108.0]);
            fx::zone([x, 88.0, 46.0, 20.0]).glow(target, brush, 10.0, alpha);
        }

        fill(PAD, 114.0, CARD_W, 130.0, 16.0, ACCENT, 0.11);
        let (left, right) = (PAD + 12.0, PAD + CARD_W - 12.0);

        // the last three lines of what's been typed
        let typed: Vec<char> = calc
            .tokens
            .concat()
            .replace("sqrt", "√")
            .replace("pi", "π")
            .replace('*', "×")
            .replace('/', "÷")
            .replace('-', "−")
            .chars()
            .collect();
        let lines: Vec<String> = typed.chunks(LINE).map(|c| c.iter().collect()).collect();
        for (i, line) in lines.iter().skip(lines.len().saturating_sub(3)).enumerate() {
            let y = 122.0 + 18.0 * i as f32;
            text(line, &fonts.label, INK_SUB, [left, y, right, y + 18.0]);
        }

        let (result, color) = match calc.result {
            Some(Some(value)) => (number(value), INK_MAIN),
            Some(None) => ("Error".to_string(), ACCENT_WARN),
            None if calc.tokens.is_empty() => ("0".to_string(), INK_MAIN),
            None => return,
        };
        let format = if result.len() > 9 {
            &fonts.label
        } else {
            &fonts.hero
        };
        text(&result, format, color, [left, 196.0, right, 236.0]);
    });

    for (i, (label, value)) in KEYS.iter().enumerate() {
        button(
            target,
            brush,
            fonts,
            key_rect(i, width),
            label,
            *value == "=",
            alpha,
        );
    }
}

pub fn click(x: f32, y: f32, width: f32) {
    if (88.0..108.0).contains(&y) && (100.0..192.0).contains(&x) {
        CALC.with_borrow_mut(|c| {
            c.degrees = x < 146.0;
            c.result = None;
        });
        return;
    }
    let hit = (0..KEYS.len()).find(|&i| {
        let [left, top, w, h] = key_rect(i, width);
        (left..left + w).contains(&x) && (top..top + h).contains(&y)
    });
    if let Some(i) = hit {
        CALC.with_borrow_mut(|c| c.press(KEYS[i].1));
    }
}
