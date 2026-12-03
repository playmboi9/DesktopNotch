use crate::{
    mascot::Eyes,
    typeface::{Style, Typeface},
};
use std::{
    cell::Cell,
    hash::{DefaultHasher, Hasher},
    mem::size_of,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT, SIZE},
    Graphics::{Gdi::*, GdiPlus::*},
    UI::WindowsAndMessaging::{
        ULW_ALPHA, ULW_EX_NORESIZE, UPDATELAYEREDWINDOWINFO, UpdateLayeredWindowIndirect,
    },
};

mod drag_preview;
pub use drag_preview::DragPreview;

pub const WIDTH: f32 = 580.0;
pub const OUTPUT_ROWS: usize = 6;
pub const OUTPUT_ROW_HEIGHT: f32 = 26.0;
const OUTPUT_LIST_Y: f32 = 159.0;
const SHELF_ROW_HEIGHT: f32 = 82.0;
const HEIGHT: f32 = 174.0 + 2.0 * SHELF_ROW_HEIGHT;
pub const OPEN_HEIGHT: f32 = 165.0;
pub const TOP_OVERDRAW: i32 = 2;
const LEFT: f32 = 28.0;
// GDI+ PixelFormat32bppPARGB matches the premultiplied DIB expected by User32.
const PARGB: i32 = 0x000e200b;
const RIGHT: f32 = 320.0;
const RULE_X: f32 = RIGHT - 12.0;
pub const CONTROL_TRACK_X: f32 = RIGHT;
pub const CONTROL_TRACK_WIDTH: f32 = 228.0;
pub const BRIGHTNESS_Y: f32 = 106.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Media,
    Shelf,
    Remote,
    Focus,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    Autostart,
    Mascot,
    Tongue,
    Center,
    Exit,
    Update,
}

const SETTING_TOGGLES: [(Setting, &str); 3] = [
    (Setting::Autostart, "Запускать с Windows"),
    (Setting::Mascot, "Живые эмоции"),
    (Setting::Tongue, "Прятать в язычок"),
];

const GEAR: RectF = RectF {
    X: 541.0,
    Y: 6.0,
    Width: 26.0,
    Height: 24.0,
};
const CENTER_SETTING: RectF = RectF {
    X: RIGHT,
    Y: 61.0,
    Width: 180.0,
    Height: 28.0,
};
const EXIT_SETTING: RectF = RectF {
    X: RIGHT,
    Y: 91.0,
    Width: 180.0,
    Height: 28.0,
};
const UPDATE_SETTING: RectF = RectF {
    X: RIGHT,
    Y: 121.0,
    Width: 228.0,
    Height: 25.0,
};

fn setting_row(index: usize) -> RectF {
    rect(LEFT, 62.0 + index as f32 * 27.0, 268.0, 25.0)
}

pub fn gear_at(x: f32, y: f32) -> bool {
    contains(GEAR, x, y)
}

pub fn setting_at(x: f32, y: f32) -> Option<Setting> {
    if contains(CENTER_SETTING, x, y) {
        return Some(Setting::Center);
    }
    if contains(EXIT_SETTING, x, y) {
        return Some(Setting::Exit);
    }
    if contains(UPDATE_SETTING, x, y) {
        return Some(Setting::Update);
    }
    SETTING_TOGGLES
        .into_iter()
        .enumerate()
        .find_map(|(index, (setting, _))| contains(setting_row(index), x, y).then_some(setting))
}

const TABS: [(Tab, &str); 4] = [
    (Tab::Media, "Медиа"),
    (Tab::Shelf, "Полка"),
    (Tab::Remote, "Пульт"),
    (Tab::Focus, "Фокус"),
];

impl Tab {
    pub fn slot(self) -> f32 {
        self as u8 as f32
    }
}

fn tab_rect(slot: f32) -> RectF {
    rect(LEFT + 3.0 + slot * 70.0, 7.0, 68.0, 24.0)
}

pub fn tab_at(x: f32, y: f32) -> Option<Tab> {
    TABS.into_iter()
        .find_map(|(tab, _)| contains(tab_rect(tab.slot()), x, y).then_some(tab))
}

pub fn volume_track(tab: Tab) -> (f32, f32, f32) {
    match tab {
        Tab::Remote => (CONTROL_TRACK_X, CONTROL_TRACK_WIDTH, 71.0),
        _ => (354.0, 194.0, 86.0),
    }
}

fn transport_rect(index: usize) -> RectF {
    rect(94.0 + index as f32 * 34.0, 96.0, 30.0, 26.0)
}

pub fn media_at(x: f32, y: f32) -> Option<crate::media::Command> {
    use crate::media::Command::*;
    [Previous, Toggle, Next]
        .into_iter()
        .enumerate()
        .find_map(|(index, action)| contains(transport_rect(index), x, y).then_some(action))
}

const MUTE_RECT: RectF = RectF {
    X: RIGHT,
    Y: 73.0,
    Width: 27.0,
    Height: 26.0,
};
const OUTPUT_RECT: RectF = RectF {
    X: RIGHT,
    Y: 105.0,
    Width: 228.0,
    Height: 27.0,
};
const CLEAR_RECT: RectF = RectF {
    X: 222.0,
    Y: 45.0,
    Width: 74.0,
    Height: 18.0,
};
const SHELF_MORE: RectF = RectF {
    X: 145.0,
    Y: 43.0,
    Width: 74.0,
    Height: 20.0,
};
const HISTORY_TOGGLE: RectF = RectF {
    X: RIGHT,
    Y: 43.0,
    Width: 140.0,
    Height: 20.0,
};
const HISTORY_CLEAR: RectF = RectF {
    X: 465.0,
    Y: 43.0,
    Width: 83.0,
    Height: 20.0,
};

pub enum ShelfAction {
    ClearFiles,
    ToggleMore,
    ToggleHistory,
    ClearHistory,
    Previous,
    Next,
}

#[derive(Clone, Copy)]
pub struct ShelfLayout {
    pub history_open: bool,
    pub expanded: bool,
    count: usize,
    rows: usize,
    page: usize,
}

impl ShelfLayout {
    pub fn new(
        history_open: bool,
        expanded: bool,
        count: usize,
        page: usize,
        available_height: f32,
    ) -> Self {
        let mut layout = Self {
            history_open,
            expanded,
            count,
            rows: 1,
            page: 0,
        };
        if expanded {
            let extra_rows = ((available_height - OPEN_HEIGHT) / SHELF_ROW_HEIGHT)
                .floor()
                .clamp(0.0, 2.0) as usize;
            layout.rows = count.div_ceil(layout.columns()).clamp(1, 1 + extra_rows);
            layout.page = page.min(layout.pages() - 1);
        }
        layout
    }

