use std::{mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, SIZE},
    Graphics::{Gdi::*, GdiPlus::*},
    UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow},
};

pub const WIDTH: f32 = 400.0;
pub const HEIGHT: f32 = 150.0;
pub const IDLE_WIDTH: f32 = 210.0;
pub const IDLE_HEIGHT: f32 = 32.0;
pub const SHELF_Y: f32 = 51.0;
pub const SHELF_BOTTOM: f32 = 102.0;
pub const TRACK_X: f32 = 62.0;
pub const TRACK_WIDTH: f32 = 300.0;

const TEXT: u32 = 0xfff0eff5;
const MUTED: u32 = 0xff9f9da9;
const ACCENT: u32 = 0xffb9a7f7;
const PANEL: u32 = 0xff050507;
const EDGE: u32 = 0x14ffffff;
const TRACK: u32 = 0xff2b2832;

pub struct Scene<'a> {
    pub time: &'a str,
    pub date: &'a str,
    pub battery: Option<(u8, bool)>,
    pub audio: Option<(f32, bool)>,
    pub file: Option<&'a str>,
    pub file_count: usize,
    pub opening: f32,
}

pub fn dimensions(opening: f32) -> (f32, f32) {
    let progress = opening.clamp(0.0, 1.0);
    (
        IDLE_WIDTH + (WIDTH - IDLE_WIDTH) * progress,
        IDLE_HEIGHT + (HEIGHT - IDLE_HEIGHT) * progress,
    )
}
pub struct Surface {
    dc: HDC,
    dib: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
    bitmap: *mut GpBitmap,
    scale: f32,
}

impl Surface {
    pub unsafe fn new(scale: f32) -> Option<Self> {
        let (width, height) = (
            (WIDTH * scale).ceil() as i32,
            (HEIGHT * scale).ceil() as i32,
        );
        let mut surface = Self {
            dc: unsafe { CreateCompatibleDC(null_mut()) },
            dib: null_mut(),
            previous: null_mut(),
            bits: null_mut(),
            bitmap: null_mut(),
            scale,
        };
        if surface.dc.is_null() {
            return None;
        }
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = null_mut();
        surface.dib = unsafe {
            CreateDIBSection(surface.dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0)
        };
        if surface.dib.is_null() || bits.is_null() {
            return None;
        }
        surface.bits = bits.cast();
        surface.previous = unsafe { SelectObject(surface.dc, surface.dib) };
        if surface.previous.is_null() {
            return None;
        }
        // GDI+ PixelFormat32bppPARGB matches the premultiplied DIB expected by User32.
        const PARGB: i32 = 0x000e200b;
        if unsafe {
            GdipCreateBitmapFromScan0(
                width,
                height,
                width * 4,
                PARGB,
                surface.bits,
                &mut surface.bitmap,
            )
        } != Ok
        {
            return None;
        }
        Some(surface)
    }

