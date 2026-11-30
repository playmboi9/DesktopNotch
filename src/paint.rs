use crate::typeface::{Style, Typeface};
use std::{
    cell::Cell,
    mem::size_of,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, SIZE},
    Graphics::{Gdi::*, GdiPlus::*},
    UI::WindowsAndMessaging::{
        CreateIconIndirect, HICON, ICONINFO, ULW_ALPHA, ULW_EX_NORESIZE, UPDATELAYEREDWINDOWINFO,
        UpdateLayeredWindowIndirect,
    },
};

pub const WIDTH: f32 = 580.0;
const HEIGHT: f32 = 174.0;
const HUB_HEIGHT: f32 = 165.0;
pub const TOP_OVERDRAW: i32 = 2;
const LEFT: f32 = 26.0;
const RIGHT: f32 = 268.0;
const LEFT_WIDTH: f32 = 228.0;
const RIGHT_WIDTH: f32 = 286.0;
const BODY_Y: f32 = 39.0;
const BODY_HEIGHT: f32 = 110.0;
pub const SHELF_CLEAR_X: f32 = 490.0;
pub const CONTROL_TRACK_X: f32 = 281.0;
pub const CONTROL_TRACK_WIDTH: f32 = 260.0;
pub const BRIGHTNESS_Y: f32 = 105.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Hub,
    Remote,
    Focus,
}

pub fn tab_at(x: f32, y: f32) -> Option<Tab> {
    if !(7.0..=31.0).contains(&y) {
        return None;
    }
    [Tab::Hub, Tab::Remote, Tab::Focus]
        .into_iter()
        .enumerate()
        .find_map(|(index, tab)| {
            ((LEFT + 3.0 + index as f32 * 59.0..=LEFT + 61.0 + index as f32 * 59.0).contains(&x))
                .then_some(tab)
        })
}

pub fn volume_track(tab: Tab, playback: f32) -> (f32, f32, f32) {
    match tab {
        Tab::Remote => (CONTROL_TRACK_X, CONTROL_TRACK_WIDTH, 71.0),
        _ => (56.0, 184.0, 93.0 + 41.0 * playback),
    }
}

pub fn media_at(x: f32, y: f32, playing: bool) -> Option<crate::media::Command> {
    use crate::media::Command::*;
    if playing && (84.0..=110.0).contains(&y) {
        [(111.0, Previous), (153.0, Toggle), (195.0, Next)]
            .into_iter()
            .find_map(|(center, action)| ((x - center).abs() <= 15.0).then_some(action))
    } else if !playing && (47.0..=74.0).contains(&y) && (212.0..=243.0).contains(&x) {
        Some(Toggle)
    } else {
        None
    }
}

fn toggle_rect(index: usize) -> RectF {
    rect(
        LEFT + (index % 2) as f32 * 117.0,
        BODY_Y + (index / 2) as f32 * 57.0,
        111.0,
        52.0,
    )
}
pub fn toggle_at(x: f32, y: f32) -> Option<usize> {
    (0..4).find(|&index| contains(toggle_rect(index), x, y))
}

fn preset_rect(index: usize) -> RectF {
    rect(36.0 + index as f32 * 52.0, 83.0, 46.0, 23.0)
}
pub fn preset_at(x: f32, y: f32) -> Option<usize> {
    (0..3).find(|&index| contains(preset_rect(index), x, y))
}

pub fn focus_action(x: f32, y: f32) -> Option<bool> {
    if contains(rect(36.0, 115.0, 106.0, 25.0), x, y) {
        Some(true)
    } else if contains(rect(149.0, 115.0, 91.0, 25.0), x, y) {
        Some(false)
    } else {
        None
    }
}

fn history_rect(index: usize) -> RectF {
    rect(
        RIGHT + 8.0,
        60.0 + index as f32 * 20.5,
        RIGHT_WIDTH - 16.0,
        18.0,
    )
}
pub fn history_at(x: f32, y: f32, count: usize) -> Option<usize> {
    (0..count).find(|&index| contains(history_rect(index), x, y))
}

fn contains(bounds: RectF, x: f32, y: f32) -> bool {
    (bounds.X..=bounds.X + bounds.Width).contains(&x)
        && (bounds.Y..=bounds.Y + bounds.Height).contains(&y)
}