    fn columns(self) -> usize {
        if self.history_open { 2 } else { 3 }
    }
    fn capacity(self) -> usize {
        self.columns() * self.rows
    }
    fn pages(self) -> usize {
        self.count.div_ceil(self.capacity()).max(1)
    }
    pub fn page(self) -> usize {
        self.page
    }
    pub fn extra_height(self) -> f32 {
        (self.rows - 1) as f32 * SHELF_ROW_HEIGHT
    }
    pub fn range(self) -> std::ops::Range<usize> {
        let start = self.page * self.capacity();
        start..(start + self.capacity()).min(self.count)
    }
    fn tile(self, index: usize) -> RectF {
        let columns = self.columns();
        let width = if self.history_open { 130.0 } else { 168.0 };
        rect(
            LEFT + (index % columns) as f32 * (width + 8.0),
            65.0 + (index / columns) as f32 * SHELF_ROW_HEIGHT,
            width,
            76.0,
        )
    }
    pub fn tile_preview(self, slot: usize) -> RectF {
        let card = self.tile(slot);
        rect(card.X + 5.0, card.Y + 4.0, card.Width - 10.0, 50.0)
    }
    fn remove(self, index: usize) -> RectF {
        let tile = self.tile(index);
        rect(tile.X + tile.Width - 26.0, tile.Y + 55.0, 24.0, 20.0)
    }
    fn page_button(self, next: bool) -> RectF {
        rect(
            if next { 156.0 } else { 28.0 },
            143.0 + self.extra_height(),
            75.0,
            17.0,
        )
    }
    pub fn action_at(self, x: f32, y: f32) -> Option<ShelfAction> {
        [
            (HISTORY_TOGGLE, true, ShelfAction::ToggleHistory),
            (HISTORY_CLEAR, self.history_open, ShelfAction::ClearHistory),
            (CLEAR_RECT, self.count > 0, ShelfAction::ClearFiles),
            (
                SHELF_MORE,
                self.count > self.columns() || self.expanded,
                ShelfAction::ToggleMore,
            ),
            (
                self.page_button(false),
                self.expanded && self.page > 0,
                ShelfAction::Previous,
            ),
            (
                self.page_button(true),
                self.expanded && self.page + 1 < self.pages(),
                ShelfAction::Next,
            ),
        ]
        .into_iter()
        .find_map(|(bounds, enabled, action)| (enabled && contains(bounds, x, y)).then_some(action))
    }
    pub fn tile_at(self, x: f32, y: f32) -> Option<(usize, bool)> {
        self.range().enumerate().find_map(|(slot, index)| {
            contains(self.tile(slot), x, y).then_some((index, contains(self.remove(slot), x, y)))
        })
    }
}

pub fn mute_at(x: f32, y: f32) -> bool {
    contains(MUTE_RECT, x, y)
}

pub fn output_at(x: f32, y: f32) -> bool {
    contains(OUTPUT_RECT, x, y)
}

fn output_row(index: usize) -> RectF {
    rect(
        LEFT,
        OUTPUT_LIST_Y + index as f32 * OUTPUT_ROW_HEIGHT,
        520.0,
        OUTPUT_ROW_HEIGHT,
    )
}

pub fn output_row_at(x: f32, y: f32, rows: usize) -> Option<usize> {
    (0..rows).find(|&index| contains(output_row(index), x, y))
}

fn toggle_rect(index: usize) -> RectF {
    rect(
        LEFT + (index % 2) as f32 * 136.0,
        49.0 + (index / 2) as f32 * 45.0,
        132.0,
        37.0,
    )
}
pub fn toggle_at(x: f32, y: f32) -> Option<usize> {
    (0..4).find(|&index| contains(toggle_rect(index), x, y))
}

fn preset_rect(index: usize) -> RectF {
    rect(RIGHT + index as f32 * 53.0, 52.0, 43.0, 25.0)
}
pub fn preset_at(x: f32, y: f32) -> Option<usize> {
    (0..3).find(|&index| contains(preset_rect(index), x, y))
}

const START_RECT: RectF = RectF {
    X: RIGHT,
    Y: 93.0,
    Width: 119.0,
    Height: 29.0,
};
const RESET_RECT: RectF = RectF {
    X: 456.0,
    Y: 93.0,
    Width: 79.0,
    Height: 29.0,
};

pub fn focus_action(x: f32, y: f32) -> Option<bool> {
    if contains(START_RECT, x, y) {
        Some(true)
    } else if contains(RESET_RECT, x, y) {
        Some(false)
    } else {
        None
    }
}

fn history_rect(index: usize) -> RectF {
    rect(RIGHT, 65.0 + index as f32 * 20.0, 228.0, 18.0)
}
pub fn history_at(x: f32, y: f32, count: usize) -> Option<usize> {
    (0..count).find(|&index| contains(history_rect(index), x, y))
}

fn contains(bounds: RectF, x: f32, y: f32) -> bool {
    (bounds.X..=bounds.X + bounds.Width).contains(&x)
        && (bounds.Y..=bounds.Y + bounds.Height).contains(&y)
}

fn hovered(scene: &Scene<'_>, area: RectF) -> bool {
    scene.pointer.is_some_and(|(x, y)| contains(area, x, y))
}

const TEXT: u32 = 0xffffffff;
const MUTED: u32 = 0xff71717a;
const INACTIVE_TAB: u32 = 0xff63636b;
const PANEL: u32 = 0xff000000;
const BUTTON: u32 = 0xff18181b;
const HOVER: u32 = 0xff27272a;
const SEPARATOR: u32 = 0x14ffffff;
const ACTIVE_DOT: u32 = 0xffff784f;
const MIC_MUTED_DOT: u32 = 0xffdc2626;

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
    pub remaining_fraction: f32,
}

pub struct Scene<'a> {
    pub tab: Tab,
    pub remote: RemoteView,
    pub focus: FocusView<'a>,
    pub settings: crate::config::Config,
    pub settings_error: Option<&'static str>,
    pub update_button: Option<&'a str>,
    pub update_message: &'static str,
    pub history: &'a [&'a str],
    pub history_copied: bool,
    pub shelf: ShelfLayout,
    pub pointer: Option<(f32, f32)>,
    pub volume_feedback: Option<f32>,
    pub time: &'a str,
    pub date: &'a str,
    pub battery: Option<(u8, bool)>,
    pub audio: Option<(f32, bool)>,
    pub output: &'a crate::audio::Output,
    pub output_error: bool,
    pub output_offset: usize,
    pub output_rows: usize,
    pub track: Option<&'a crate::media::Track>,
    pub cover: Option<&'a Image>,
    pub toast: Option<Option<&'a Image>>,
    pub tiles: &'a [Tile<'a>],
    pub receiving: bool,
    pub receiving_copy: bool,
    pub shelf_notice: Option<&'static str>,
    pub receiving_level: f32,
    pub copied: bool,
    pub opening: f32,
    pub idle_level: f32,
    pub phase: f32,
    pub notch: Notch,
    pub anchors: [f32; 3],
    pub guides: f32,
    pub eyes: Option<Eyes>,
}

#[derive(Clone, Copy)]
pub struct Notch {
    pub center: f32,
    pub stretch: f32,
    pub thin: f32,
    pub scale: f32,
    pub extra_height: f32,
}

impl Notch {
    pub fn dimensions(self, opening: f32, idle: f32) -> (f32, f32) {
        let idle_width = 140.0 + 80.0 * idle;
        let idle_height = 28.0 + 4.0 * idle;
        let width = idle_width + (WIDTH - idle_width) * opening;
        let height = idle_height + (OPEN_HEIGHT + self.extra_height - idle_height) * opening;
        (
            width + (110.0 - width) * self.thin,
            height + (4.5 / self.scale - height) * self.thin,
        )
    }

