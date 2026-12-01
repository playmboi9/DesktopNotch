use super::{Image, LayerPixels, rect, rounded};
use std::{ptr::null_mut, rc::Rc, time::Instant};
use windows_sys::{
    Win32::{
        Foundation::POINT,
        Graphics::{Gdi::*, GdiPlus::*},
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

const MAX_WIDTH: f32 = 176.0;
const MAX_HEIGHT: f32 = 112.0;
const PADDING: f32 = 24.0;

pub struct DragPreview {
    window: windows_sys::Win32::Foundation::HWND,
    pixels: LayerPixels,
    image: Rc<Image>,
    scale: f32,
    motion: bool,
    source: Card,
    card: Card,
    lift: (f32, f32),
    previous: Instant,
    cursor: POINT,
    tilt_speed: f32,
    returning: Option<(Instant, Card)>,
}

#[derive(Clone, Copy)]
struct Card {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    angle: f32,
}

impl Card {
    fn fit(image: &Image, bounds: RectF) -> Self {
        let (width, height) = image.1;
        let fit = (bounds.Width / width).min(bounds.Height / height);
        Self {
            x: bounds.X + bounds.Width * 0.5,
            y: bounds.Y + bounds.Height * 0.5,
            width: width * fit,
            height: height * fit,
            angle: 0.0,
        }
    }
}

impl DragPreview {
    pub unsafe fn new(image: Rc<Image>, bounds: RectF, scale: f32, motion: bool) -> Option<Self> {
        let mut cursor = POINT::default();
        unsafe {
            if GetCursorPos(&mut cursor) == 0 {
                return None;
            }
            let side = ((MAX_WIDTH + PADDING * 2.0) * scale).ceil() as i32;
            let pixels = LayerPixels::new(side, side)?;
            // A transparent layered popup sits above other apps and lets OLE hit-test through it.
            let window = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                side,
                side,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            );
            if window.is_null() {
                return None;
            }
            let source = Card::fit(&image, bounds);
            let lifted = Card::fit(
                &image,
                rect(0.0, 0.0, MAX_WIDTH * scale, MAX_HEIGHT * scale),
            );
            let mut preview = Self {
                window,
                pixels,
                image,
                scale,
                motion,
                source,
                card: source,
                lift: (lifted.width, lifted.height),
                previous: Instant::now(),
                cursor,
                tilt_speed: 0.0,
                returning: None,
            };
            if !motion {
                preview.follow(cursor, 1.0);
            }
            if !preview.paint(1.0) {
                return None;
            }
            ShowWindow(window, SW_SHOWNOACTIVATE);
            Some(preview)
        }
    }

    pub fn return_to(&mut self, bounds: RectF) -> bool {
        if self.motion {
            self.source = Card::fit(&self.image, bounds);
            self.returning = Some((Instant::now(), self.card));
        }
        self.motion
    }

    pub unsafe fn frame(&mut self, now: Instant) -> bool {
        let opacity = if let Some((started, from)) = self.returning {
            let time = now.duration_since(started).as_secs_f32() / 0.25;
            if time >= 1.0 {
                return false;
            }
            let t = 1.0 - (1.0 - time).powi(3);
            self.card = Card {
                x: mix(from.x, self.source.x, t),
                y: mix(from.y, self.source.y, t),
                width: mix(from.width, self.source.width, t),
                height: mix(from.height, self.source.height, t),
                angle: from.angle * (1.0 - t),
            };
            (1.0 - time) * 1.6
        } else {
            let mut cursor = POINT::default();
            if unsafe { GetCursorPos(&mut cursor) } != 0 {
                let dt = now
                    .duration_since(self.previous)
                    .as_secs_f32()
                    .clamp(0.001, 0.05);
                self.follow(cursor, dt);
            }
            1.0
        };
        self.previous = now;
        unsafe { self.paint(opacity.min(1.0)) }
    }

    fn follow(&mut self, cursor: POINT, dt: f32) {
        let (width, height) = self.lift;
        let x = cursor.x as f32 + width * 0.35 + 8.0 * self.scale;
        let y = cursor.y as f32 + height * 0.43 + 8.0 * self.scale;
        if self.motion {
            let t = 1.0 - (-30.0 * dt).exp();
            let lag = 34.0 * self.scale;
            self.card.x = mix(self.card.x, x, t).clamp(x - lag, x + lag);
            self.card.y = mix(self.card.y, y, t).clamp(y - lag, y + lag);
            self.card.width = mix(self.card.width, width, t);
            self.card.height = mix(self.card.height, height, t);

            let cursor_speed = (cursor.x - self.cursor.x) as f32 / (dt * self.scale);
            let target = (cursor_speed * 0.006).clamp(-8.0, 8.0);
            // Underdamped rotation keeps swinging briefly when the cursor stops or reverses.
            let offset = self.card.angle - target;
            let (sin, cos) = (18.0 * dt).sin_cos();
            let decay = (-12.0 * dt).exp();
            let sine_term = (self.tilt_speed + 12.0 * offset) / 18.0;
            let next = offset * cos + sine_term * sin;
            self.card.angle = target + next * decay;
            self.tilt_speed = (18.0 * (sine_term * cos - offset * sin) - 12.0 * next) * decay;
        } else {
            self.card = Card {
                x,
                y,
                width,
                height,
                angle: 0.0,
            };
        }
        self.cursor = cursor;
    }

    unsafe fn paint(&self, opacity: f32) -> bool {
        let half = self.pixels.size.cx as f32 * 0.5;
        let card = self.card;
        let bounds = rect(
            -card.width * 0.5,
            -card.height * 0.5,
            card.width,
            card.height,
        );
        unsafe {
            let mut graphics = null_mut();
            if GdipGetImageGraphicsContext(self.pixels.bitmap.cast(), &mut graphics) != Ok {
                return false;
            }
            GdipGraphicsClear(graphics, 0);
            GdipSetPageUnit(graphics, UnitPixel);
            GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
            GdipTranslateWorldTransform(graphics, half, half, MatrixOrderPrepend);
            GdipRotateWorldTransform(graphics, card.angle, MatrixOrderPrepend);
            let scale = self.scale;
            for (padding, tint) in [(8.0, 0x24000000), (5.0, 0x38000000), (2.0, 0x52000000)] {
                let p = padding * scale;
                rounded(
                    graphics,
                    rect(
                        bounds.X - p,
                        bounds.Y - p + 4.0 * scale,
                        bounds.Width + p * 2.0,
                        bounds.Height + p * 2.0,
                    ),
                    p + 3.0 * scale,
                    tint,
                );
            }
            rounded(
                graphics,
                rect(
                    bounds.X - scale,
                    bounds.Y - scale,
                    bounds.Width + scale * 2.0,
                    bounds.Height + scale * 2.0,
                ),
                3.0 * scale,
                0xff303034,
            );
            self.image.draw_fit(graphics, bounds);
            GdipDeleteGraphics(graphics);
            let destination = POINT {
                x: (card.x - half).round() as i32,
                y: (card.y - half).round() as i32,
            };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: (opacity * 255.0).round() as u8,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(
                self.window,
                null_mut(),
                &destination,
                &self.pixels.size,
                self.pixels.dc,
                &POINT::default(),
                0,
                &blend,
                ULW_ALPHA,
            ) != 0
        }
    }
}

impl Drop for DragPreview {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.window) };
    }
}

fn mix(start: f32, end: f32, fraction: f32) -> f32 {
    start + (end - start) * fraction
}