    pub unsafe fn draw(&self, hwnd: HWND, origin: POINT, scene: Scene<'_>) -> bool {
        let (width, height) = dimensions(scene.opening);
        let left = (WIDTH - width) * 0.5;
        let source = POINT {
            x: (left * self.scale).floor() as i32,
            y: 0,
        };
        let right = ((left + width) * self.scale).ceil() as i32;
        let size = SIZE {
            cx: right - source.x,
            cy: (height * self.scale).ceil() as i32,
        };
        let origin = POINT {
            x: origin.x + source.x,
            y: origin.y,
        };
        unsafe {
            let mut graphics = null_mut();
            if GdipGetImageGraphicsContext(self.bitmap.cast(), &mut graphics) != Ok {
                return false;
            }
            GdipGraphicsClear(graphics, 0);
            GdipSetPageUnit(graphics, UnitPixel);
            GdipScaleWorldTransform(graphics, self.scale, self.scale, MatrixOrderAppend);
            GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
            GdipSetTextRenderingHint(graphics, TextRenderingHintAntiAliasGridFit);
            notch(graphics, left, width, height);

            let mut family = null_mut();
            let face = windows_sys::core::w!("Segoe UI");
            if GdipCreateFontFamilyFromName(face, null_mut(), &mut family) == Ok {
                if scene.opening >= 0.96 {
                    draw_card(graphics, family, &scene);
                } else {
                    draw_status(graphics, family, &scene);
                }
                GdipDeleteFontFamily(family);
            }

            GdipDeleteGraphics(graphics);
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(
                hwnd,
                null_mut(),
                &origin,
                &size,
                self.dc,
                &source,
                0,
                &blend,
                ULW_ALPHA,
            ) != 0
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            if !self.bitmap.is_null() {
                GdipDisposeImage(self.bitmap.cast());
            }
            if !self.previous.is_null() {
                SelectObject(self.dc, self.previous);
            }
            if !self.dib.is_null() {
                DeleteObject(self.dib);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
        }
    }
}

fn rect(x: f32, y: f32, width: f32, height: f32) -> RectF {
    RectF {
        X: x,
        Y: y,
        Width: width,
        Height: height,
    }
}

unsafe fn notch(graphics: *mut GpGraphics, left: f32, width: f32, bottom: f32) {
    const EAR: f32 = 13.0;
    const RADIUS: f32 = 18.0;
    let side = left + EAR;
    let right = left + width - EAR;
    let turn = bottom - RADIUS;
    let mut path = null_mut();
    unsafe {
        if GdipCreatePath(FillModeAlternate, &mut path) != Ok {
            return;
        }
        // Mirrored cubic paths form the concave ears at the screen edge.
        GdipAddPathBezier(path, left, 0.0, left + 8.0, 0.0, side, 6.0, side, EAR);
        GdipAddPathLine(path, side, EAR, side, turn);
        GdipAddPathArc(path, side, bottom - 36.0, 36.0, 36.0, 180.0, -90.0);
        GdipAddPathLine(path, side + RADIUS, bottom, right - RADIUS, bottom);
        GdipAddPathArc(path, right - 36.0, bottom - 36.0, 36.0, 36.0, 90.0, -90.0);
        GdipAddPathLine(path, right, turn, right, EAR);
        GdipAddPathBezier(
            path,
            right,
            EAR,
            right,
            6.0,
            right + 5.0,
            0.0,
            left + width,
            0.0,
        );
        solid(PANEL, |brush| {
            GdipFillPath(graphics, brush, path);
        });
        GdipSetClipPath(graphics, path, CombineModeReplace);
        let mut pen = null_mut();
        if GdipCreatePen1(EDGE, 2.0, UnitPixel, &mut pen) == Ok {
            GdipDrawPath(graphics, pen, path);
            GdipDeletePen(pen);
        }
        GdipResetClip(graphics);
        GdipDeletePath(path);
    }
}

unsafe fn draw_status(graphics: *mut GpGraphics, family: *mut GpFontFamily, scene: &Scene<'_>) {
    let left = (WIDTH - IDLE_WIDTH) * 0.5;
    unsafe {
        for (i, height) in [4.0, 9.0, 13.0, 7.0].into_iter().enumerate() {
            rounded(
                graphics,
                rect(
                    left + 40.0 + i as f32 * 4.0,
                    16.0 - height * 0.5,
                    2.0,
                    height,
                ),
                1.0,
                ACCENT,
            );
        }
        label(
            graphics,
            family,
            scene.time,
            rect(left + 87.0, 6.0, 54.0, 22.0),
            14.0,
            TEXT,
        );
        if let Some((level, powered)) = scene.battery {
            label(
                graphics,
                family,
                &format!("{level}%"),
                rect(left + 137.0, 7.0, 47.0, 19.0),
                12.0,
                if powered { ACCENT } else { MUTED },
            );
        }
    }
}

unsafe fn draw_card(graphics: *mut GpGraphics, family: *mut GpFontFamily, scene: &Scene<'_>) {
    unsafe {
        label(
            graphics,
            family,
            scene.time,
            rect(31.0, 12.0, 75.0, 32.0),
            23.0,
            TEXT,
        );
        label(
            graphics,
            family,
            scene.date,
            rect(109.0, 20.0, 121.0, 23.0),
            13.0,
            MUTED,
        );
        if let Some((level, powered)) = scene.battery {
            let color = if powered { ACCENT } else { TEXT };
            rounded(graphics, rect(313.0, 24.0, 19.0, 10.0), 3.0, MUTED);
            rounded(graphics, rect(314.0, 25.0, 17.0, 8.0), 2.0, PANEL);
            rounded(
                graphics,
                rect(316.0, 27.0, 13.0 * f32::from(level) / 100.0, 4.0),
                1.0,
                color,
            );
            rounded(graphics, rect(333.0, 27.0, 2.0, 4.0), 1.0, MUTED);
            label(
                graphics,
                family,
                &format!("{level}%"),
                rect(339.0, 20.0, 47.0, 23.0),
                13.0,
                color,
            );
        }

        rounded(
            graphics,
            rect(31.0, SHELF_Y, 338.0, SHELF_BOTTOM - SHELF_Y),
            12.0,
            0xff24202c,
        );
        rounded(
            graphics,
            rect(32.0, SHELF_Y + 1.0, 336.0, SHELF_BOTTOM - SHELF_Y - 2.0),
            11.0,
            0xff111017,
        );
        rounded(graphics, rect(43.0, 63.0, 27.0, 27.0), 7.0, TRACK);
        let mut pen = null_mut();
        if GdipCreatePen1(ACCENT, 1.5, UnitPixel, &mut pen) == Ok {
            GdipDrawLine(graphics, pen, 56.5, 68.0, 56.5, 77.0);
            GdipDrawLine(graphics, pen, 53.0, 73.5, 56.5, 77.0);
            GdipDrawLine(graphics, pen, 56.5, 77.0, 60.0, 73.5);
            GdipDrawLines(
                graphics,
                pen,
                [
                    PointF { X: 50.0, Y: 77.0 },
                    PointF { X: 50.0, Y: 82.0 },
                    PointF { X: 63.0, Y: 82.0 },
                    PointF { X: 63.0, Y: 77.0 },
                ]
                .as_ptr(),
                4,
            );
            GdipDeletePen(pen);
        }
        let (title, hint) = if let Some(file) = scene.file {
            (file, "Открыть в Проводнике")
        } else {
            ("Полка файлов", "Перетащи сюда файл или папку")
        };
        label(
            graphics,
            family,
            title,
            rect(82.0, 58.0, 244.0, 22.0),
            14.0,
            TEXT,
        );
        label(
            graphics,
            family,
            hint,
            rect(82.0, 78.0, 252.0, 20.0),
            11.0,
            MUTED,
        );
        if scene.file_count > 1 {
            label(
                graphics,
                family,
                &format!("+{}", scene.file_count - 1),
                rect(332.0, 65.0, 34.0, 22.0),
                12.0,
                ACCENT,
            );
        }

        if let Some((volume, muted)) = scene.audio {
            speaker(graphics, 36.0, 119.0, muted);
            rounded(graphics, rect(TRACK_X, 123.0, TRACK_WIDTH, 4.0), 2.0, TRACK);
            let fill = volume * TRACK_WIDTH;
            rounded(
                graphics,
                rect(TRACK_X, 123.0, fill, 4.0),
                2.0,
                if muted { MUTED } else { ACCENT },
            );
            oval(graphics, rect(TRACK_X + fill - 4.0, 121.0, 8.0, 8.0), TEXT);
        } else {
            label(
                graphics,
                family,
                "Нет устройства вывода",
                rect(32.0, 116.0, 334.0, 23.0),
                12.0,
                MUTED,
            );
        }
    }
}

unsafe fn rounded(graphics: *mut GpGraphics, bounds: RectF, radius: f32, color: u32) {
    if bounds.Width <= 0.0 || bounds.Height <= 0.0 {
        return;
    }
    unsafe {
        let (x, y, w, h) = (bounds.X, bounds.Y, bounds.Width, bounds.Height);
        let r = radius.min(w * 0.5).min(h * 0.5) * 2.0;
        let mut path = null_mut();
        if GdipCreatePath(FillModeAlternate, &mut path) != Ok {
            return;
        }
        GdipAddPathArc(path, x, y, r, r, 180.0, 90.0);
        GdipAddPathArc(path, x + w - r, y, r, r, 270.0, 90.0);
        GdipAddPathArc(path, x + w - r, y + h - r, r, r, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - r, r, r, 90.0, 90.0);
        GdipClosePathFigure(path);
        solid(color, |brush| {
            GdipFillPath(graphics, brush, path);
        });
        GdipDeletePath(path);
    }
}

unsafe fn oval(graphics: *mut GpGraphics, bounds: RectF, color: u32) {
    unsafe {
        solid(color, |brush| {
            GdipFillEllipse(
                graphics,
                brush,
                bounds.X,
                bounds.Y,
                bounds.Width,
                bounds.Height,
            );
        });
    }
}

unsafe fn solid(color: u32, draw: impl FnOnce(*mut GpBrush)) {
    let mut brush = null_mut();
    unsafe {
        if GdipCreateSolidFill(color, &mut brush) == Ok {
            draw(brush.cast());
            GdipDeleteBrush(brush.cast());
        }
    }
}

unsafe fn label(
    graphics: *mut GpGraphics,
    family: *mut GpFontFamily,
    text: &str,
    bounds: RectF,
    size: f32,
    color: u32,
) {
    unsafe {
        let mut font = null_mut();
        if GdipCreateFont(family, size, FontStyleRegular, UnitPixel, &mut font) == Ok {
            let mut format = null_mut();
            if GdipCreateStringFormat(StringFormatFlagsNoWrap, 0, &mut format) == Ok {
                GdipSetStringFormatTrimming(format, StringTrimmingEllipsisCharacter);
            }
            let text: Vec<u16> = text.encode_utf16().collect();
            solid(color, |brush| {
                GdipDrawString(
                    graphics,
                    text.as_ptr(),
                    text.len() as i32,
                    font,
                    &bounds,
                    format,
                    brush,
                );
            });
            if !format.is_null() {
                GdipDeleteStringFormat(format);
            }
            GdipDeleteFont(font);
        }
    }
}

unsafe fn speaker(graphics: *mut GpGraphics, x: f32, y: f32, muted: bool) {
    unsafe {
        let points = [
            (0.0, 4.0),
            (3.0, 4.0),
            (7.0, 1.0),
            (7.0, 11.0),
            (3.0, 8.0),
            (0.0, 8.0),
        ]
        .map(|(dx, dy)| PointF {
            X: x + dx,
            Y: y + dy,
        });
        solid(TEXT, |brush| {
            GdipFillPolygon(
                graphics,
                brush,
                points.as_ptr(),
                points.len() as i32,
                FillModeAlternate,
            );
        });
        let mut pen = null_mut();
        if GdipCreatePen1(TEXT, 1.1, UnitPixel, &mut pen) == Ok {
            if muted {
                GdipDrawLine(graphics, pen, x + 9.0, y + 4.0, x + 14.0, y + 8.0);
                GdipDrawLine(graphics, pen, x + 14.0, y + 4.0, x + 9.0, y + 8.0);
            } else {
                GdipDrawArc(graphics, pen, x + 6.0, y + 3.0, 7.0, 6.0, -57.0, 114.0);
            }
            GdipDeletePen(pen);
        }
    }
}