    pub fn local_x(self, x: f32) -> f32 {
        (x - self.center) / self.stretch + WIDTH * 0.5
    }
}

struct LayerPixels {
    dc: HDC,
    dib: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
    bitmap: *mut GpBitmap,
    size: SIZE,
}

impl LayerPixels {
    unsafe fn new(width: i32, height: i32) -> Option<Self> {
        let mut pixels = Self {
            dc: unsafe { CreateCompatibleDC(null_mut()) },
            dib: null_mut(),
            previous: null_mut(),
            bits: null_mut(),
            bitmap: null_mut(),
            size: SIZE {
                cx: width,
                cy: height,
            },
        };
        if pixels.dc.is_null() {
            return None;
        }
        let mut info = BITMAPINFO::default();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = null_mut();
        pixels.dib =
            unsafe { CreateDIBSection(pixels.dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0) };
        if pixels.dib.is_null() || bits.is_null() {
            return None;
        }
        pixels.bits = bits.cast();
        pixels.previous = unsafe { SelectObject(pixels.dc, pixels.dib) };
        if pixels.previous.is_null() {
            return None;
        }
        if unsafe {
            GdipCreateBitmapFromScan0(
                width,
                height,
                width * 4,
                PARGB,
                pixels.bits,
                &mut pixels.bitmap,
            )
        } != Ok
        {
            return None;
        }
        Some(pixels)
    }
}

pub struct Surface {
    pixels: LayerPixels,
    scale: f32,
    initialized_at: Cell<Option<(i32, i32)>>,
    previous_damage: Cell<Option<RECT>>,
    typeface: Typeface,
}

impl Surface {
    pub unsafe fn new(scale: f32, width: i32) -> Option<Self> {
        let height = (HEIGHT * scale).ceil() as i32 + TOP_OVERDRAW;
        Some(Self {
            pixels: unsafe { LayerPixels::new(width, height)? },
            scale,
            initialized_at: Cell::new(None),
            previous_damage: Cell::new(None),
            typeface: unsafe { Typeface::new(scale)? },
        })
    }

    pub unsafe fn draw(&self, hwnd: HWND, origin: POINT, scene: Scene<'_>) -> bool {
        let (width, height) = scene.notch.dimensions(scene.opening, scene.idle_level);
        let left = (WIDTH - width) * 0.5;
        let half = width * scene.notch.stretch * 0.5;
        let mut damage = RECT {
            left: ((scene.notch.center - half) * self.scale).floor() as i32 - 2,
            right: ((scene.notch.center + half) * self.scale).ceil() as i32 + 2,
            top: 0,
            bottom: (height * self.scale).ceil() as i32 + TOP_OVERDRAW + 2,
        };
        if scene.guides > 0.0 {
            damage.left = damage
                .left
                .min(((scene.anchors[0] - 6.0) * self.scale).floor() as i32);
            damage.right = damage
                .right
                .max(((scene.anchors[2] + 6.0) * self.scale).ceil() as i32);
            damage.bottom = damage
                .bottom
                .max((15.0 * self.scale).ceil() as i32 + TOP_OVERDRAW);
        }
        damage.left = damage.left.max(0);
        damage.right = damage.right.min(self.pixels.size.cx);
        damage.bottom = damage.bottom.min(self.pixels.size.cy);
        // Include the previous silhouette so its old pixels become transparent in DWM.
        let dirty = if let Some(previous) = self.previous_damage.get() {
            RECT {
                left: previous.left.min(damage.left),
                right: previous.right.max(damage.right),
                top: 0,
                bottom: previous.bottom.max(damage.bottom),
            }
        } else {
            damage
        };
        let source = POINT::default();
        let moved = self.initialized_at.get() != Some((origin.x, origin.y));
        let position = if moved {
            &origin as *const POINT
        } else {
            null()
        };
        unsafe {
            let mut graphics = null_mut();
            if GdipGetImageGraphicsContext(self.pixels.bitmap.cast(), &mut graphics) != Ok {
                return false;
            }
            GdipSetPageUnit(graphics, UnitPixel);
            if moved {
                GdipGraphicsClear(graphics, 0);
            } else {
                // Erase only the region uploaded to the layered window, even on wide monitors.
                GdipSetCompositingMode(graphics, CompositingModeSourceCopy);
                solid(0, |brush| {
                    GdipFillRectangleI(
                        graphics,
                        brush,
                        dirty.left,
                        dirty.top,
                        dirty.right - dirty.left,
                        dirty.bottom - dirty.top,
                    );
                });
                GdipSetCompositingMode(graphics, CompositingModeSourceOver);
            }
            GdipScaleWorldTransform(graphics, self.scale, self.scale, MatrixOrderAppend);
            GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
            let mut transform = 0;
            GdipSaveGraphics(graphics, &mut transform);
            GdipTranslateWorldTransform(
                graphics,
                scene.notch.center - WIDTH * scene.notch.stretch * 0.5,
                0.0,
                MatrixOrderPrepend,
            );
            GdipScaleWorldTransform(graphics, scene.notch.stretch, 1.0, MatrixOrderPrepend);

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

            if scene.notch.thin >= 0.8 {
                // Keep the tongue discernible over an equally dark window.
                let pixel = 1.0 / self.scale;
                rounded(
                    graphics,
                    rect(WIDTH * 0.5 - 13.0, 2.0 * pixel, 26.0, pixel),
                    pixel * 0.5,
                    0xff383838,
                );
            } else if scene.notch.thin < 0.45 && height >= 23.0 {
                GdipSetClipRect(graphics, left, 0.0, width, height, CombineModeReplace);
                if scene.opening >= 0.96 && scene.notch.thin == 0.0 {
                    draw_card(graphics, &self.typeface, &scene);
                } else {
                    draw_status(graphics, &self.typeface, &scene, left, width, height);
                }
                if let Some(eyes) = scene.eyes {
                    draw_eyes(
                        graphics,
                        eyes,
                        scene.opening,
                        scene.idle_level,
                        scene.notch.thin,
                    );
                }
            }
            GdipRestoreGraphics(graphics, transform);
            if scene.guides > 0.0 {
                let alpha = (scene.guides * 175.0).round() as u32;
                let y = TOP_OVERDRAW as f32 / self.scale + 7.0;
                for x in scene.anchors {
                    solid((alpha / 4) << 24 | (TEXT & 0x00ffffff), |brush| {
                        GdipFillEllipse(graphics, brush, x - 5.0, y - 5.0, 10.0, 10.0);
                    });
                    solid(alpha << 24 | (TEXT & 0x00ffffff), |brush| {
                        GdipFillEllipse(graphics, brush, x - 2.5, y - 2.5, 5.0, 5.0);
                    });
                }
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
                psize: &self.pixels.size,
                hdcSrc: self.pixels.dc,
                pptSrc: &source,
                pblend: &blend,
                dwFlags: ULW_ALPHA | if moved { 0 } else { ULW_EX_NORESIZE },
                prcDirty: if moved { null() } else { &dirty },
                ..Default::default()
            };
            let updated = UpdateLayeredWindowIndirect(hwnd, &info) != 0;
            if updated && moved {
                self.initialized_at.set(Some((origin.x, origin.y)));
            }
            if updated {
                self.previous_damage.set(Some(damage));
            } else {
                self.initialized_at.set(None);
                self.previous_damage.set(None);
            }
            updated
        }
    }

