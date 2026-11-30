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
    core::{IUnknown, Interface, w},
};
use windows_sys::Win32::Graphics::GdiPlus::*;

const INTER: &[u8] = include_bytes!("../assets/InterVariable.ttf");

#[derive(Clone, Copy, PartialEq)]
pub struct Style {
    pub size: f32,
    pub color: u32,
    pub centered: bool,
    pub weight: DWRITE_FONT_WEIGHT,
    pub tabular: bool,
    pub tracking_em: f32,
}

impl Style {
    pub fn body(size: f32, color: u32) -> Self {
        Self {
            size,
            color,
            centered: false,
            weight: DWRITE_FONT_WEIGHT_NORMAL,
            tabular: false,
            tracking_em: 0.0,
        }
    }

    pub fn medium(size: f32, color: u32) -> Self {
        Self {
            weight: DWRITE_FONT_WEIGHT_MEDIUM,
            ..Self::body(size, color)
        }
    }

    pub fn semibold(size: f32, color: u32) -> Self {
        Self {
            weight: DWRITE_FONT_WEIGHT_SEMI_BOLD,
            ..Self::body(size, color)
        }
    }

    pub fn heading(size: f32, color: u32) -> Self {
        Self {
            tracking_em: -0.01,
            ..Self::medium(size, color)
        }
    }
}

pub struct Typeface {
    dwrite: IDWriteFactory5,
    collection: IDWriteFontCollection2,
    _font_loader: FontLoader,
    rendering: IDWriteRenderingParams,
    d2d: ID2D1Factory,
    wic: IWICImagingFactory,
    tabular: IDWriteTypography,
    scale: f32,
    cache: RefCell<Vec<TextBitmap>>,
}

struct FontLoader {
    factory: IDWriteFactory5,
    loader: IDWriteInMemoryFontFileLoader,
}

impl Drop for FontLoader {
    fn drop(&mut self) {
        unsafe {
            let _ = self.factory.UnregisterFontFileLoader(&self.loader);
        }
    }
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
            let dwrite: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            let loader = dwrite.CreateInMemoryFontFileLoader().ok()?;
            dwrite.RegisterFontFileLoader(&loader).ok()?;
            let font_loader = FontLoader {
                factory: dwrite.clone(),
                loader,
            };
            let file = font_loader
                .loader
                .CreateInMemoryFontFileReference(
                    &dwrite,
                    INTER.as_ptr().cast(),
                    INTER.len() as u32,
                    None::<&IUnknown>,
                )
                .ok()?;
            let builder = dwrite.CreateFontSetBuilder().ok()?;
            builder.AddFontFile(&file).ok()?;
            let set = builder.CreateFontSet().ok()?;
            let collection = dwrite
                .cast::<IDWriteFactory6>()
                .ok()?
                .CreateFontCollectionFromFontSet(&set, DWRITE_FONT_FAMILY_MODEL_TYPOGRAPHIC)
                .ok()?;
            let rendering = dwrite
                .cast::<IDWriteFactory>()
                .ok()?
                .CreateCustomRenderingParams(
                    2.2,
                    0.0,
                    0.0,
                    DWRITE_PIXEL_GEOMETRY_FLAT,
                    DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
                )
                .ok()?;
            let d2d = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?;
            let wic =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let tabular = dwrite.CreateTypography().ok()?;
            tabular
                .AddFontFeature(DWRITE_FONT_FEATURE {
                    nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                    parameter: 1,
                })
                .ok()?;
            Some(Self {
                dwrite,
                collection,
                _font_loader: font_loader,
                rendering,
                d2d,
                wic,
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
        let width = size.0 as f32 / self.scale;
        let height = size.1 as f32 / self.scale;
        let mut origin = PointF {
            X: bounds.X,
            Y: bounds.Y,
        };
        let mut corners = [
            origin,
            PointF {
                X: origin.X + width,
                Y: origin.Y + height,
            },
        ];
        unsafe {
            let mut interpolation = InterpolationModeHighQualityBilinear;
            if GdipTransformPoints(
                graphics,
                CoordinateSpaceDevice,
                CoordinateSpaceWorld,
                corners.as_mut_ptr(),
                2,
            ) == Ok
                && (corners[1].X - corners[0].X - size.0 as f32).abs() < 0.01
                && (corners[1].Y - corners[0].Y - size.1 as f32).abs() < 0.01
            {
                // Align the cached image as a whole. DirectWrite's glyph positions stay subpixel.
                let mut aligned = PointF {
                    X: corners[0].X.round(),
                    Y: corners[0].Y.round(),
                };
                if GdipTransformPoints(
                    graphics,
                    CoordinateSpaceWorld,
                    CoordinateSpaceDevice,
                    &mut aligned,
                    1,
                ) == Ok
                {
                    origin = aligned;
                    interpolation = InterpolationModeNearestNeighbor;
                }
            }
            let mut state = 0;
            if GdipSaveGraphics(graphics, &mut state) != Ok {
                return;
            }
            GdipSetPixelOffsetMode(graphics, PixelOffsetModeHalf);
            GdipSetInterpolationMode(graphics, interpolation);
            GdipDrawImageRectRect(
                graphics,
                entry.bitmap.cast(),
                origin.X,
                origin.Y,
                width,
                height,
                0.0,
                0.0,
                size.0 as f32,
                size.1 as f32,
                UnitPixel,
                null(),
                0,
                null_mut(),
            );
            GdipRestoreGraphics(graphics, state);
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
            // Cache neutral coverage for text composited into the layered window.
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            target.SetTextRenderingParams(&self.rendering);
            let font = self
                .dwrite
                .CreateTextFormat(
                    w!("Inter Variable"),
                    &self.collection,
                    style.weight,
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
            let text_range = DWRITE_TEXT_RANGE {
                startPosition: 0,
                length: wide.len() as u32,
            };
            // CreateTextLayout uses DWRITE_MEASURING_MODE_NATURAL.
            let layout = self
                .dwrite
                .CreateTextLayout(
                    &wide,
                    &font,
                    size.0 as f32 / self.scale,
                    size.1 as f32 / self.scale,
                )
                .ok()?;
            let spacing = layout.cast::<IDWriteTextLayout1>().ok()?;
            spacing.SetPairKerning(true, text_range).ok()?;
            if style.tracking_em != 0.0 {
                spacing
                    .SetCharacterSpacing(0.0, style.tracking_em * style.size, 0.0, text_range)
                    .ok()?;
            }
            if style.tabular {
                layout.SetTypography(&self.tabular, text_range).ok()?;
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
                D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_NO_SNAP,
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
