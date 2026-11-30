use std::{
    cell::RefCell,
    ptr::{null, null_mut},
};
use windows::{
    Win32::{
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Imaging::*,
        },
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
    },
    core::{PCWSTR, w},
};
use windows_sys::Win32::Graphics::GdiPlus::*;

#[derive(Clone, Copy, PartialEq)]
pub struct Style {
    pub size: f32,
    pub color: u32,
    pub centered: bool,
    pub semibold: bool,
    pub tabular: bool,
}

impl Style {
    pub fn body(size: f32, color: u32) -> Self {
        Self {
            size,
            color,
            centered: false,
            semibold: false,
            tabular: false,
        }
    }
}

pub struct Typeface {
    dwrite: IDWriteFactory,
    d2d: ID2D1Factory,
    wic: IWICImagingFactory,
    family: PCWSTR,
    tabular: IDWriteTypography,
    scale: f32,
    cache: RefCell<Vec<TextBitmap>>,
}

struct TextBitmap {
    text: String,
    style: Style,
    size: (i32, i32),
    bitmap: *mut GpBitmap,
    _pixels: Vec<u8>,
}

impl Drop for TextBitmap {
    fn drop(&mut self) {
        unsafe {
            GdipDisposeImage(self.bitmap.cast());
        }
    }
}

impl Typeface {
    pub unsafe fn new(scale: f32) -> Option<Self> {
        unsafe {
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            let d2d = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?;
            let wic =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let mut systems = None;
            dwrite.GetSystemFontCollection(&mut systems, false).ok()?;
            let collection = systems?;
            let family = [
                w!("Segoe UI Variable"),
                w!("Segoe UI Variable Text"),
                w!("Inter"),
                w!("Segoe UI"),
            ]
            .into_iter()
            .find(|name| {
                let mut index = 0;
                let mut found = windows::core::BOOL(0);
                collection
                    .FindFamilyName(*name, &mut index, &mut found)
                    .is_ok()
                    && found.as_bool()
            })
            .unwrap_or(w!("Segoe UI"));
            let tabular = dwrite.CreateTypography().ok()?;
            tabular
                .AddFontFeature(DWRITE_FONT_FEATURE {
                    nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                    parameter: 1,
                })
                .ok()?;
            Some(Self {
                dwrite,
                d2d,
                wic,
                family,
                tabular,
                scale,
                cache: RefCell::new(Vec::new()),
            })
        }
    }

    pub unsafe fn draw(&self, graphics: *mut GpGraphics, text: &str, bounds: RectF, style: Style) {
        if text.is_empty() || bounds.Width <= 0.0 || bounds.Height <= 0.0 {
            return;
        }
        let size = (
            (bounds.Width * self.scale).ceil() as i32,
            (bounds.Height * self.scale).ceil() as i32,
        );
        let mut cache = self.cache.borrow_mut();
        let index = cache
            .iter()
            .position(|entry| entry.text == text && entry.style == style && entry.size == size);
        let entry = match index {
            Some(index) => &cache[index],
            None => {
                let Some(bitmap) = (unsafe { self.rasterize(text, style, size) }) else {
                    return;
                };
                if cache.len() >= 128 {
                    cache.drain(..32);
                }
                cache.push(bitmap);
                cache.last().unwrap()
            }
        };
        let x = (bounds.X * self.scale).round() / self.scale;
        let y = (bounds.Y * self.scale).round() / self.scale;
        unsafe {
            GdipSetInterpolationMode(graphics, InterpolationModeNearestNeighbor);
            GdipDrawImageRect(
                graphics,
                entry.bitmap.cast(),
                x,
                y,
                size.0 as f32 / self.scale,
                size.1 as f32 / self.scale,
            );
        }
    }

    unsafe fn rasterize(&self, text: &str, style: Style, size: (i32, i32)) -> Option<TextBitmap> {
        unsafe {
            let bitmap = self
                .wic
                .CreateBitmap(
                    size.0 as u32,
                    size.1 as u32,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapCacheOnLoad,
                )
                .ok()?;
            let dpi = self.scale * 96.0;
            let properties = D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi,
                dpiY: dpi,
                ..Default::default()
            };
            let target = self
                .d2d
                .CreateWicBitmapRenderTarget(&bitmap, &properties)
                .ok()?;
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let font = self
                .dwrite
                .CreateTextFormat(
                    self.family,
                    None,
                    if style.semibold {
                        DWRITE_FONT_WEIGHT_SEMI_BOLD
                    } else {
                        DWRITE_FONT_WEIGHT_NORMAL
                    },
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    style.size,
                    w!("ru-RU"),
                )
                .ok()?;
            font.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP).ok()?;
            font.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)
                .ok()?;
            if style.centered {
                font.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER).ok()?;
            }
            let ellipsis = self.dwrite.CreateEllipsisTrimmingSign(&font).ok()?;
            font.SetTrimming(
                &DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                },
                &ellipsis,
            )
            .ok()?;
            let wide = text.encode_utf16().collect::<Vec<_>>();
            let layout = self
                .dwrite
                .CreateTextLayout(
                    &wide,
                    &font,
                    size.0 as f32 / self.scale,
                    size.1 as f32 / self.scale,
                )
                .ok()?;
            if style.tabular {
                layout
                    .SetTypography(
                        &self.tabular,
                        DWRITE_TEXT_RANGE {
                            startPosition: 0,
                            length: wide.len() as u32,
                        },
                    )
                    .ok()?;
            }
            let component = |shift| ((style.color >> shift) & 255u32) as f32 / 255.0;
            let brush = target
                .CreateSolidColorBrush(
                    &D2D1_COLOR_F {
                        r: component(16),
                        g: component(8),
                        b: component(0),
                        a: component(24),
                    },
                    None,
                )
                .ok()?;
            target.BeginDraw();
            target.Clear(Some(&D2D1_COLOR_F::default()));
            target.DrawTextLayout(
                Default::default(),
                &layout,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
            target.EndDraw(None, None).ok()?;
            let mut pixels = vec![0; (size.0 * size.1 * 4) as usize];
            bitmap
                .CopyPixels(null(), size.0 as u32 * 4, &mut pixels)
                .ok()?;
            let mut handle = null_mut();
            if GdipCreateBitmapFromScan0(
                size.0,
                size.1,
                size.0 * 4,
                0x000e200b,
                pixels.as_mut_ptr(),
                &mut handle,
            ) == Ok
            {
                Some(TextBitmap {
                    text: text.into(),
                    style,
                    size,
                    bitmap: handle,
                    _pixels: pixels,
                })
            } else {
                None
            }
        }
    }
}