    pub fn hit(&self, x: i32, y: i32) -> bool {
        if self.initialized_at.get().is_none()
            || !(0..self.pixels.size.cx).contains(&x)
            || !(0..self.pixels.size.cy).contains(&y)
        {
            return false;
        }
        let index = ((y as usize * self.pixels.size.cx as usize + x as usize) * 4) + 3;
        unsafe { *self.pixels.bits.add(index) != 0 }
    }
}

impl Drop for LayerPixels {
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
    let ear = (bottom * 0.35).min(10.0);
    let radius = (bottom - ear).min(18.0);
    let side = left + ear;
    let right = left + width - ear;
    let turn = bottom - radius;
    let diameter = 2.0 * radius;
    let mut path = null_mut();
    unsafe {
        if GdipCreatePath(FillModeAlternate, &mut path) != Ok {
            return;
        }
        // Mirrored cubic paths form the concave ears at the screen edge.
        GdipAddPathBezier(
            path,
            left,
            0.0,
            left + 0.8 * ear,
            0.0,
            side,
            0.6 * ear,
            side,
            ear,
        );
        GdipAddPathLine(path, side, ear, side, turn);
        GdipAddPathArc(
            path,
            side,
            bottom - diameter,
            diameter,
            diameter,
            180.0,
            -90.0,
        );
        GdipAddPathLine(path, side + radius, bottom, right - radius, bottom);
        GdipAddPathArc(
            path,
            right - diameter,
            bottom - diameter,
            diameter,
            diameter,
            90.0,
            -90.0,
        );
        GdipAddPathLine(path, right, turn, right, ear);
        GdipAddPathBezier(
            path,
            right,
            ear,
            right,
            0.6 * ear,
            right + 0.5 * ear,
            0.0,
            left + width,
            0.0,
        );
        GdipClosePathFigure(path);
        solid(PANEL, |brush| {
            GdipFillPath(graphics, brush, path);
        });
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
        let reserve = if scene.eyes.is_some() { 41.0 } else { 0.0 };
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
                    if scene.eyes.is_some() {
                        "Скриншот"
                    } else {
                        "Скриншот на полке"
                    },
                    rect(left + 52.0, mid - 8.0, width - 72.0 - reserve, 20.0),
                    12.0,
                    TEXT,
                );
                return;
            }
            if let Some(volume) = scene.volume_feedback {
                speaker(graphics, left + 33.0, mid - 6.0, volume == 0.0);
                slider(
                    graphics,
                    left + 61.0,
                    mid,
                    width - 93.0 - reserve,
                    Some(volume),
                );
                return;
            }
            if scene.focus.running {
                oval(
                    graphics,
                    rect(left + (width - reserve) * 0.5 - 32.0, mid - 2.0, 4.0, 4.0),
                    ACTIVE_DOT,
                );
                family.draw(
                    graphics,
                    scene.focus.timer,
                    rect(left, 0.0, width - reserve, 32.0),
                    Style {
                        centered: true,
                        tabular: true,
                        ..Style::semibold(15.0, TEXT)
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
                            left + width - 59.0 - reserve + i as f32 * 5.0,
                            mid - height * 0.5,
                            2.0,
                            height,
                        ),
                        1.0,
                        TEXT,
                    );
                }
                return;
            }
        }
        if scene.eyes.is_none() {
            rounded(
                graphics,
                rect(WIDTH * 0.5 - 12.0, mid - 1.0, 24.0, 2.0),
                1.0,
                MUTED,
            );
        }
    }
}

unsafe fn draw_eyes(graphics: *mut GpGraphics, eyes: Eyes, opening: f32, idle: f32, thin: f32) {
    let size = 1.0 - 0.28 * opening;
    let alpha = (1.0 - 2.5 * thin).max(0.0);
    let center = Eyes::center(opening, idle) + eyes.look.0 * size;
    let y = 14.0 + 2.0 * idle * (1.0 - opening) + 4.0 * opening + eyes.look.1 * size;
    let stroke = (eyes.width + (2.0 - eyes.width) * eyes.blink) * size;
    let span = (4.3 * eyes.smile + 2.7 * eyes.blink) * size;
    let rise = 0.5 * (eyes.height - eyes.width) * (1.0 - eyes.blink) * size;
    let arc = 5.8 * eyes.smile * (1.0 - eyes.blink) * size;
    let lean = eyes.lean * size;
    unsafe {
        for (padding, opacity) in [(2.0, 18.0), (0.0, 250.0)] {
            let color =
                ((opacity * alpha * (1.0 - eyes.dizzy)).round() as u32) << 24 | (TEXT & 0x00ffffff);
            let mut pen = null_mut();
            if GdipCreatePen1(color, stroke + padding * size, UnitPixel, &mut pen) != Ok {
                continue;
            }
            GdipSetPenStartCap(pen, LineCapRound);
            GdipSetPenEndCap(pen, LineCapRound);
            for side in [-1.0, 1.0] {
                let x = center + side * 10.0 * size;
                // Rounded cubic stems morph from upright capsules into smiling arcs.
                GdipDrawBezier(
                    graphics,
                    pen,
                    x - span - lean,
                    y - rise,
                    x - 0.45 * span - 0.35 * lean,
                    y - 0.35 * rise - arc,
                    x + 0.45 * span + 0.35 * lean,
                    y + 0.35 * rise - arc,
                    x + span + lean,
                    y + rise + 0.01,
                );
            }
            GdipDeletePen(pen);
        }
        if eyes.dizzy > 0.0 {
            let visibility = alpha * eyes.dizzy;
            let rim = ((240.0 * visibility).round() as u32) << 24 | (TEXT & 0x00ffffff);
            let shadow = ((192.0 * visibility).round() as u32) << 24;
            for side in [-1.0, 1.0] {
                let x = center + side * 10.0 * size;
                oval(
                    graphics,
                    rect(x - 5.5 * size, y - 5.5 * size, 11.0 * size, 11.0 * size),
                    rim,
                );
                oval(
                    graphics,
                    rect(x - 3.9 * size, y - 3.9 * size, 7.8 * size, 7.8 * size),
                    shadow,
                );
                let angle = eyes.orbit + side * 0.85;
                oval(
                    graphics,
                    rect(
                        x + (angle.cos() * 2.7 - 1.4) * size,
                        y + (angle.sin() * 2.7 - 1.4) * size,
                        2.8 * size,
                        2.8 * size,
                    ),
                    rim,
                );
            }
        }
    }
}

