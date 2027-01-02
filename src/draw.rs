use crate::ui::{self, View, rgba};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::*,
        },
        UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
    },
    core::Result,
};

const NOTCH: (f32, f32) = (155.0, 45.0);
const PANEL: (f32, f32) = (580.0, 260.0);
const WIDE: f32 = 720.0; // the Calendar tab
const TALL: f32 = 350.0; // the Alerts tab
const MAX: (f32, f32) = (780.0, 440.0);
const RADIUS: f32 = 24.0;

pub fn width(open: f32, wide: f32) -> f32 {
    let panel = PANEL.0 + (WIDE - PANEL.0) * wide;
    (NOTCH.0 + (panel - NOTCH.0) * open).clamp(NOTCH.0, MAX.0)
}

pub struct Canvas {
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    fonts: ui::Fonts,
    dc: HDC,
    bitmap: HBITMAP,
    scale: f32,
}

impl Canvas {
    pub fn new() -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                ..Default::default()
            };
            let target = factory.CreateDCRenderTarget(&props)?;
            let brush = target.CreateSolidColorBrush(&rgba(0x1E1B24, 1.0), None)?;
            Ok(Self {
                target,
                brush,
                fonts: ui::Fonts::new()?,
                dc: CreateCompatibleDC(None),
                bitmap: HBITMAP::default(),
                scale: 0.0,
            })
        }
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    fn resize(&mut self, scale: f32) -> Result<()> {
        if scale == self.scale {
            return Ok(());
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: (MAX.0 * scale).ceil() as i32,
                biHeight: -((MAX.1 * scale).ceil() as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            SelectObject(self.dc, bitmap.into());
            if !self.bitmap.is_invalid() {
                let _ = DeleteObject(self.bitmap.into());
            }
            self.bitmap = bitmap;
        }
        self.scale = scale;
        Ok(())
    }

    pub fn render(&mut self, hwnd: HWND, view: &View) -> Result<()> {
        let scale = unsafe { GetDpiForWindow(hwnd) } as f32 / 96.0;
        self.resize(scale)?;

        let notch = if view.open >= 0.99 {
            crate::notch::width()
        } else {
            crate::notch::prepare(hwnd, &self.fonts)
        };
        let panel = PANEL.0 + (WIDE - PANEL.0) * view.wide;
        let w = (notch + (panel - notch) * view.open).clamp(NOTCH.0, MAX.0);
        let full = PANEL.1 + (TALL - PANEL.1) * view.tall;
        let rest = crate::notch::height();
        let h = (rest + (full - rest) * view.open).clamp(NOTCH.1, MAX.1);
        let size = SIZE {
            cx: (w * scale).round() as i32,
            cy: (h * scale).round() as i32,
        };

        unsafe {
            let area = RECT {
                left: 0,
                top: 0,
                right: size.cx,
                bottom: size.cy,
            };
            self.target.BindDC(self.dc, &area)?;
            self.target.SetDpi(96.0 * scale, 96.0 * scale);
            self.target.BeginDraw();
            crate::fx::begin_frame();
            self.target.Clear(Some(&rgba(0x000000, 0.0)));
            self.target
                .SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            let brush = &self.brush;
            let (offset, glass) = (crate::prefs::top_offset(), crate::prefs::glass());
            // solid while collapsed, 90% once open
            let fade = if glass {
                view.open.clamp(0.0, 1.0)
            } else {
                0.0
            };
            brush.SetColor(&rgba(0x1E1B24, 1.0 - 0.10 * fade));
            let radius = RADIUS.min(h / 2.0);
            // flush: push the rounded top off screen, so nothing gets painted twice
            let top = if offset == 0 { -radius } else { 0.0 };
            let body = ui::rounded(0.0, top, w, h - top, radius);
            self.target.FillRoundedRectangle(&body, brush);

            // lilac edge, brighter on glass
            brush.SetColor(&rgba(0xD8BBFF, 0.14 + 0.10 * fade));
            let top = if offset == 0 { -radius } else { 0.5 };
            let border = ui::rounded(0.5, top, w - 1.0, h - 0.5 - top, radius);
            self.target.DrawRoundedRectangle(&border, brush, 1.0, None);

            crate::eyes::draw(
                &self.target,
                brush,
                (
                    crate::notch::eyes_center(w, view.open),
                    (rest + (NOTCH.1 - rest) * view.open.clamp(0.0, 1.0)) / 2.0 - 1.0,
                ),
                (view.open, view.eye, view.look),
            );

            crate::notch::draw(&self.target, brush, &self.fonts, view.open, w);

            let alpha = ((view.open - 0.6) / 0.4).clamp(0.0, 1.0);
            if alpha > 0.0 {
                ui::panel(&self.target, brush, &self.fonts, view, w, h, alpha);
            }
            self.target.EndDraw(None, None)?;

            let screen = crate::system::screen_rect();
            let position = POINT {
                x: (screen.left + screen.right - size.cx) / 2,
                y: screen.top + (offset as f32 * scale).round() as i32,
            };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
                ..Default::default()
            };
            UpdateLayeredWindow(
                hwnd,
                None,
                Some(&position),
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
