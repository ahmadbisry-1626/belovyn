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
use windows_numerics::Vector2;

const NOTCH: (f32, f32) = (155.0, 45.0);
const PANEL: (f32, f32) = (580.0, 260.0);
const MAX: (f32, f32) = (640.0, 300.0);
const RADIUS: f32 = 24.0;

pub fn width(open: f32) -> f32 {
    (NOTCH.0 + (PANEL.0 - NOTCH.0) * open).clamp(NOTCH.0, MAX.0)
}

pub struct Canvas {
    target: ID2D1DCRenderTarget,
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
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                ..Default::default()
            };
            Ok(Self {
                target: factory.CreateDCRenderTarget(&props)?,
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

        let notch = crate::notch::prepare(hwnd, &self.fonts);
        let w = (notch + (PANEL.0 - notch) * view.open).clamp(NOTCH.0, MAX.0);
        let h = (NOTCH.1 + (PANEL.1 - NOTCH.1) * view.open).clamp(NOTCH.1, MAX.1);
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

            // Cozy midnight plum panel base
            let brush = self
                .target
                .CreateSolidColorBrush(&rgba(0x1E1B24, 1.0), None)?;
            let radius = RADIUS.min(h / 2.0);
            let body = ui::rounded(0.0, 0.0, w, h, radius);
            self.target.FillRoundedRectangle(&body, &brush);

            let (glow, offset) = crate::prefs::read(|p| (p.glow, p.top_offset));
            if offset == 0 {
                let top = D2D_RECT_F {
                    left: 0.0,
                    top: 0.0,
                    right: w,
                    bottom: radius,
                };
                self.target.FillRectangle(&top, &brush);
            }

            // Subtle inner outline (lightweight, no shadow buffer needed)
            brush.SetColor(&rgba(0xD8BBFF, 0.14));
            let top = if offset == 0 { -radius } else { 0.5 };
            let border = ui::rounded(0.5, top, w - 1.0, h - 0.5 - top, radius);
            self.target.DrawRoundedRectangle(&border, &brush, 1.0, None);

            // Eyes + cute pastel blush cheeks
            let eyes = crate::notch::eyes_center(w, view.open);
            for (side, x) in [-1.0_f32, 1.0_f32]
                .into_iter()
                .zip([eyes - 7.5 + view.look, eyes + 7.5 + view.look])
            {
                let oval = |grow: f32| D2D1_ELLIPSE {
                    point: Vector2 {
                        X: x,
                        Y: NOTCH.1 / 2.0 - 1.0,
                    },
                    radiusX: 4.0 + grow,
                    radiusY: 6.2 * view.eye + grow,
                };
                if glow {
                    brush.SetColor(&rgba(0xD8BBFF, 0.12));
                    self.target.FillEllipse(&oval(4.0), &brush);
                    self.target.FillEllipse(&oval(2.0), &brush);
                }
                brush.SetColor(&rgba(0xFFF6FA, 1.0));
                self.target.FillEllipse(&oval(0.0), &brush);

                // Rosy blush cheek slightly below & outward from each eye
                brush.SetColor(&rgba(0xFF9EB5, 0.72));
                self.target.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: x + side * 6.0,
                            Y: NOTCH.1 / 2.0 + 7.5,
                        },
                        radiusX: 4.2,
                        radiusY: 2.2,
                    },
                    &brush,
                );
            }

            crate::notch::draw(&self.target, &brush, &self.fonts, view.open, w);

            let alpha = ((view.open - 0.6) / 0.4).clamp(0.0, 1.0);
            if alpha > 0.0 {
                ui::panel(&self.target, &brush, &self.fonts, view, w, h, alpha);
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