unsafe fn draw_card(graphics: *mut GpGraphics, font: &Typeface, scene: &Scene<'_>) {
    unsafe {
        for (tab, name) in TABS {
            font.draw(
                graphics,
                name,
                tab_rect(tab.slot()),
                Style {
                    centered: true,
                    ..Style::heading(12.0, if scene.tab == tab { TEXT } else { INACTIVE_TAB })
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
            rect(
                if scene.eyes.is_some() { 349.0 } else { 384.0 },
                6.0,
                144.0,
                24.0,
            ),
            Style {
                tabular: true,
                centered: true,
                ..Style::body(11.0, MUTED)
            },
        );
        draw_gear(graphics, scene);
        if scene.tab != Tab::Shelf || scene.shelf.history_open {
            solid(SEPARATOR, |brush| {
                GdipFillRectangle(
                    graphics,
                    brush,
                    RULE_X,
                    44.0,
                    1.0 / scene.notch.scale,
                    100.0,
                );
            });
        }
        match scene.tab {
            Tab::Media => draw_media(graphics, font, scene),
            Tab::Shelf => draw_shelf(graphics, font, scene),
            Tab::Remote => draw_remote(graphics, font, scene),
            Tab::Focus => draw_focus(graphics, font, scene),
            Tab::Settings => draw_settings(graphics, font, scene),
        }
    }
}

unsafe fn draw_gear(graphics: *mut GpGraphics, scene: &Scene<'_>) {
    let active = scene.tab == Tab::Settings;
    let hot = hovered(scene, GEAR);
    let center = GEAR.X + GEAR.Width * 0.5;
    let middle = GEAR.Y + GEAR.Height * 0.5;
    let points: [PointF; 32] = std::array::from_fn(|index| {
        let angle = index as f32 * std::f32::consts::TAU / 32.0;
        let radius = if (index + 1) % 4 < 2 { 6.7 } else { 5.1 };
        PointF {
            X: center + radius * angle.cos(),
            Y: middle + radius * angle.sin(),
        }
    });
    unsafe {
        if active || hot {
            rounded(graphics, GEAR, 6.0, if hot { HOVER } else { BUTTON });
        }
        let mut pen = null_mut();
        if GdipCreatePen1(
            if active || hot { TEXT } else { MUTED },
            1.15,
            UnitPixel,
            &mut pen,
        ) == Ok
        {
            GdipSetPenLineJoin(pen, LineJoinRound);
            GdipDrawPolygon(graphics, pen, points.as_ptr(), points.len() as i32);
            GdipDrawEllipse(graphics, pen, center - 2.2, middle - 2.2, 4.4, 4.4);
            GdipDeletePen(pen);
        }
    }
}

unsafe fn draw_settings(graphics: *mut GpGraphics, font: &Typeface, scene: &Scene<'_>) {
    let enabled = [
        scene.settings.autostart,
        scene.settings.live_emotions,
        scene.settings.hide_to_tongue,
    ];
    unsafe {
        font.draw(
            graphics,
            "Настройки",
            rect(LEFT, 42.0, 240.0, 18.0),
            Style::heading(14.0, TEXT),
        );
        for (index, (_, title)) in SETTING_TOGGLES.into_iter().enumerate() {
            let row = setting_row(index);
            let on = enabled[index];
            if hovered(scene, row) {
                rounded(graphics, row, 6.0, HOVER);
            }
            label(
                graphics,
                font,
                title,
                rect(row.X + 5.0, row.Y, 218.0, row.Height),
                12.0,
                TEXT,
            );
            let x = row.X + row.Width - 36.0;
            let y = row.Y + 5.0;
            rounded(
                graphics,
                rect(x, y, 30.0, 15.0),
                7.5,
                if on { TEXT } else { BUTTON },
            );
            oval(
                graphics,
                rect(x + if on { 17.0 } else { 2.0 }, y + 2.0, 11.0, 11.0),
                if on { PANEL } else { MUTED },
            );
        }
        text_control(
            graphics,
            font,
            "Вернуть в центр",
            CENTER_SETTING,
            TEXT,
            hovered(scene, CENTER_SETTING),
        );
        text_control(
            graphics,
            font,
            "Закрыть приложение",
            EXIT_SETTING,
            TEXT,
            hovered(scene, EXIT_SETTING),
        );
        if let Some(title) = scene.update_button {
            text_control(
                graphics,
                font,
                title,
                UPDATE_SETTING,
                TEXT,
                hovered(scene, UPDATE_SETTING),
            );
        }
        label(
            graphics,
            font,
            scene.update_message,
            rect(RIGHT, 146.0, 228.0, 16.0),
            11.0,
            MUTED,
        );
        if let Some(error) = scene.settings_error {
            label(
                graphics,
                font,
                error,
                rect(LEFT, 146.0, 268.0, 16.0),
                11.0,
                TEXT,
            );
        }
        label(
            graphics,
            font,
            concat!("v", env!("CARGO_PKG_VERSION")),
            rect(RIGHT + 174.0, 42.0, 54.0, 16.0),
            11.0,
            MUTED,
        );
    }
}

unsafe fn draw_media(graphics: *mut GpGraphics, font: &Typeface, scene: &Scene<'_>) {
    unsafe {
        artwork(graphics, font, scene.cover, LEFT, 54.0, 56.0, 10.0, "♪");
        let title = match scene.track {
            Some(track) if !track.title.is_empty() => track.title.as_str(),
            Some(_) => "Текущий трек",
            None => "Сейчас ничего не играет",
        };
        font.draw(
            graphics,
            title,
            rect(98.0, 51.0, 198.0, 23.0),
            Style::heading(14.0, TEXT),
        );
        if let Some(track) = scene.track {
            label(
                graphics,
                font,
                &track.artist,
                rect(98.0, 74.0, 198.0, 17.0),
                11.0,
                MUTED,
            );
            for index in 0..3 {
                let area = transport_rect(index);
                transport(graphics, area, index, track.playing, hovered(scene, area));
            }
            if let Some(timeline) = track.timeline {
                draw_timeline(graphics, font, timeline, track.playing);
            }
        }
        let (x, width, y) = volume_track(Tab::Media);
        label(
            graphics,
            font,
            "Громкость",
            rect(RIGHT, 49.0, 120.0, 20.0),
            12.0,
            TEXT,
        );
        let level = scene
            .audio
            .map(|(value, muted)| if muted { 0.0 } else { value });
        slider(graphics, x, y, width, level);
        if let Some((_, muted)) = scene.audio {
            if hovered(scene, MUTE_RECT) {
                rounded(graphics, MUTE_RECT, 6.0, HOVER);
            }
            speaker(graphics, MUTE_RECT.X + 6.0, y - 6.0, muted);
        }
        if scene.output.available && (hovered(scene, OUTPUT_RECT) || scene.output_rows > 0) {
            rounded(graphics, OUTPUT_RECT, 6.0, HOVER);
        }
        label(
            graphics,
            font,
            "Выход",
            rect(RIGHT + 6.0, OUTPUT_RECT.Y, 44.0, OUTPUT_RECT.Height),
            11.0,
            MUTED,
        );
        let name = if scene.output_error {
            "Не удалось переключить"
        } else {
            scene.output.name.as_deref().unwrap_or("Нет устройства")
        };
        label(
            graphics,
            font,
            name,
            rect(RIGHT + 50.0, OUTPUT_RECT.Y, 151.0, OUTPUT_RECT.Height),
            11.0,
            if scene.output.name.is_some() || scene.output_error {
                TEXT
            } else {
                MUTED
            },
        );
        if scene.output.available {
            label(
                graphics,
                font,
                if scene.output_rows > 0 { "▴" } else { "▾" },
                rect(RIGHT + 207.0, OUTPUT_RECT.Y, 15.0, OUTPUT_RECT.Height),
                14.0,
                TEXT,
            );
        }
        if scene.output_rows > 0 {
            draw_output_list(graphics, font, scene);
        }
    }
}

unsafe fn draw_output_list(graphics: *mut GpGraphics, font: &Typeface, scene: &Scene<'_>) {
    let devices = &scene.output.devices;
    unsafe {
        solid(SEPARATOR, |brush| {
            GdipFillRectangle(graphics, brush, LEFT, 153.0, 520.0, 1.0 / scene.notch.scale);
        });
        for (index, device) in devices
            .iter()
            .skip(scene.output_offset)
            .take(scene.output_rows)
            .enumerate()
        {
            let area = output_row(index);
            let current = scene.output.current.as_deref() == Some(&device.id);
            if current || hovered(scene, area) {
                rounded(
                    graphics,
                    area,
                    6.0,
                    if hovered(scene, area) { HOVER } else { BUTTON },
                );
            }
            label(
                graphics,
                font,
                &device.name,
                rect(LEFT + 11.0, area.Y, area.Width - 46.0, area.Height),
                12.0,
                TEXT,
            );
            if current {
                label(
                    graphics,
                    font,
                    "✓",
                    rect(LEFT + area.Width - 32.0, area.Y, 19.0, area.Height),
                    13.0,
                    TEXT,
                );
            }
        }
        if devices.len() > scene.output_rows {
            let track_height = OUTPUT_ROW_HEIGHT * scene.output_rows as f32;
            let thumb = track_height * scene.output_rows as f32 / devices.len() as f32;
            let y = OUTPUT_LIST_Y
                + (track_height - thumb) * scene.output_offset as f32
                    / (devices.len() - scene.output_rows) as f32;
            rounded(graphics, rect(552.0, y, 2.0, thumb), 1.0, MUTED);
        }
    }
}

unsafe fn draw_timeline(
    graphics: *mut GpGraphics,
    font: &Typeface,
    timeline: crate::media::Timeline,
    playing: bool,
) {
    use crate::media::TICKS_PER_SECOND;
    let elapsed = timeline.elapsed(playing);
    let fraction = elapsed as f32 / timeline.duration as f32;
    let display_time = |ticks: i64| {
        let seconds = ticks / TICKS_PER_SECOND;
        if seconds >= 3600 {
            format!(
                "{}:{:02}:{:02}",
                seconds / 3600,
                seconds / 60 % 60,
                seconds % 60
            )
        } else {
            format!("{}:{:02}", seconds / 60, seconds % 60)
        }
    };
    unsafe {
        rounded(graphics, rect(LEFT, 130.0, 268.0, 2.0), 1.0, HOVER);
        rounded(
            graphics,
            rect(LEFT, 130.0, 268.0 * fraction, 2.0),
            1.0,
            TEXT,
        );
        let style = Style {
            tabular: true,
            ..Style::body(11.0, MUTED)
        };
        font.draw(
            graphics,
            &display_time(elapsed),
            rect(LEFT, 135.0, 64.0, 17.0),
            style,
        );
        font.draw(
            graphics,
            &display_time(timeline.duration),
            rect(242.0, 135.0, 54.0, 17.0),
            Style {
                centered: true,
                ..style
            },
        );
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
            Some(!remote.dark),
            if remote.dark {
                "Тёмная"
            } else {
                "Светлая"
            },
        ),
        (
            "Микрофон",
            remote.mic,
            match remote.mic {
                Some(true) => "Выключен",
                Some(false) => "Включён",
                None => "Недоступен",
            },
        ),
        (
            "Иконки",
            remote.icons.map(|visible| !visible),
            match remote.icons {
                Some(true) => "Видны",
                Some(false) => "Скрыты",
                None => "Недоступны",
            },
        ),
    ];
    unsafe {
        for (index, (name, highlight, status)) in tiles.into_iter().enumerate() {
            let area = toggle_rect(index);
            let on = highlight == Some(true);
            let hot = highlight.is_some() && hovered(scene, area);
            rounded(
                graphics,
                area,
                7.0,
                if on {
                    TEXT
                } else if hot {
                    HOVER
                } else {
                    BUTTON
                },
            );
            let title = if on { PANEL } else { TEXT };
            let details = if on { PANEL } else { MUTED };
            font.draw(
                graphics,
                name,
                rect(area.X + 10.0, area.Y + 3.0, 106.0, 17.0),
                Style::medium(12.0, title),
            );
            label(
                graphics,
                font,
                status,
                rect(area.X + 10.0, area.Y + 20.0, 108.0, 13.0),
                11.0,
                details,
            );
            if index == 2 && on {
                oval(
                    graphics,
                    rect(area.X + 117.0, area.Y + 10.0, 4.0, 4.0),
                    MIC_MUTED_DOT,
                );
            }
        }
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
        label(
            graphics,
            font,
            &format!("CPU {cpu}  ·  RAM {memory}"),
            rect(RIGHT, 119.0, CONTROL_TRACK_WIDTH, 21.0),
            11.0,
            MUTED,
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
                ..Style::body(11.0, MUTED)
            },
        );
        slider(graphics, CONTROL_TRACK_X, y, CONTROL_TRACK_WIDTH, level);
    }
}

