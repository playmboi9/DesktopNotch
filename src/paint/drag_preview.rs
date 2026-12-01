use super::{Image, LayerPixels, PARGB, rect, rounded};
use std::{
    mem::size_of,
    ptr::{copy_nonoverlapping, null_mut},
    result::Result::Ok,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::POINT,
        Graphics::{
            Gdi::*,
            GdiPlus::{Ok as GDI_OK, *},
        },
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

const MAX_WIDTH: f32 = 176.0;
const MAX_HEIGHT: f32 = 112.0;
const PADDING: f32 = 24.0;
const FRAME_INTERVAL: Duration = Duration::from_micros(8_333);

pub struct DragPreview {
    return_bounds: Option<Sender<RectF>>,
    worker: Option<JoinHandle<()>>,
}

impl DragPreview {
    pub unsafe fn new(image: &Image, bounds: RectF, scale: f32, motion: bool) -> Option<Self> {
        let mut bitmap = unsafe { PreviewBitmap::copy(image)? };
        let (return_bounds, commands) = mpsc::channel();
        // DoDragDrop can wait for another window's DragEnter or DragOver response.
        // Keep the layered HWND, rendering, and cursor tracking on their own thread.
        let worker = thread::Builder::new()
            .name("notch-drag-preview".into())
            .spawn(move || unsafe {
                if let Some(image) = bitmap.image()
                    && let Some(overlay) = Overlay::new(image, bounds, scale, motion)
                {
                    overlay.run(commands);
                }
            })
            .ok()?;
        Some(Self {
            return_bounds: Some(return_bounds),
            worker: Some(worker),
        })
    }

    pub fn return_to(&self, bounds: RectF) -> bool {
        self.return_bounds
            .as_ref()
            .is_some_and(|sender| sender.send(bounds).is_ok())
    }

    pub fn finished(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| worker.is_finished())
    }
}

impl Drop for DragPreview {
    fn drop(&mut self) {
        self.return_bounds.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct PreviewBitmap {
    width: i32,
    height: i32,
    pixels: Vec<u32>,
}

impl PreviewBitmap {
    unsafe fn copy(image: &Image) -> Option<Self> {
        let (width, height) = image.1;
        let (width, height) = (width as i32, height as i32);
        let bounds = Rect {
            X: 0,
            Y: 0,
            Width: width,
            Height: height,
        };
        let mut pixels = vec![0_u32; (width * height) as usize];
        let mut bits = BitmapData::default();
        unsafe {
            if GdipBitmapLockBits(image.0, &bounds, ImageLockModeRead as u32, PARGB, &mut bits)
                != GDI_OK
            {
                return None;
            }
            let stride = (width * 4) as usize;
            for row in 0..height as isize {
                copy_nonoverlapping(
                    bits.Scan0.cast::<u8>().offset(row * bits.Stride as isize),
                    pixels.as_mut_ptr().cast::<u8>().add(row as usize * stride),
                    stride,
                );
            }
            GdipBitmapUnlockBits(image.0, &mut bits);
        }
        Some(Self {
            width,
            height,
            pixels,
        })
    }

    unsafe fn image(&mut self) -> Option<Image> {
        let mut image = null_mut();
        let status = unsafe {
            GdipCreateBitmapFromScan0(
                self.width,
                self.height,
                self.width * 4,
                PARGB,
                self.pixels.as_mut_ptr().cast(),
                &mut image,
            )
        };
        (status == GDI_OK).then(|| Image(image, (self.width as f32, self.height as f32)))
    }
}

struct Overlay {
    window: windows_sys::Win32::Foundation::HWND,
    pixels: LayerPixels,
    image: Image,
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

impl Overlay {
    unsafe fn new(image: Image, bounds: RectF, scale: f32, motion: bool) -> Option<Self> {
        let mut cursor = POINT::default();
        unsafe {
            if GetCursorPos(&mut cursor) == 0 {
                return None;
            }
            let source = Card::fit(&image, bounds);
            let lifted = Card::fit(
                &image,
                rect(0.0, 0.0, MAX_WIDTH * scale, MAX_HEIGHT * scale),
            );
            let width = (source.width.max(lifted.width) + 2.0 * PADDING * scale).ceil() as i32;
            let height = (source.height.max(lifted.height) + 2.0 * PADDING * scale).ceil() as i32;
            let pixels = LayerPixels::new(width, height)?;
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
                width,
                height,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            );
            if window.is_null() {
                return None;
            }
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
            preview.follow(cursor, 0.001);
            if !preview.paint(1.0) {
                return None;
            }
            ShowWindow(window, SW_SHOWNOACTIVATE);
            Some(preview)
        }
    }

    unsafe fn run(mut self, commands: Receiver<RectF>) {
        unsafe {
            loop {
                let start = Instant::now();
                let mut message = MSG::default();
                while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if message.message == WM_QUIT {
                        return;
                    }
                    DispatchMessageW(&message);
                }
                if !self.frame(start) {
                    return;
                }
                match commands.recv_timeout(FRAME_INTERVAL.saturating_sub(start.elapsed())) {
                    Ok(bounds) if self.motion => {
                        self.source = Card::fit(&self.image, bounds);
                        self.returning = Some((Instant::now(), self.card));
                    }
                    Ok(_) | Err(RecvTimeoutError::Disconnected) => return,
                    Err(RecvTimeoutError::Timeout) => {}
                }
            }
        }
    }

    unsafe fn frame(&mut self, now: Instant) -> bool {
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
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let near_bottom = unsafe {
            let handle = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
            GetMonitorInfoW(handle, &mut monitor) != 0
                && monitor.rcMonitor.bottom - cursor.y < self.pixels.size.cy + 4
        };
        let side = if near_bottom { -1.0 } else { 1.0 };
        // Keep the entire overlay out of the cursor's hit-test point during OLE drag.
        let edge = cursor.y as f32 + (self.pixels.size.cy as f32 * 0.5 + 4.0) * side;
        let y = edge + 4.0 * self.scale * side;
        if self.motion {
            let t = 1.0 - (-30.0 * dt).exp();
            let lag = 34.0 * self.scale;
            self.card.x = mix(self.card.x, x, t).clamp(x - lag, x + lag);
            let wanted = mix(self.card.y, y, t).clamp(y - lag, y + lag);
            self.card.y = if near_bottom {
                wanted.min(edge)
            } else {
                wanted.max(edge)
            };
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
        let half_x = self.pixels.size.cx as f32 * 0.5;
        let half_y = self.pixels.size.cy as f32 * 0.5;
        let card = self.card;
        let bounds = rect(
            -card.width * 0.5,
            -card.height * 0.5,
            card.width,
            card.height,
        );
        unsafe {
            let mut graphics = null_mut();
            if GdipGetImageGraphicsContext(self.pixels.bitmap.cast(), &mut graphics) != GDI_OK {
                return false;
            }
            GdipGraphicsClear(graphics, 0);
            GdipSetPageUnit(graphics, UnitPixel);
            GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
            GdipTranslateWorldTransform(graphics, half_x, half_y, MatrixOrderPrepend);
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
                x: (card.x - half_x).round() as i32,
                y: (card.y - half_y).round() as i32,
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

impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.window) };
    }
}

fn mix(start: f32, end: f32, fraction: f32) -> f32 {
    start + (end - start) * fraction
}