const TEXT: u32 = 0xfff4f4f6;
const MUTED: u32 = 0xff8e929b;
const ACCENT: u32 = 0xffb9a7f7;
const PANEL: u32 = 0xff050507;
const EDGE: u32 = 0x14ffffff;
const TRACK: u32 = 0xff2b2832;

pub fn tray_icon() -> HICON {
    unsafe {
        let mut pixels = null_mut();
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = 32;
        info.bmiHeader.biHeight = -32;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let color = CreateDIBSection(
            null_mut(),
            &info,
            DIB_RGB_COLORS,
            &mut pixels,
            null_mut(),
            0,
        );
        if color.is_null() {
            return null_mut();
        }
        let mask_bits = [0u8; 128];
        let mask = CreateBitmap(32, 32, 1, 1, mask_bits.as_ptr().cast());
        let icon = if !mask.is_null() && !pixels.is_null() {
            let buffer = std::slice::from_raw_parts_mut(pixels.cast::<u32>(), 1024);
            buffer.fill(0);
            for y in 8..24 {
                let margin = match y {
                    8..=10 => 7,
                    21 => 7,
                    22 => 8,
                    23 => 10,
                    _ => 6,
                };
                for x in margin..32 - margin {
                    buffer[y * 32 + x] = 0xffa78bfa;
                }
            }
            for y in 13..20 {
                for x in 11..21 {
                    buffer[y * 32 + x] = 0xff211831;
                }
            }
            CreateIconIndirect(&ICONINFO {
                fIcon: 1,
                hbmMask: mask,
                hbmColor: color,
                ..Default::default()
            })
        } else {
            null_mut()
        };
        if !mask.is_null() {
            DeleteObject(mask);
        }
        DeleteObject(color);
        icon
    }
}

pub struct Tile<'a> {
    pub name: &'a str,
    pub preview: Option<&'a Image>,
    pub kind: &'a str,
    pub hovered: bool,
    pub copied: bool,
    pub drag_fade: f32,
}

pub struct RemoteView {
    pub awake: bool,
    pub dark: bool,
    pub mic: Option<bool>,
    pub icons: Option<bool>,
    pub brightness: Option<u8>,
    pub brightness_waiting: bool,
    pub cpu: Option<u8>,
    pub ram: Option<(f32, f32)>,
}

pub struct FocusView<'a> {
    pub timer: &'a str,
    pub preset: usize,
    pub running: bool,
    pub history: &'a [&'a str],
    pub copied: bool,
}

pub struct Scene<'a> {
    pub tab: Tab,
    pub remote: RemoteView,
    pub focus: FocusView<'a>,
    pub volume_feedback: Option<f32>,
    pub time: &'a str,
    pub date: &'a str,
    pub battery: Option<(u8, bool)>,
    pub audio: Option<(f32, bool)>,
    pub track: Option<&'a crate::media::Track>,
    pub cover: Option<&'a Image>,
    pub toast: Option<Option<&'a Image>>,
    pub tiles: &'a [Tile<'a>],
    pub receiving: bool,
    pub receiving_level: f32,
    pub motion: bool,
    pub copied: bool,
    pub opening: f32,
    pub idle_level: f32,
    pub playback_level: f32,
    pub phase: f32,
}

pub fn dimensions(opening: f32, idle: f32) -> (f32, f32) {
    let idle_width = 140.0 + 80.0 * idle;
    let idle_height = 28.0 + 4.0 * idle;

    (
        idle_width + (WIDTH - idle_width) * opening,
        idle_height + (HUB_HEIGHT - idle_height) * opening,
    )
}

fn tile_rect(index: usize) -> RectF {
    rect(
        275.0 + (index % 2) as f32 * 138.0,
        63.0 + (index / 2) as f32 * 26.0,
        132.0,
        23.0,
    )
}

pub fn tile_at(x: f32, y: f32, count: usize) -> Option<(usize, bool)> {
    (0..count).find_map(|index| {
        let bounds = tile_rect(index);
        contains(bounds, x, y).then_some((index, x >= bounds.X + bounds.Width - 22.0))
    })
}

pub struct Surface {
    dc: HDC,
    dib: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
    bitmap: *mut GpBitmap,
    scale: f32,
    size: SIZE,
    initialized_at: Cell<Option<(i32, i32)>>,
    typeface: Typeface,
}