unsafe fn slider(graphics: *mut GpGraphics, x: f32, y: f32, width: f32, level: Option<f32>) {
    unsafe {
        rounded(graphics, rect(x, y - 1.5, width, 3.0), 1.5, HOVER);
        if let Some(level) = level {
            let fill = width * level;
            rounded(graphics, rect(x, y - 1.5, fill, 3.0), 1.5, TEXT);
            oval(graphics, rect(x + fill - 2.5, y - 2.5, 5.0, 5.0), TEXT);
        }
    }
}

unsafe fn draw_focus(graphics: *mut GpGraphics, font: &Typeface, scene: &Scene<'_>) {
    let focus = &scene.focus;
    unsafe {
        font.draw(
            graphics,
            focus.timer,
            rect(LEFT, 56.0, 168.0, 48.0),
            Style {
                tabular: true,
                ..Style::semibold(32.0, TEXT)
            },
        );
        if focus.running {
            oval(graphics, rect(134.0, 79.0, 4.0, 4.0), ACTIVE_DOT);
        }
        rounded(graphics, rect(LEFT, 117.0, 268.0, 2.0), 1.0, BUTTON);
        rounded(
            graphics,
            rect(LEFT, 117.0, 268.0 * focus.remaining_fraction, 2.0),
            1.0,
            TEXT,
        );
        for (index, minutes) in crate::focus::PRESETS.into_iter().enumerate() {
            let area = preset_rect(index);
            text_control(
                graphics,
                font,
                &format!("{minutes}м"),
                area,
                if focus.preset == index { TEXT } else { MUTED },
                hovered(scene, area),
            );
            if index < 2 {
                label(
                    graphics,
                    font,
                    "·",
                    rect(area.X + area.Width + 3.0, area.Y, 7.0, area.Height),
                    12.0,
                    MUTED,
                );
            }
        }
        rounded(
            graphics,
            START_RECT,
            7.0,
            if hovered(scene, START_RECT) {
                0xffdddddd
            } else {
                TEXT
            },
        );
        font.draw(
            graphics,
            if focus.running {
                "Пауза"
            } else {
                "Старт"
            },
            START_RECT,
            Style {
                centered: true,
                ..Style::medium(12.0, PANEL)
            },
        );
        text_control(
            graphics,
            font,
            "Сброс",
            RESET_RECT,
            MUTED,
            hovered(scene, RESET_RECT),
        );
    }
}

unsafe fn draw_history(graphics: *mut GpGraphics, font: &Typeface, scene: &Scene<'_>) {
    unsafe {
        if scene.history_copied {
            label(
                graphics,
                font,
                "Скопировано",
                rect(RIGHT, 145.0, 120.0, 16.0),
                11.0,
                MUTED,
            );
        }
        if scene.history.is_empty() {
            label(
                graphics,
                font,
                "Здесь появится скопированный текст",
                rect(RIGHT, 86.0, 228.0, 25.0),
                11.0,
                MUTED,
            );
        }
        for (index, text) in scene.history.iter().enumerate() {
            let row = history_rect(index);
            if hovered(scene, row) && !scene.receiving {
                rounded(graphics, row, 5.0, HOVER);
            }
            label(
                graphics,
                font,
                text,
                rect(row.X + 5.0, row.Y, row.Width - 10.0, row.Height),
                12.0,
                TEXT,
            );
        }
    }
}

unsafe fn text_control(
    graphics: *mut GpGraphics,
    font: &Typeface,
    title: &str,
    area: RectF,
    color: u32,
    hot: bool,
) {
    unsafe {
        if hot {
            rounded(graphics, area, 6.0, HOVER);
        }
        font.draw(
            graphics,
            title,
            area,
            Style {
                centered: true,
                ..Style::body(12.0, color)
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
            let mut state = 0;
            GdipSaveGraphics(graphics, &mut state);
            GdipSetClipPath(graphics, path, CombineModeIntersect);
            image.draw_fit(graphics, bounds);
            GdipRestoreGraphics(graphics, state);
        } else {
            solid(BUTTON, |brush| {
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
                    ..Style::medium(glyph_size, TEXT)
                },
            );
        }
        GdipDeletePath(path);
    }
}

unsafe fn draw_shelf(graphics: *mut GpGraphics, font: &Typeface, scene: &Scene<'_>) {
    let layout = scene.shelf;
    unsafe {
        if scene.receiving {
            let width = if layout.history_open { 276.0 } else { 528.0 };
            shelf_border(
                graphics,
                rect(24.0, 42.0, width, 117.0 + layout.extra_height()),
                scene.receiving_level,
            );
        }
        let caption = if scene.receiving {
            if scene.receiving_copy {
                "Копировать на полку"
            } else {
                "Перенести · Ctrl — копия"
            }
        } else if let Some(message) = scene.shelf_notice {
            message
        } else if scene.copied {
            "Скопировано"
        } else {
            "Файлы и скриншоты"
        };
        label(
            graphics,
            font,
            caption,
            rect(
                LEFT,
                43.0,
                if scene.receiving || scene.shelf_notice.is_some() {
                    204.0
                } else {
                    115.0
                },
                20.0,
            ),
            11.0,
            TEXT,
        );
        if !scene.receiving && scene.shelf_notice.is_none() {
            if layout.count > 0 {
                text_control(
                    graphics,
                    font,
                    "Очистить",
                    CLEAR_RECT,
                    MUTED,
                    hovered(scene, CLEAR_RECT),
                );
            }
            if layout.count > layout.columns() || layout.expanded {
                let title = if layout.expanded {
                    "Свернуть".to_owned()
                } else {
                    format!("Ещё {}", layout.count - layout.columns())
                };
                text_control(
                    graphics,
                    font,
                    &title,
                    SHELF_MORE,
                    TEXT,
                    hovered(scene, SHELF_MORE),
                );
            }
        }
        let history_title = if layout.history_open {
            "Буфер обмена ▴"
        } else {
            "Буфер обмена ▾"
        };
        text_control(
            graphics,
            font,
            history_title,
            HISTORY_TOGGLE,
            TEXT,
            hovered(scene, HISTORY_TOGGLE),
        );
        if layout.history_open {
            if !scene.history.is_empty() {
                text_control(
                    graphics,
                    font,
                    "Очистить",
                    HISTORY_CLEAR,
                    MUTED,
                    hovered(scene, HISTORY_CLEAR),
                );
            }
            draw_history(graphics, font, scene);
        }

        if layout.count == 0 {
            drop_icon(graphics, LEFT + 1.0, 99.0, MUTED);
            label(
                graphics,
                font,
                "Перетащи файлы сюда",
                rect(LEFT + 22.0, 94.0, 230.0, 22.0),
                12.0,
                MUTED,
            );
        }
        for (slot, tile) in scene.tiles.iter().enumerate() {
            let card = layout.tile(slot);
            rounded(
                graphics,
                card,
                7.0,
                if tile.hovered { HOVER } else { BUTTON },
            );
            let preview = layout.tile_preview(slot);
            if let Some(image) = tile.preview {
                image.draw_fit(graphics, preview);
            } else {
                font.draw(
                    graphics,
                    tile.kind,
                    preview,
                    Style {
                        centered: true,
                        ..Style::medium(16.0, MUTED)
                    },
                );
            }
            label(
                graphics,
                font,
                tile.name,
                rect(card.X + 7.0, card.Y + 55.0, card.Width - 34.0, 20.0),
                11.0,
                TEXT,
            );
            if tile.hovered || tile.copied {
                let remove = layout.remove(slot);
                text_control(
                    graphics,
                    font,
                    if tile.hovered { "×" } else { "✓" },
                    remove,
                    TEXT,
                    tile.hovered && hovered(scene, remove),
                );
            }
            if tile.drag_fade > 0.0 {
                let alpha = (116.0 * tile.drag_fade).round() as u32;
                rounded(graphics, card, 7.0, alpha << 24);
            }
        }
        if layout.expanded && layout.pages() > 1 {
            for (next, name, available) in [
                (false, "Назад", layout.page > 0),
                (true, "Далее", layout.page + 1 < layout.pages()),
            ] {
                if available {
                    let area = layout.page_button(next);
                    text_control(graphics, font, name, area, TEXT, hovered(scene, area));
                }
            }
            label(
                graphics,
                font,
                &format!("{} / {}", layout.page + 1, layout.pages()),
                rect(111.0, 143.0 + layout.extra_height(), 44.0, 17.0),
                11.0,
                MUTED,
            );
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
        let color = (((170.0 * intensity).round() as u32) << 24) | (TEXT & 0x00ffffff);
        let mut pen = null_mut();
        if GdipCreatePen1(color, 1.0, UnitPixel, &mut pen) == Ok {
            GdipSetPenDashStyle(pen, DashStyleDash);
            GdipDrawPath(graphics, pen, path);
            GdipDeletePen(pen);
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

unsafe fn transport(
    graphics: *mut GpGraphics,
    area: RectF,
    index: usize,
    playing: bool,
    hot: bool,
) {
    let x = area.X + area.Width * 0.5;
    let y = area.Y + area.Height * 0.5;
    let color = TEXT;
    unsafe {
        if hot {
            rounded(graphics, area, 6.0, HOVER);
        }
        if index == 1 && playing {
            for dx in [-4.0, 2.0] {
                rounded(graphics, rect(x + dx, y - 5.0, 2.0, 10.0), 1.0, color);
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
        solid(color, |brush| {
            GdipFillPolygon(graphics, brush, points.as_ptr(), 3, FillModeAlternate);
        });
        if index != 1 {
            rounded(
                graphics,
                rect(x + 5.0 * dir - 0.75, y - 5.0, 1.5, 10.0),
                0.75,
                color,
            );
        }
    }
}

pub struct Image(*mut GpBitmap, (f32, f32));

enum Preview {
    Cover,
    File,
    Screenshot,
}

impl Image {
    unsafe fn draw_fit(&self, graphics: *mut GpGraphics, bounds: RectF) {
        let (width, height) = self.1;
        let scale = (bounds.Width / width).min(bounds.Height / height);
        unsafe {
            GdipSetInterpolationMode(graphics, InterpolationModeHighQualityBicubic);
            GdipDrawImageRect(
                graphics,
                self.0.cast(),
                bounds.X + (bounds.Width - width * scale) * 0.5,
                bounds.Y + (bounds.Height - height * scale) * 0.5,
                width * scale,
                height * scale,
            );
        }
    }

    pub unsafe fn from_bytes(bytes: &[u8]) -> Option<Self> {
        unsafe { Self::decode(bytes, Preview::Cover).map(|(image, _)| image) }
    }

    pub unsafe fn file_preview(bytes: &[u8]) -> Option<Self> {
        unsafe { Self::decode(bytes, Preview::File).map(|(image, _)| image) }
    }

    pub unsafe fn screenshot(bytes: &[u8]) -> Option<(Self, Option<u64>)> {
        unsafe { Self::decode(bytes, Preview::Screenshot) }
    }

    unsafe fn decode(bytes: &[u8], preview: Preview) -> Option<(Self, Option<u64>)> {
        use windows::{Win32::UI::Shell::SHCreateMemStream, core::Interface};
        unsafe {
            let stream = SHCreateMemStream(Some(bytes))?;
            let mut original = null_mut();
            if GdipCreateBitmapFromStream(stream.as_raw(), &mut original) != Ok {
                return None;
            }
            let source = Self(original, (0.0, 0.0));
            let (mut width, mut height) = (0, 0);
            if GdipGetImageWidth(source.0.cast(), &mut width) != Ok
                || GdipGetImageHeight(source.0.cast(), &mut height) != Ok
                || width == 0
                || height == 0
                || u64::from(width) * u64::from(height) > 40_000_000
            {
                return None;
            }
            let (w, h) = (width as f32, height as f32);
            let (crop_x, crop_y, source_width, source_height, preview_width, preview_height) =
                if matches!(preview, Preview::Cover) {
                    let side = w.min(h);
                    ((w - side) * 0.5, (h - side) * 0.5, side, side, 112, 112)
                } else {
                    let scale = (208.0 / w.max(h)).min(1.0);
                    (
                        0.0,
                        0.0,
                        w,
                        h,
                        (w * scale).round().max(1.0) as i32,
                        (h * scale).round().max(1.0) as i32,
                    )
                };
            let mut thumbnail = null_mut();
            if GdipCreateBitmapFromScan0(
                preview_width,
                preview_height,
                0,
                0x000e200b,
                null_mut(),
                &mut thumbnail,
            ) != Ok
            {
                return None;
            }
            let image = Self(thumbnail, (preview_width as f32, preview_height as f32));
            let mut graphics = null_mut();
            if GdipGetImageGraphicsContext(image.0.cast(), &mut graphics) != Ok {
                return None;
            }
            let mut attributes = null_mut();
            if !matches!(preview, Preview::Cover) {
                let gray = ColorMatrix {
                    m: [
                        0.2126, 0.2126, 0.2126, 0.0, 0.0, 0.7152, 0.7152, 0.7152, 0.0, 0.0, 0.0722,
                        0.0722, 0.0722, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
                    ],
                };
                if GdipCreateImageAttributes(&mut attributes) != Ok {
                    GdipDeleteGraphics(graphics);
                    return None;
                }
                if GdipSetImageAttributesColorMatrix(
                    attributes,
                    ColorAdjustTypeBitmap,
                    1,
                    &gray,
                    null(),
                    ColorMatrixFlagsDefault,
                ) != Ok
                {
                    GdipDisposeImageAttributes(attributes);
                    GdipDeleteGraphics(graphics);
                    return None;
                }
            }
            GdipSetInterpolationMode(graphics, InterpolationModeHighQualityBicubic);
            let status = GdipDrawImageRectRect(
                graphics,
                source.0.cast(),
                0.0,
                0.0,
                preview_width as f32,
                preview_height as f32,
                crop_x,
                crop_y,
                source_width,
                source_height,
                UnitPixel,
                attributes,
                0,
                null_mut(),
            );
            if !attributes.is_null() {
                GdipDisposeImageAttributes(attributes);
            }
            GdipDeleteGraphics(graphics);
            (status == Ok).then(|| {
                let fingerprint = if matches!(preview, Preview::Screenshot) {
                    source.fingerprint(width, height)
                } else {
                    None
                };
                (image, fingerprint)
            })
        }
    }

    unsafe fn fingerprint(&self, width: u32, height: u32) -> Option<u64> {
        let bounds = Rect {
            X: 0,
            Y: 0,
            Width: width as i32,
            Height: height as i32,
        };
        let mut pixels = BitmapData::default();
        const ARGB: i32 = 0x0026200a;
        unsafe {
            if GdipBitmapLockBits(self.0, &bounds, ImageLockModeRead as u32, ARGB, &mut pixels)
                != Ok
            {
                return None;
            }
            let mut hash = DefaultHasher::new();
            hash.write_u32(width);
            hash.write_u32(height);
            let mut rgb = vec![0; width as usize * 3];
            for row in 0..height as isize {
                let start = pixels
                    .Scan0
                    .cast::<u8>()
                    .offset(row * pixels.Stride as isize);
                // Clipboard bitmaps can lose their alpha channel when Windows converts them.
                let source = std::slice::from_raw_parts(start, width as usize * 4);
                for (target, pixel) in rgb.chunks_exact_mut(3).zip(source.chunks_exact(4)) {
                    target.copy_from_slice(&pixel[..3]);
                }
                hash.write(&rgb);
            }
            GdipBitmapUnlockBits(self.0, &mut pixels);
            Some(hash.finish())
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