impl Surface {
    pub unsafe fn new(scale: f32) -> Option<Self> {
        let typeface = unsafe { Typeface::new(scale)? };
        let (width, height) = (
            (WIDTH * scale).ceil() as i32,
            (HEIGHT * scale).ceil() as i32 + TOP_OVERDRAW,
        );
        let mut surface = Self {
            dc: unsafe { CreateCompatibleDC(null_mut()) },
            dib: null_mut(),
            previous: null_mut(),
            bits: null_mut(),
            bitmap: null_mut(),
            scale,
            size: SIZE {
                cx: width,
                cy: height,
            },
            initialized_at: Cell::new(None),
            typeface,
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
        let (width, height) = dimensions(scene.opening, scene.idle_level);
        let left = (WIDTH - width) * 0.5;
        let source = POINT::default();
        let moved = self.initialized_at.get() != Some((origin.x, origin.y));
        let position = if moved {
            &origin as *const POINT
        } else {
            null()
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

            notch(
                graphics,
                left,
                width,
                height + TOP_OVERDRAW as f32 / self.scale,
            );
            GdipTranslateWorldTransform(
                graphics,
                0.0,
                TOP_OVERDRAW as f32 / self.scale,
                MatrixOrderPrepend,
            );

            if scene.opening >= 0.96 {
                draw_card(graphics, &self.typeface, &scene);
            } else {
                draw_status(graphics, &self.typeface, &scene, left, width, height);
            }

            GdipDeleteGraphics(graphics);
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let info = UPDATELAYEREDWINDOWINFO {
                cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
                pptDst: position,
                psize: &self.size,
                hdcSrc: self.dc,
                pptSrc: &source,
                pblend: &blend,
                dwFlags: ULW_ALPHA | if moved { 0 } else { ULW_EX_NORESIZE },
                ..Default::default()
            };
            let updated = UpdateLayeredWindowIndirect(hwnd, &info) != 0;
            if updated && moved {
                self.initialized_at.set(Some((origin.x, origin.y)));
            }
            updated
        }
    }

    pub fn hit(&self, x: i32, y: i32) -> bool {
        if self.initialized_at.get().is_none()
            || !(0..self.size.cx).contains(&x)
            || !(0..self.size.cy).contains(&y)
        {
            return false;
        }
        let index = ((y as usize * self.size.cx as usize + x as usize) * 4) + 3;
        unsafe { *self.bits.add(index) != 0 }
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
    const EAR: f32 = 10.0;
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

unsafe fn draw_status(
    graphics: *mut GpGraphics,
    family: &Typeface,
    scene: &Scene<'_>,
    left: f32,
    width: f32,
    height: f32,
) {
    unsafe {
        let mid = height.min(32.0) * 0.5;
        if scene.idle_level > 0.78 {
            if let Some(image) = scene.toast {
                artwork(
                    graphics,
                    family,
                    image,
                    left + 24.0,
                    mid - 10.0,
                    20.0,
                    5.0,
                    "•",
                );
                label(
                    graphics,
                    family,
                    "Скриншот на полке",
                    rect(left + 52.0, mid - 8.0, width - 72.0, 20.0),
                    12.0,
                    TEXT,
                );
                return;
            }
            if let Some(volume) = scene.volume_feedback {
                speaker(graphics, left + 33.0, mid - 6.0, volume == 0.0);
                slider(graphics, left + 61.0, mid, width - 93.0, Some(volume));
                return;
            }
            if scene.focus.running {
                family.draw(
                    graphics,
                    scene.focus.timer,
                    rect(left, 0.0, width, 32.0),
                    Style {
                        centered: true,
                        semibold: true,
                        tabular: true,
                        ..Style::body(15.0, ACCENT)
                    },
                );
                return;
            }
            if scene.track.is_some_and(|track| track.playing) {
                artwork(
                    graphics,
                    family,
                    scene.cover,
                    left + 27.0,
                    mid - 10.0,
                    20.0,
                    5.0,
                    "♪",
                );
                for (i, baseline) in [5.0, 10.0, 7.0, 13.0, 8.0].into_iter().enumerate() {
                    let height = baseline + 2.7 * (scene.phase + i as f32 * 1.7).sin();
                    rounded(
                        graphics,
                        rect(
                            left + width - 59.0 + i as f32 * 5.0,
                            mid - height * 0.5,
                            2.0,
                            height,
                        ),
                        1.0,
                        ACCENT,
                    );
                }
                return;
            }
        }
        rounded(
            graphics,
            rect(WIDTH * 0.5 - 12.0, mid - 1.0, 24.0, 2.0),
            1.0,
            0xff25242c,
        );
    }
}

unsafe fn draw_card(graphics: *mut GpGraphics, font: &Typeface, scene: &Scene<'_>) {
    unsafe {
        rounded(graphics, rect(LEFT, 5.0, 181.0, 27.0), 9.0, 0xff14131b);
        for (index, (tab, name)) in [
            (Tab::Hub, "Хаб"),
            (Tab::Remote, "Пульт"),
            (Tab::Focus, "Фокус"),
        ]
        .into_iter()
        .enumerate()
        {
            let pill = rect(LEFT + 3.0 + index as f32 * 59.0, 8.0, 56.0, 21.0);
            if scene.tab == tab {
                rounded(graphics, pill, 7.0, 0xff302742);
            }
            font.draw(
                graphics,
                name,
                pill,
                Style {
                    centered: true,
                    semibold: true,
                    ..Style::body(13.0, if scene.tab == tab { TEXT } else { MUTED })
                },
            );
        }
        let summary = scene.battery.map_or_else(
            || format!("{}  ·  {}", scene.time, scene.date),
            |(level, _)| format!("{}  ·  {}  ·  {level}%", scene.time, scene.date),
        );
        font.draw(
            graphics,
            &summary,
            rect(411.0, 6.0, 144.0, 24.0),
            Style {
                tabular: true,
                centered: true,
                ..Style::body(12.0, MUTED)
            },
        );
        match scene.tab {
            Tab::Hub => {
                draw_hub(graphics, font, scene);
                draw_shelf(graphics, font, scene);
            }
            Tab::Remote => draw_remote(graphics, font, scene),
            Tab::Focus => draw_focus(graphics, font, &scene.focus),
        }
    }
}

unsafe fn draw_hub(graphics: *mut GpGraphics, font: &Typeface, scene: &Scene<'_>) {
    unsafe {
        let height = 38.0 + 41.0 * scene.playback_level;
        rounded(
            graphics,
            rect(LEFT, BODY_Y, LEFT_WIDTH, height),
            11.0,
            0xff15131c,
        );
        if let Some(track) = scene
            .track
            .filter(|track| track.playing && scene.playback_level > 0.85)
        {
            artwork(graphics, font, scene.cover, 36.0, 50.0, 43.0, 7.0, "♪");
            label(
                graphics,
                font,
                if track.title.is_empty() {
                    "Воспроизведение"
                } else {
                    &track.title
                },
                rect(88.0, 47.0, 155.0, 20.0),
                14.0,
                TEXT,
            );
            label(
                graphics,
                font,
                &track.artist,
                rect(88.0, 67.0, 155.0, 15.0),
                12.0,
                MUTED,
            );
            for (index, x) in [111.0, 153.0, 195.0].into_iter().enumerate() {
                transport(graphics, x, 98.0, index, true);
            }
        } else {
            label(
                graphics,
                font,
                scene.track.map_or("Сейчас ничего не играет", |track| {
                    track.title.as_str()
                }),
                rect(37.0, 44.0, 167.0, 28.0),
                12.0,
                MUTED,
            );
            if scene.track.is_some() {
                transport(graphics, 227.0, 58.0, 1, false);
            }
        }
        let (x, width, y) = volume_track(Tab::Hub, scene.playback_level);
        if let Some((value, muted)) = scene.audio {
            speaker(graphics, 33.0, y - 6.0, muted);
            slider(graphics, x, y, width, Some(if muted { 0.0 } else { value }));
        }
    }
}

unsafe fn draw_remote(graphics: *mut GpGraphics, font: &Typeface, scene: &Scene<'_>) {
    let remote = &scene.remote;
    let tiles = [
        (
            "Не спать",
            Some(remote.awake),
            if remote.awake {
                "Включено"
            } else {
                "Выключено"
            },
        ),
        (
            "Тема",
            Some(remote.dark),
            if remote.dark {
                "Тёмная"
            } else {
                "Светлая"
            },
        ),
        (
            "Микрофон",
            remote.mic.map(|muted| !muted),
            match remote.mic {
                Some(true) => "Выключен",
                Some(false) => "Включён",
                None => "Недоступен",
            },
        ),
        (
            "Иконки",
            remote.icons,
            match remote.icons {
                Some(true) => "Видны",
                Some(false) => "Скрыты",
                None => "Недоступны",
            },
        ),
    ];
    unsafe {
        for (index, (name, enabled, status)) in tiles.into_iter().enumerate() {
            let area = toggle_rect(index);
            let on = enabled == Some(true);
            rounded(
                graphics,
                area,
                10.0,
                if on { 0xff2c2340 } else { 0xff171620 },
            );
            font.draw(
                graphics,
                name,
                rect(area.X + 10.0, area.Y + 5.0, 87.0, 20.0),
                Style {
                    semibold: true,
                    ..Style::body(13.0, TEXT)
                },
            );
            label(
                graphics,
                font,
                status,
                rect(area.X + 10.0, area.Y + 26.0, 89.0, 17.0),
                12.0,
                if on { ACCENT } else { MUTED },
            );
            if enabled.is_some() {
                oval(
                    graphics,
                    rect(area.X + 96.0, area.Y + 14.0, 5.0, 5.0),
                    if on { ACCENT } else { 0xff565360 },
                );
            }
        }
        rounded(
            graphics,
            rect(RIGHT, BODY_Y, RIGHT_WIDTH, BODY_HEIGHT),
            11.0,
            0xff13121a,
        );
        let volume = scene
            .audio
            .map(|(value, muted)| if muted { 0.0 } else { value });
        let volume_text = volume.map(|value| format!("{}%", (value * 100.0).round() as u8));
        remote_slider(
            graphics,
            font,
            "Громкость",
            volume_text.as_deref().unwrap_or("—"),
            47.0,
            71.0,
            volume,
        );
        let brightness = remote.brightness.map(|percent| format!("{percent}%"));
        let value = if remote.brightness_waiting && brightness.is_none() {
            "…"
        } else {
            brightness.as_deref().unwrap_or("Недоступна")
        };
        remote_slider(
            graphics,
            font,
            "Яркость",
            value,
            81.0,
            BRIGHTNESS_Y,
            remote.brightness.map(|value| f32::from(value) / 100.0),
        );
        let cpu = remote
            .cpu
            .map_or_else(|| "—".into(), |cpu| format!("{cpu}%"));
        let memory = remote.ram.map_or_else(
            || "—".into(),
            |(used, total)| format!("{used:.1} / {total:.1} ГБ").replace('.', ","),
        );
        font.draw(
            graphics,
            &format!("CPU {cpu}   ·   ОЗУ {memory}"),
            rect(281.0, 118.0, 260.0, 24.0),
            Style {
                tabular: true,
                ..Style::body(12.0, MUTED)
            },
        );
    }
}

unsafe fn remote_slider(
    graphics: *mut GpGraphics,
    font: &Typeface,
    name: &str,
    value: &str,
    label_y: f32,
    y: f32,
    level: Option<f32>,
) {
    unsafe {
        label(
            graphics,
            font,
            name,
            rect(CONTROL_TRACK_X, label_y, 140.0, 17.0),
            12.0,
            TEXT,
        );
        font.draw(
            graphics,
            value,
            rect(466.0, label_y, 75.0, 17.0),
            Style {
                centered: true,
                tabular: true,
                ..Style::body(12.0, MUTED)
            },
        );
        slider(graphics, CONTROL_TRACK_X, y, CONTROL_TRACK_WIDTH, level);
    }
}

unsafe fn slider(graphics: *mut GpGraphics, x: f32, y: f32, width: f32, level: Option<f32>) {
    unsafe {
        rounded(graphics, rect(x, y - 1.5, width, 3.0), 1.5, TRACK);
        if let Some(level) = level {
            let fill = width * level;
            rounded(graphics, rect(x, y - 1.5, fill, 3.0), 1.5, ACCENT);
            oval(graphics, rect(x + fill - 3.5, y - 3.5, 7.0, 7.0), TEXT);
        }
    }
}

unsafe fn draw_focus(graphics: *mut GpGraphics, font: &Typeface, focus: &FocusView<'_>) {
    unsafe {
        rounded(
            graphics,
            rect(LEFT, BODY_Y, LEFT_WIDTH, BODY_HEIGHT),
            11.0,
            0xff15131c,
        );
        font.draw(
            graphics,
            focus.timer,
            rect(36.0, 43.0, 191.0, 37.0),
            Style {
                tabular: true,
                semibold: true,
                ..Style::body(29.0, TEXT)
            },
        );
        for (index, minutes) in crate::focus::PRESETS.into_iter().enumerate() {
            let selected = focus.preset == index;
            button(
                graphics,
                font,
                &format!("{minutes}м"),
                preset_rect(index),
                selected,
            );
        }
        button(
            graphics,
            font,
            if focus.running {
                "Пауза"
            } else {
                "Старт"
            },
            rect(36.0, 115.0, 106.0, 25.0),
            true,
        );
        button(
            graphics,
            font,
            "Сброс",
            rect(149.0, 115.0, 91.0, 25.0),
            false,
        );
        rounded(
            graphics,
            rect(RIGHT, BODY_Y, RIGHT_WIDTH, BODY_HEIGHT),
            11.0,
            0xff15131c,
        );
        font.draw(
            graphics,
            "История буфера",
            rect(278.0, 42.0, 149.0, 17.0),
            Style {
                semibold: true,
                ..Style::body(13.0, TEXT)
            },
        );
        if focus.copied {
            label(
                graphics,
                font,
                "Скопировано",
                rect(445.0, 42.0, 102.0, 17.0),
                12.0,
                ACCENT,
            );
        }
        if focus.history.is_empty() {
            label(
                graphics,
                font,
                "Здесь появится скопированный текст",
                rect(278.0, 88.0, 268.0, 24.0),
                12.0,
                MUTED,
            );
        }
        for (index, text) in focus.history.iter().enumerate() {
            let row = history_rect(index);
            rounded(graphics, row, 6.0, 0xff211f2b);
            label(
                graphics,
                font,
                text,
                rect(row.X + 8.0, row.Y, row.Width - 16.0, row.Height),
                12.0,
                TEXT,
            );
        }
    }
}

unsafe fn button(
    graphics: *mut GpGraphics,
    font: &Typeface,
    title: &str,
    area: RectF,
    accent: bool,
) {
    unsafe {
        rounded(
            graphics,
            area,
            7.0,
            if accent { 0xff35294d } else { 0xff22202c },
        );
        font.draw(
            graphics,
            title,
            area,
            Style {
                centered: true,
                semibold: true,
                ..Style::body(12.0, if accent { 0xffe9dfff } else { TEXT })
            },
        );
    }
}

unsafe fn artwork(
    graphics: *mut GpGraphics,
    family: &Typeface,
    image: Option<&Image>,
    x: f32,
    y: f32,
    size: f32,
    corner: f32,
    fallback: &str,
) {
    unsafe {
        let bounds = rect(x, y, size, size);
        let mut path = null_mut();
        if GdipCreatePath(FillModeAlternate, &mut path) != Ok {
            return;
        }
        round_path(path, bounds, corner);
        if let Some(image) = image {
            GdipSetClipPath(graphics, path, CombineModeReplace);
            GdipSetInterpolationMode(graphics, InterpolationModeHighQualityBicubic);
            GdipDrawImageRect(graphics, image.0.cast(), x, y, size, size);
            GdipResetClip(graphics);
        } else {
            solid(TRACK, |brush| {
                GdipFillPath(graphics, brush, path);
            });
            let glyph_size = if fallback.chars().count() > 1 {
                size * 0.35
            } else {
                size * 0.52
            };
            family.draw(
                graphics,
                fallback,
                bounds,
                Style {
                    centered: true,
                    semibold: true,
                    ..Style::body(glyph_size, ACCENT)
                },
            );
        }
        GdipDeletePath(path);
    }
}

unsafe fn draw_shelf(graphics: *mut GpGraphics, typeface: &Typeface, scene: &Scene<'_>) {
    let intensity = scene.receiving_level;
    unsafe {
        let zone = rect(RIGHT, BODY_Y, RIGHT_WIDTH, BODY_HEIGHT);
        rounded(graphics, zone, 11.0, 0xff14121c);
        if intensity > 0.0 {
            shelf_border(graphics, zone, intensity);
        }

        let empty = scene.tiles.is_empty() && !scene.receiving;
        let top = if empty { 84.0 } else { 43.0 };
        let lift = if scene.motion { 3.0 * intensity } else { 0.0 };
        let accent = if scene.receiving || scene.copied {
            ACCENT
        } else {
            MUTED
        };
        let caption = if scene.receiving {
            "Отпусти, чтобы положить на полку"
        } else if scene.copied {
            "Скопировано"
        } else {
            "Перетащи файл или скриншот"
        };
        drop_icon(graphics, 281.0, top + 4.0 - lift, accent);
        label(
            graphics,
            typeface,
            caption,
            rect(
                300.0,
                top,
                if scene.receiving { 246.0 } else { 188.0 },
                20.0,
            ),
            12.0,
            accent,
        );

        if !scene.tiles.is_empty() && !scene.receiving {
            label(
                graphics,
                typeface,
                "Очистить",
                rect(SHELF_CLEAR_X, 43.0, 58.0, 20.0),
                12.0,
                MUTED,
            );
        }
        for (index, tile) in scene.tiles.iter().enumerate() {
            let card = tile_rect(index);
            let (x, y) = (card.X, card.Y);
            rounded(
                graphics,
                card,
                10.0,
                if tile.hovered { 0xff262333 } else { 0xff1c1b25 },
            );
            artwork(
                graphics,
                typeface,
                tile.preview,
                x + 5.0,
                y + 3.0,
                17.0,
                5.0,
                tile.kind,
            );
            label(
                graphics,
                typeface,
                tile.name,
                rect(x + 27.0, y, 82.0, card.Height),
                12.0,
                TEXT,
            );
            if tile.hovered || tile.copied {
                let mut pen = null_mut();
                let color = if tile.copied { ACCENT } else { MUTED };
                if GdipCreatePen1(color, 1.4, UnitPixel, &mut pen) == Ok {
                    let center = x + card.Width - 11.0;
                    let middle = y + card.Height * 0.5;
                    if tile.hovered {
                        GdipDrawLine(
                            graphics,
                            pen,
                            center - 3.0,
                            middle - 3.0,
                            center + 3.0,
                            middle + 3.0,
                        );
                        GdipDrawLine(
                            graphics,
                            pen,
                            center - 3.0,
                            middle + 3.0,
                            center + 3.0,
                            middle - 3.0,
                        );
                    } else {
                        GdipDrawLine(
                            graphics,
                            pen,
                            center - 4.0,
                            middle,
                            center - 1.0,
                            middle + 3.0,
                        );
                        GdipDrawLine(
                            graphics,
                            pen,
                            center - 1.0,
                            middle + 3.0,
                            center + 5.0,
                            middle - 3.0,
                        );
                    }
                    GdipDeletePen(pen);
                }
            }
            if tile.drag_fade > 0.0 {
                // Composite the tile toward the shelf color without moving its hit target.
                let alpha = (116.0 * tile.drag_fade).round() as u32;
                rounded(graphics, card, 10.0, (alpha << 24) | 0x101017);
            }
        }
    }
}

unsafe fn shelf_border(graphics: *mut GpGraphics, bounds: RectF, intensity: f32) {
    unsafe {
        let mut path = null_mut();
        if GdipCreatePath(FillModeAlternate, &mut path) != Ok {
            return;
        }
        round_path(path, bounds, 12.0);
        for (alpha, thickness, dashed) in [(41.0, 5.0, false), (195.0, 1.0, true)] {
            let color = (((alpha * intensity).round() as u32) << 24) | 0xa78bfa;
            let mut pen = null_mut();
            if GdipCreatePen1(color, thickness, UnitPixel, &mut pen) == Ok {
                if dashed {
                    GdipSetPenDashStyle(pen, DashStyleDash);
                }
                GdipDrawPath(graphics, pen, path);
                GdipDeletePen(pen);
            }
        }
        GdipDeletePath(path);
    }
}

unsafe fn drop_icon(graphics: *mut GpGraphics, x: f32, y: f32, color: u32) {
    unsafe {
        let mut pen = null_mut();
        if GdipCreatePen1(color, 1.4, UnitPixel, &mut pen) == Ok {
            GdipDrawLine(graphics, pen, x + 6.0, y, x + 6.0, y + 7.0);
            GdipDrawLine(graphics, pen, x + 3.0, y + 4.0, x + 6.0, y + 7.0);
            GdipDrawLine(graphics, pen, x + 6.0, y + 7.0, x + 9.0, y + 4.0);
            let points =
                [(0.0, 7.0), (0.0, 12.0), (12.0, 12.0), (12.0, 7.0)].map(|(dx, dy)| PointF {
                    X: x + dx,
                    Y: y + dy,
                });
            GdipDrawLines(graphics, pen, points.as_ptr(), points.len() as i32);
            GdipDeletePen(pen);
        }
    }
}

unsafe fn transport(graphics: *mut GpGraphics, x: f32, y: f32, index: usize, playing: bool) {
    unsafe {
        rounded(graphics, rect(x - 13.0, y - 13.0, 26.0, 26.0), 7.0, TRACK);
        if index == 1 && playing {
            for dx in [-4.0, 2.0] {
                rounded(graphics, rect(x + dx, y - 5.0, 2.0, 10.0), 1.0, TEXT);
            }
            return;
        }
        let dir = if index == 0 { -1.0 } else { 1.0 };
        let points = [
            PointF {
                X: x - 3.0 * dir,
                Y: y - 5.0,
            },
            PointF {
                X: x + 4.0 * dir,
                Y: y,
            },
            PointF {
                X: x - 3.0 * dir,
                Y: y + 5.0,
            },
        ];
        solid(TEXT, |brush| {
            GdipFillPolygon(graphics, brush, points.as_ptr(), 3, FillModeAlternate);
        });
        if index != 1 {
            rounded(
                graphics,
                rect(x + 5.0 * dir - 0.75, y - 5.0, 1.5, 10.0),
                0.75,
                TEXT,
            );
        }
    }
}

pub struct Image(*mut GpBitmap);

impl Image {
    pub unsafe fn from_bytes(bytes: &[u8]) -> Option<Self> {
        use windows::{Win32::UI::Shell::SHCreateMemStream, core::Interface};
        unsafe {
            let stream = SHCreateMemStream(Some(bytes))?;
            let mut original = null_mut();
            if GdipCreateBitmapFromStream(stream.as_raw(), &mut original) != Ok {
                return None;
            }
            let source = Self(original);
            let (mut width, mut height) = (0, 0);
            if GdipGetImageWidth(source.0.cast(), &mut width) != Ok
                || GdipGetImageHeight(source.0.cast(), &mut height) != Ok
                || width == 0
                || height == 0
                || u64::from(width) * u64::from(height) > 40_000_000
            {
                return None;
            }
            let mut thumbnail = null_mut();
            if GdipCreateBitmapFromScan0(112, 112, 0, 0x000e200b, null_mut(), &mut thumbnail) != Ok
            {
                return None;
            }
            let image = Self(thumbnail);
            let mut graphics = null_mut();
            if GdipGetImageGraphicsContext(image.0.cast(), &mut graphics) != Ok {
                return None;
            }
            GdipSetInterpolationMode(graphics, InterpolationModeHighQualityBicubic);
            let side = width.min(height) as f32;
            let status = GdipDrawImageRectRect(
                graphics,
                source.0.cast(),
                0.0,
                0.0,
                112.0,
                112.0,
                (width as f32 - side) * 0.5,
                (height as f32 - side) * 0.5,
                side,
                side,
                UnitPixel,
                std::ptr::null(),
                0,
                null_mut(),
            );
            GdipDeleteGraphics(graphics);
            (status == Ok).then_some(image)
        }
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        unsafe {
            GdipDisposeImage(self.0.cast());
        }
    }
}

unsafe fn round_path(path: *mut GpPath, bounds: RectF, radius: f32) {
    let (x, y, w, h) = (bounds.X, bounds.Y, bounds.Width, bounds.Height);
    let r = radius.min(w * 0.5).min(h * 0.5) * 2.0;
    unsafe {
        GdipAddPathArc(path, x, y, r, r, 180.0, 90.0);
        GdipAddPathArc(path, x + w - r, y, r, r, 270.0, 90.0);
        GdipAddPathArc(path, x + w - r, y + h - r, r, r, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - r, r, r, 90.0, 90.0);
        GdipClosePathFigure(path);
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
    family: &Typeface,
    text: &str,
    bounds: RectF,
    size: f32,
    color: u32,
) {
    unsafe {
        family.draw(graphics, text, bounds, Style::body(size, color));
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
