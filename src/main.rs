#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// The Windows executable uses this exact casing.
#![allow(non_snake_case)]

mod audio;
mod config;
mod controls;
mod display;
mod focus;
mod foreground;
mod mascot;
mod media;
mod paint;
mod position;
mod shelf;
mod typeface;
mod update;

use mascot::{Eyes, Mascot, Reaction};
use paint::{
    BRIGHTNESS_Y, CONTROL_TRACK_WIDTH, CONTROL_TRACK_X, DragPreview, FocusView, Image, Notch,
    OPEN_HEIGHT, OUTPUT_ROW_HEIGHT, OUTPUT_ROWS, RemoteView, Scene, Setting, ShelfAction,
    ShelfLayout, Surface, TOP_OVERDRAW, Tab, Tile, WIDTH, focus_action, gear_at, history_at,
    media_at, mute_at, output_at, output_row_at, preset_at, setting_at, tab_at, toggle_at,
    volume_track,
};
use std::{
    cell::RefCell,
    collections::VecDeque,
    hash::{BuildHasher, BuildHasherDefault, DefaultHasher},
    mem::size_of,
    path::PathBuf,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows::Win32::{
    Media::Audio::{
        Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture,
        eConsole, eMultimedia, eRender,
    },
    System::Com::{CLSCTX_ALL, CoCreateInstance},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::{
            Gdi::*,
            GdiPlus::{GdiplusShutdown, GdiplusStartup, GdiplusStartupInput, Ok as GDI_OK, RectF},
        },
        System::{
            DataExchange::{
                AddClipboardFormatListener, GetClipboardSequenceNumber,
                RemoveClipboardFormatListener,
            },
            LibraryLoader::GetModuleHandleW,
            Power::*,
            SystemInformation::{GetLocalTime, GetTickCount},
            SystemServices::{GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING},
        },
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::w,
};

const CLASS: *const u16 = w!("PersonalIslandWindow");
const NAME: *const u16 = w!("Островок");
const APP_ICON: *const u16 = 1_usize as *const u16;
const TRAY: u32 = WM_APP + 1;
const SHOW_ISLAND: u32 = WM_APP + 2;
const STATUS: usize = 1;
const POINTER: usize = 2;
const FRAME_TICK: u32 = WM_APP + 4;
const TOAST_TIMER: usize = 4;
const EQ_TIMER: usize = 5;
const COPY_TIMER: usize = 6;
const DRAG_OUT: u32 = WM_APP + 3;
const WHEEL_VOLUME: u32 = WM_APP + 5;
const DISMISS: u32 = WM_APP + 6;
const OUTPUT_SCROLL: u32 = WM_APP + 7;
const TOGGLE_HOTKEY: i32 = 1;
const VOLUME_TIMER: usize = 7;
const COVER_RELEASE_DELAY: Duration = Duration::from_millis(240);
const FAR_DISMISS_DELAY: Duration = Duration::from_millis(400);

#[derive(Clone, Copy)]
struct ScreenshotIdentity {
    encoded: u64,
    pixels: Option<u64>,
}

impl ScreenshotIdentity {
    fn matches(self, other: Self) -> bool {
        self.encoded == other.encoded || (self.pixels.is_some() && self.pixels == other.pixels)
    }
}

struct FileTile {
    path: PathBuf,
    name: String,
    preview: Option<Image>,
    kind: String,
    screenshot: Option<ScreenshotIdentity>,
    managed: bool,
}

struct Press {
    item: DragItem,
    x: f32,
    y: f32,
}

enum DragItem {
    File(PathBuf),
    Text(String),
}

thread_local! {
    static APP: RefCell<Option<Island>> = const { RefCell::new(None) };
}

struct Island {
    surface: Surface,
    config: config::Config,
    settings_error: Option<&'static str>,
    updater: update::Updater,
    previous_tab: Tab,
    monitor: RECT,
    origin: POINT,
    scale: f32,
    position: position::Position,
    mascot: Mascot,
    file_near: bool,
    foreground: foreground::Foreground,
    game_hidden: bool,
    game_ended_since: Option<Instant>,
    covered: bool,
    uncovered_since: Option<Instant>,
    thin: f32,
    thin_target: f32,
    time: String,
    date: String,

    battery: Option<(u8, bool)>,
    audio: Option<(f32, bool)>,
    output: audio::Output,
    output_error: Option<Instant>,
    output_open: bool,
    output_offset: usize,
    output_scroll_delta: i32,
    extra_height: f32,
    shelf_expanded: bool,
    shelf_page: usize,
    history_open: bool,
    tab: Tab,
    pointer: Option<(f32, f32)>,
    volume_overlay: Option<(Instant, f32)>,
    scroll_delta: i32,
    awake: bool,
    dark: bool,
    mic: Option<bool>,
    icons: Option<bool>,
    usage: controls::Usage,
    brightness: controls::Brightness,
    brightness_value: Option<u8>,
    brightness_pending: bool,
    brightness_sample: Option<Instant>,
    brightness_drag: bool,
    timer: focus::Timer,
    history: VecDeque<focus::Entry>,
    history_copied: Option<Instant>,
    enumerator: Option<IMMDeviceEnumerator>,
    drag: Option<IAudioEndpointVolume>,
    expanded: bool,
    dismiss_on_leave: bool,
    far_since: Option<Instant>,
    files: VecDeque<FileTile>,
    screenshots: shelf::Watch,
    imports: shelf::Imports,
    shelf_notice: Option<(Instant, &'static str)>,
    media: media::Feed,
    track: Option<media::Track>,
    cover: Option<Image>,
    toast: Option<(Instant, PathBuf)>,
    copied: Option<(Instant, PathBuf)>,
    receiving: bool,
    receiving_copy: bool,
    receiving_level: f32,
    hovered: Option<usize>,
    fading_tile: Option<PathBuf>,
    fade_level: f32,
    press: Option<Press>,
    queued_drag: Option<DragItem>,
    drag_preview: Option<DragPreview>,
    outgoing: bool,
    clipboard_seen: u32,
    idle_level: f32,
    equalizer: bool,
    phase: f32,
    manually_hidden: bool,
    visible: bool,
    opening: f32,
    target: f32,
    velocity: f32,
    motion: bool,
    frame: Option<Instant>,
    frames: display::Frames,
    frame_pending: bool,
    taskbar_created: u32,
}

impl Island {
    unsafe fn new(hwnd: HWND) -> Option<Self> {
        let (surface, monitor, origin, scale) = unsafe { placement(hwnd) }?;
        let mut foreground = foreground::Foreground::default();
        let active = foreground.read(hwnd, &monitor);
        let config = config::Config::load();
        let settings_error = if (config.autostart || controls::autostart())
            && !controls::set_autostart(config.autostart)
        {
            Some("Не удалось обновить автозапуск")
        } else {
            None
        };
        let mut island = Self {
            surface,
            config,
            settings_error,
            updater: update::Updater::new(),
            previous_tab: Tab::Media,
            monitor,
            origin,
            scale,
            position: position::Position::new(
                (monitor.right - monitor.left) as f32 / scale,
                config.x,
            ),
            mascot: Mascot::new(config.live_emotions),
            file_near: false,
            foreground,
            game_hidden: active.game,
            game_ended_since: None,
            covered: active.covered,
            uncovered_since: None,
            thin: 0.0,
            thin_target: 0.0,
            time: String::new(),
            date: String::new(),

            battery: None,
            audio: None,
            output: audio::Output::default(),
            output_error: None,
            output_open: false,
            output_offset: 0,
            output_scroll_delta: 0,
            extra_height: 0.0,
            shelf_expanded: false,
            shelf_page: 0,
            history_open: false,
            tab: Tab::Media,
            pointer: None,
            volume_overlay: None,
            scroll_delta: 0,
            awake: false,
            dark: controls::dark_theme(),
            mic: None,
            icons: None,
            usage: controls::Usage::default(),
            brightness: controls::Brightness::start(),
            brightness_value: None,
            brightness_pending: false,
            brightness_sample: None,
            brightness_drag: false,
            timer: focus::Timer::default(),
            history: VecDeque::new(),
            history_copied: None,
            enumerator: unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok(),
            drag: None,
            expanded: false,
            dismiss_on_leave: false,
            far_since: None,
            files: VecDeque::new(),
            screenshots: shelf::Watch::start(),
            imports: shelf::Imports::start(),
            shelf_notice: None,
            media: media::Feed::start(),
            track: None,
            cover: None,
            toast: None,
            copied: None,
            receiving: false,
            receiving_copy: false,
            receiving_level: 0.0,
            hovered: None,
            fading_tile: None,
            fade_level: 0.0,
            press: None,
            queued_drag: None,
            drag_preview: None,
            outgoing: false,
            clipboard_seen: 0,
            idle_level: 0.0,
            equalizer: false,
            phase: 0.0,
            manually_hidden: false,
            visible: false,
            opening: 0.0,
            target: 0.0,
            velocity: 0.0,
            motion: unsafe { animations_enabled() },
            frame: None,
            frames: display::Frames::new(hwnd, FRAME_TICK)?,
            frame_pending: false,
            taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
        };
        island.thin = unit(island.covered && island.config.hide_to_tongue);
        island.thin_target = island.thin;
        unsafe {
            island.refresh_status();
            island.refresh_power();
        }
        Some(island)
    }

    unsafe fn refresh_status(&mut self) -> bool {
        let mut time = SYSTEMTIME::default();
        unsafe { GetLocalTime(&mut time) };
        let next_time = format!("{:02}:{:02}", time.wHour, time.wMinute);
        let next_date = format!("{:02}.{:02}", time.wDay, time.wMonth);
        let changed = self.time != next_time || self.date != next_date;
        self.time = next_time;
        self.date = next_date;
        changed
    }

    unsafe fn refresh_power(&mut self) -> bool {
        let mut status = SYSTEM_POWER_STATUS::default();
        let valid = unsafe { GetSystemPowerStatus(&mut status) } != 0;
        let battery = (valid && status.BatteryFlag & 128 == 0 && status.BatteryLifePercent <= 100)
            .then_some((status.BatteryLifePercent, status.ACLineStatus == 1));
        let changed = self.battery != battery;
        self.battery = battery;
        changed
    }

    unsafe fn endpoint(&self) -> Option<IAudioEndpointVolume> {
        unsafe {
            self.enumerator
                .as_ref()?
                .GetDefaultAudioEndpoint(eRender, eMultimedia)
                .ok()?
                .Activate(CLSCTX_ALL, None)
                .ok()
        }
    }

    unsafe fn refresh_audio(&mut self) -> bool {
        let next = unsafe {
            self.endpoint().and_then(|device| {
                Some((
                    device.GetMasterVolumeLevelScalar().ok()?.clamp(0.0, 1.0),
                    device.GetMute().ok()?.as_bool(),
                ))
            })
        };
        let changed = self.audio != next;
        self.audio = next;
        changed
    }

    fn refresh_output(&mut self) -> bool {
        let output = self
            .enumerator
            .as_ref()
            .map(|enumerator| audio::output(enumerator, self.output_open))
            .unwrap_or_default();
        let changed = self.output != output;
        self.output = output;
        if self.output_open && self.output.devices.is_empty() {
            self.output_open = false;
        }
        self.output_offset = self
            .output_offset
            .min(self.output.devices.len().saturating_sub(self.output_rows()));
        changed
    }

    fn output_rows(&self) -> usize {
        if !self.output_open {
            return 0;
        }
        let monitor_height = (self.monitor.bottom - self.monitor.top) as f32 / self.scale;
        let capacity = ((monitor_height - OPEN_HEIGHT) / OUTPUT_ROW_HEIGHT)
            .floor()
            .max(1.0) as usize;
        self.output.devices.len().min(OUTPUT_ROWS).min(capacity)
    }

    fn output_target_height(&self) -> f32 {
        self.output_rows() as f32 * OUTPUT_ROW_HEIGHT
    }

    fn shelf_layout(&self) -> ShelfLayout {
        ShelfLayout::new(
            self.history_open,
            self.shelf_expanded,
            self.files.len(),
            self.shelf_page,
            (self.monitor.bottom - self.monitor.top) as f32 / self.scale,
        )
    }

    fn file_preview_bounds(&self, path: &std::path::Path) -> Option<RectF> {
        if !self.visible || self.tab != Tab::Shelf || self.opening < 0.96 {
            return None;
        }
        let shelf = self.shelf_layout();
        let slot = shelf
            .range()
            .position(|index| self.files[index].path == path)?;
        let bounds = shelf.tile_preview(slot);
        let notch = self.notch();
        Some(RectF {
            X: self.origin.x as f32
                + (notch.center + (bounds.X - WIDTH * 0.5) * notch.stretch) * self.scale,
            Y: (self.origin.y + TOP_OVERDRAW) as f32 + bounds.Y * self.scale,
            Width: bounds.Width * notch.stretch * self.scale,
            Height: bounds.Height * self.scale,
        })
    }

    fn target_extra_height(&self) -> f32 {
        match self.tab {
            Tab::Media => self.output_target_height(),
            Tab::Shelf => self.shelf_layout().extra_height(),
            _ => 0.0,
        }
    }

    fn reset_shelf_view(&mut self) {
        self.history_open = false;
        self.shelf_expanded = false;
        self.shelf_page = 0;
    }

    fn output_wheel_at(&self, x: i32, y: i32) -> bool {
        let rows = self.output_rows();
        rows > 0
            && rows < self.output.devices.len()
            && self.panel_hit(x, y)
            && output_row_at(
                self.notch()
                    .local_x((x - self.origin.x) as f32 / self.scale),
                (y - self.monitor.top) as f32 / self.scale,
                rows,
            )
            .is_some()
    }

    fn scroll_output(&mut self, delta: i32) -> bool {
        let rows = self.output_rows();
        if rows == 0 {
            return false;
        }
        self.output_scroll_delta += delta;
        let steps = self.output_scroll_delta / 120;
        self.output_scroll_delta %= 120;
        let max = self.output.devices.len() - rows;
        let next = (self.output_offset as i64 - i64::from(steps)).clamp(0, max as i64) as usize;
        let changed = next != self.output_offset;
        self.output_offset = next;
        changed
    }

    fn playing(&self) -> bool {
        self.track.as_ref().is_some_and(|track| track.playing)
    }

    fn notch(&self) -> Notch {
        Notch {
            center: self.position.center,
            stretch: self.position.stretch(),
            thin: self.thin,
            scale: self.scale,
            extra_height: self.extra_height,
        }
    }

    fn panel_hit(&self, x: i32, y: i32) -> bool {
        let (width, height) = self.notch().dimensions(self.opening, self.idle_level);
        let left = x - self.origin.x;
        let top = y - self.origin.y;
        let local_x = self.notch().local_x(left as f32 / self.scale);
        self.visible
            && (local_x - WIDTH * 0.5).abs() <= width * 0.5
            && y >= self.monitor.top
            && top as f32 <= height * self.scale + TOP_OVERDRAW as f32
            && self.surface.hit(left, top)
    }

    fn idle_target(&self) -> f32 {
        if self.playing()
            || self.toast.is_some()
            || self.timer.running()
            || self.volume_overlay.is_some()
        {
            1.0
        } else {
            0.0
        }
    }
    unsafe fn draw(&self, hwnd: HWND) -> bool {
        let update_button = if self.tab == Tab::Settings {
            self.updater.button()
        } else {
            None
        };
        let timer = self.timer.text();
        let shelf = self.shelf_layout();
        let history = self
            .history
            .iter()
            .map(|entry| entry.preview.as_str())
            .collect::<Vec<_>>();
        let tiles = shelf
            .range()
            .map(|index| {
                let file = &self.files[index];
                Tile {
                    name: &file.name,
                    preview: file.preview.as_ref(),
                    kind: &file.kind,
                    hovered: !self.receiving && !self.outgoing && self.hovered == Some(index),
                    copied: self
                        .copied
                        .as_ref()
                        .is_some_and(|(_, path)| *path == file.path),
                    drag_fade: if self.fading_tile.as_ref() == Some(&file.path) {
                        self.fade_level
                    } else {
                        0.0
                    },
                }
            })
            .collect::<Vec<_>>();
        let toast = self.toast.as_ref().map(|(_, path)| {
            self.files
                .iter()
                .find(|file| &file.path == path)
                .and_then(|file| file.preview.as_ref())
        });
        unsafe {
            self.surface.draw(
                hwnd,
                self.origin,
                Scene {
                    tab: self.tab,
                    remote: RemoteView {
                        awake: self.awake,
                        dark: self.dark,
                        mic: self.mic,
                        icons: self.icons,
                        brightness: self.brightness_value,
                        brightness_waiting: self.brightness_pending,
                        cpu: self.usage.cpu,
                        ram: self.usage.ram,
                    },
                    focus: FocusView {
                        timer: &timer,
                        preset: self.timer.preset,
                        running: self.timer.running(),
                        remaining_fraction: self.timer.remaining_fraction(),
                    },
                    settings: self.config,
                    settings_error: self.settings_error,
                    update_button: update_button.as_deref(),
                    update_message: self.updater.message(),
                    history: &history,
                    history_copied: self.history_copied.is_some(),
                    shelf,
                    pointer: self.pointer,
                    volume_feedback: self.volume_overlay.map(|(_, value)| value),
                    time: &self.time,
                    date: &self.date,
                    battery: self.battery,
                    audio: self.audio,
                    output: &self.output,
                    output_error: self.output_error.is_some(),
                    output_offset: self.output_offset,
                    output_rows: self.output_rows(),
                    track: self.track.as_ref(),
                    cover: self.cover.as_ref(),
                    toast,
                    tiles: &tiles,
                    receiving: self.receiving,
                    receiving_copy: self.receiving_copy,
                    shelf_notice: self.shelf_notice.map(|(_, text)| text),
                    receiving_level: self.receiving_level,
                    copied: self.copied.is_some(),
                    opening: self.opening,
                    idle_level: self.idle_level,
                    phase: self.phase,
                    notch: self.notch(),
                    anchors: self.position.anchors(),
                    guides: self.position.guides,
                    eyes: self.mascot.enabled.then_some(self.mascot.eyes),
                },
            )
        }
    }

    unsafe fn insert(
        &mut self,
        hwnd: HWND,
        path: PathBuf,
        bytes: Option<Vec<u8>>,
        screenshot: bool,
    ) -> bool {
        let (preview, fingerprint) = match bytes.as_deref() {
            Some(bytes) if screenshot => {
                let encoded = BuildHasherDefault::<DefaultHasher>::default().hash_one(bytes);
                let (preview, pixels) = unsafe { Image::screenshot(bytes) }
                    .map_or((None, None), |(image, pixels)| (Some(image), pixels));
                (preview, Some(ScreenshotIdentity { encoded, pixels }))
            }
            Some(bytes) => (unsafe { Image::file_preview(bytes) }, None),
            None => (None, None),
        };
        let matches = |tile: &FileTile| {
            tile.screenshot
                .zip(fingerprint)
                .is_some_and(|(previous, incoming)| previous.matches(incoming))
        };
        if self
            .files
            .iter()
            .any(|tile| tile.path != path && matches(tile) && tile.path.is_file())
        {
            return false;
        }
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        self.files
            .retain(|tile| tile.path != path && !matches(tile));
        let kind = path
            .extension()
            .and_then(|extension| extension.to_str())
            .filter(|extension| !extension.is_empty())
            .map_or_else(
                || "▤".into(),
                |extension| extension.chars().take(3).collect::<String>().to_uppercase(),
            );
        self.files.push_front(FileTile {
            path: path.clone(),
            name,
            preview,
            kind,
            screenshot: fingerprint,
            managed: !screenshot,
        });
        if screenshot {
            let mut automatic = 0;
            self.files.retain(|tile| {
                if tile.managed {
                    return true;
                }
                automatic += 1;
                automatic <= shelf::CAPACITY
            });
        }
        if screenshot {
            self.mascot.react(Reaction::Toast);
            self.toast = Some((Instant::now() + Duration::from_millis(2500), path));
            unsafe {
                SetTimer(hwnd, TOAST_TIMER, 2500, None);
            }
        }
        true
    }

    fn shelf_notice(&mut self, message: &'static str) {
        self.shelf_notice = Some((Instant::now() + Duration::from_secs(4), message));
    }

    unsafe fn refresh_feeds(&mut self, hwnd: HWND) -> bool {
        let mut changed = false;
        if self
            .shelf_notice
            .is_some_and(|(until, _)| Instant::now() >= until)
        {
            self.shelf_notice = None;
            changed = true;
        }
        while let Ok(event) = self.imports.events.try_recv() {
            match event {
                shelf::ImportEvent::File {
                    path,
                    preview,
                    source,
                } if path.is_file() => {
                    if let Some(source) = source {
                        if source != path && !source.exists() {
                            self.files.retain(|tile| tile.path != source);
                        }
                        self.mascot.react(Reaction::Drop);
                    }
                    changed |= unsafe { self.insert(hwnd, path, preview, false) };
                }
                shelf::ImportEvent::File { .. } => {}
                shelf::ImportEvent::Notice(message) => {
                    self.shelf_notice(message);
                    changed = true;
                }
            }
        }
        let next = self.media.tracks.try_iter().last();
        if let Some(next) = next {
            if let Some(track) = &next
                && track.playing
                && !self.track.as_ref().is_some_and(|previous| {
                    previous.playing
                        && previous.source == track.source
                        && previous.title == track.title
                })
            {
                self.mascot.react(Reaction::Media);
            }
            if next.as_ref().and_then(|track| track.cover.as_ref())
                != self.track.as_ref().and_then(|track| track.cover.as_ref())
            {
                self.cover = next
                    .as_ref()
                    .and_then(|track| track.cover.as_deref())
                    .and_then(|bytes| unsafe { Image::from_bytes(bytes) });
            }
            self.track = next;
            changed = true;
        }
        while let Ok((path, bytes)) = self.screenshots.screenshots.try_recv() {
            if path.is_file() {
                changed |= unsafe { self.insert(hwnd, path, bytes, true) };
            }
        }
        changed
    }

    unsafe fn sync_equalizer(&mut self, hwnd: HWND) {
        let wanted = self.visible
            && self.motion
            && (!self.mascot.enabled || self.mascot.sleeping)
            && self.playing()
            && self.toast.is_none()
            && self.volume_overlay.is_none()
            && !self.timer.running()
            && self.target == 0.0;
        let wanted = wanted && self.thin_target == 0.0 && !self.position.held();
        if self.equalizer != wanted {
            self.equalizer = wanted;
            unsafe {
                if wanted {
                    SetCoalescableTimer(hwnd, EQ_TIMER, 65, None, 8);
                } else {
                    KillTimer(hwnd, EQ_TIMER);
                }
            }
        }
    }

    unsafe fn refresh_visibility(&mut self, hwnd: HWND) -> bool {
        let wanted = !self.manually_hidden && !self.game_hidden;
        if wanted == self.visible {
            return true;
        }
        if wanted {
            self.thin = unit(self.covered && self.config.hide_to_tongue);
            self.thin_target = self.thin;
            if !unsafe { self.draw(hwnd) } {
                return false;
            }
            self.visible = true;
            unsafe {
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                raise_notch(hwnd);
                self.aim(hwnd);
            }
        } else {
            self.visible = false;
            self.file_near = false;
            self.output_open = false;
            self.extra_height = 0.0;
            self.reset_shelf_view();
            self.position
                .resize((self.monitor.right - self.monitor.left) as f32 / self.scale);
            self.expanded = false;
            self.dismiss_on_leave = false;
            self.far_since = None;
            self.brightness_drag = false;
            self.drag = None;
            self.press = None;
            self.queued_drag = None;
            self.drag_preview = None;
            self.receiving = false;
            self.receiving_level = 0.0;
            self.hovered = None;
            self.pointer = None;
            self.fade_level = 0.0;
            self.fading_tile = None;
            self.frame = None;
            self.opening = 0.0;
            self.target = 0.0;
            self.velocity = 0.0;
            unsafe {
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
                ShowWindow(hwnd, SW_HIDE);
                self.sync_equalizer(hwnd);
            }
        }
        true
    }

    fn refresh_foreground(&mut self, hwnd: HWND) {
        let previous = self.foreground.reading();
        let active = self.foreground.read(hwnd, &self.monitor);
        keep_until_stable(&mut self.covered, &mut self.uncovered_since, active.covered);
        keep_until_stable(
            &mut self.game_hidden,
            &mut self.game_ended_since,
            active.game,
        );
        if self.visible && !self.game_hidden && previous != active {
            unsafe { raise_notch(hwnd) };
        }
    }

    unsafe fn aim(&mut self, hwnd: HWND) {
        if self
            .drag_preview
            .as_ref()
            .is_some_and(DragPreview::finished)
        {
            self.drag_preview = None;
        }
        let mut cursor = POINT::default();
        let previous_hover = self.hovered;
        let previous_pointer = self.pointer;
        self.hovered = None;
        self.pointer = None;
        let mut file_near = false;
        let has_cursor = unsafe { GetCursorPos(&mut cursor) } != 0;
        let over_compact = if has_cursor {
            let notch = self.notch();
            let x = notch.local_x((cursor.x - self.origin.x) as f32 / self.scale);
            let y = (cursor.y - self.origin.y - TOP_OVERDRAW) as f32 / self.scale;
            if self.opening >= 0.96 && self.thin == 0.0 && self.panel_hit(cursor.x, cursor.y) {
                self.pointer = Some((x, y));
                if self.tab == Tab::Shelf {
                    self.hovered = self.shelf_layout().tile_at(x, y).map(|hit| hit.0);
                }
            }
            let dx = (x - WIDTH * 0.5).abs();
            file_near = !self.outgoing
                && unsafe { GetAsyncKeyState(VK_LBUTTON as i32) } < 0
                && dx < 120.0
                && (0.0..=36.0).contains(&y)
                && self.press.is_none()
                && self.drag.is_none()
                && !self.brightness_drag
                && !self.position.held();
            if self.thin_target > 0.0 {
                // Use the tongue as the entry zone, even during its animation.
                let tongue = Notch { thin: 1.0, ..notch };
                let (width, height) = tongue.dimensions(0.0, 0.0);
                dx <= width * 0.5
                    && (0.0..=height).contains(&y)
                    && self.panel_hit(cursor.x, cursor.y)
            } else {
                let compact = Notch { thin: 0.0, ..notch };
                let (width, height) = compact.dimensions(0.0, self.idle_level);
                dx <= width * 0.5 && (0.0..=height + 2.0).contains(&y)
            }
        } else {
            false
        };
        let interacting = self.receiving
            || self.outgoing
            || self.drag_preview.is_some()
            || self.press.is_some()
            || self.drag.is_some()
            || self.brightness_drag;
        let far_below = has_cursor
            && (cursor.y - self.monitor.top) as f32 / self.scale
                > OPEN_HEIGHT + self.extra_height.max(self.target_extra_height()) + 36.0;
        if self.expanded
            && !self.dismiss_on_leave
            && has_cursor
            && self.panel_hit(cursor.x, cursor.y)
        {
            self.dismiss_on_leave = true;
        }
        if self.expanded
            && self.dismiss_on_leave
            && far_below
            && !interacting
            && !self.position.held()
        {
            if self.far_since.get_or_insert_with(Instant::now).elapsed() >= FAR_DISMISS_DELAY {
                self.expanded = false;
                self.far_since = None;
            }
        } else {
            self.far_since = None;
        }
        let open = self.expanded || interacting;
        if !open || self.tab != Tab::Shelf {
            self.reset_shelf_view();
        }
        if !open || self.tab != Tab::Media {
            self.output_open = false;
        }
        let target = if self.position.held() {
            self.target
        } else {
            unit(open)
        };
        if target != self.target && open {
            unsafe {
                raise_notch(hwnd);
                self.refresh_audio();
            }
            if self.tab == Tab::Remote {
                self.refresh_remote();
            } else if self.tab == Tab::Media {
                self.refresh_output();
            }
        }
        self.target = target;
        self.file_near = file_near;
        self.thin_target = unit(
            self.config.hide_to_tongue
                && self.covered
                && !open
                && !over_compact
                && !file_near
                && !self.position.held(),
        );
        unsafe {
            self.sync_equalizer(hwnd);
        }
        let idle = self.idle_target();
        let extra_height = self.target_extra_height();
        let shape_changed = self.opening != target
            || self.idle_level != idle
            || self.thin != self.thin_target
            || self.extra_height != extra_height;
        if !self.motion && shape_changed {
            self.opening = target;
            self.idle_level = idle;
            self.thin = self.thin_target;
            self.extra_height = extra_height;
            self.velocity = 0.0;
        }
        let effects =
            self.receiving_level != unit(self.receiving) || self.fade_level != unit(self.outgoing);
        let now = Instant::now();
        let previous_eyes = self.mascot.eyes;
        let eyes_moving = self.update_eyes(has_cursor.then_some(cursor), now, 0.0);
        let hover_changed = previous_hover != self.hovered || previous_pointer != self.pointer;
        if self.frame.is_none()
            && ((self.motion && shape_changed)
                || effects
                || eyes_moving
                || hover_changed
                || self.position.held()
                || self.position.animating())
            && self.visible
        {
            if self.motion {
                self.velocity = (target - self.opening) * 5.0;
            }
            self.frame = Some(now);
            self.request_frame();
        }
        if !self.motion && (shape_changed || previous_eyes != self.mascot.eyes) {
            unsafe {
                self.draw(hwnd);
            }
        }
    }

    fn update_eyes(&mut self, cursor: Option<POINT>, now: Instant, dt: f32) -> bool {
        if !self.visible || !self.mascot.enabled || (self.thin_target == 1.0 && self.thin >= 0.4) {
            return false;
        }
        let notch = self.notch();
        let offset = cursor.map(|cursor| {
            let x = notch.local_x((cursor.x - self.origin.x) as f32 / self.scale);
            let y = (cursor.y - self.monitor.top) as f32 / self.scale;
            (x - Eyes::center(self.opening, self.idle_level), y - 16.0)
        });
        self.mascot.update(
            now,
            dt,
            self.motion,
            mascot::Input {
                offset,
                file: self.receiving || self.file_near,
                drag_speed: self.position.drag_speed(),
                low_battery: self.battery.is_some_and(|(level, _)| level < 15),
                music_phase: self.playing().then_some(self.phase),
            },
        )
    }

    fn request_frame(&mut self) {
        if !self.frame_pending {
            self.frame_pending = self.frames.next();
        }
    }

    unsafe fn animate(&mut self, hwnd: HWND) {
        let Some(previous) = self.frame else {
            return;
        };
        let now = Instant::now();
        let dt = now.duration_since(previous).as_secs_f32().min(0.10);
        self.frame = Some(now);

        if self.position.held() {
            if unsafe { GetAsyncKeyState(VK_LBUTTON as i32) } >= 0 {
                unsafe { self.release(hwnd) };
            } else {
                self.update_position();
            }
        }
        self.position.step(dt, self.motion);
        self.thin = approach(self.thin, self.thin_target, dt);

        // Critically damped spring. Preserve velocity when the pointer
        // reverses the target so the silhouette changes direction smoothly.
        const SPEED: f32 = 22.0;
        let offset = self.opening - self.target;
        let impulse = self.velocity + SPEED * offset;
        let decay = (-SPEED * dt).exp();
        let next = (offset + impulse * dt) * decay;
        self.velocity = (self.velocity - SPEED * impulse * dt) * decay;
        self.opening = (self.target + next).clamp(0.0, 1.0);
        let idle = self.idle_target();
        self.idle_level = approach(self.idle_level, idle, dt);
        let extra_height = self.target_extra_height();
        self.extra_height = approach(self.extra_height, extra_height, dt);
        if self.mascot.enabled && self.playing() {
            self.phase = (self.phase + dt * 8.6) % std::f32::consts::TAU;
        }
        let shape_done = next.abs() < 0.002 && self.velocity.abs() < 0.05;
        if shape_done {
            self.opening = self.target;
            self.velocity = 0.0;
        }
        let receive = unit(self.receiving);
        let fade = unit(self.outgoing);
        self.receiving_level = approach(self.receiving_level, receive, dt);
        self.fade_level = approach(self.fade_level, fade, dt);
        let mut cursor = POINT::default();
        let has_cursor = self.mascot.enabled && unsafe { GetCursorPos(&mut cursor) } != 0;
        let eyes_moving = self.update_eyes(has_cursor.then_some(cursor), now, dt);
        if fade == 0.0 && self.fade_level == 0.0 {
            self.fading_tile = None;
        }
        if shape_done
            && !eyes_moving
            && self.thin == self.thin_target
            && !self.position.held()
            && !self.position.animating()
            && self.idle_level == idle
            && self.extra_height == extra_height
            && self.receiving_level == receive
            && self.fade_level == fade
        {
            self.frame = None;
        }
        unsafe { self.draw(hwnd) };
        if self.frame.is_some() {
            self.request_frame();
        }
    }

    fn update_position(&mut self) {
        let mut cursor = POINT::default();
        if unsafe { GetCursorPos(&mut cursor) } != 0 {
            match self.position.update(
                (cursor.x - self.origin.x) as f32 / self.scale,
                (cursor.y - self.monitor.top) as f32 / self.scale,
                unsafe { GetAsyncKeyState(VK_MENU as i32) } < 0,
            ) {
                position::DragMotion::Snap => self.mascot.react(Reaction::Snap),
                position::DragMotion::Shake => self.mascot.react(Reaction::Dizzy),
                position::DragMotion::None => {}
            }
        }
    }
    unsafe fn microphone(&self) -> Option<IAudioEndpointVolume> {
        unsafe {
            self.enumerator
                .as_ref()?
                .GetDefaultAudioEndpoint(eCapture, eConsole)
                .ok()?
                .Activate(CLSCTX_ALL, None)
                .ok()
        }
    }

    fn refresh_remote(&mut self) {
        self.usage.sample();
        self.dark = controls::dark_theme();
        self.icons = controls::icons_visible();
        self.mic = unsafe {
            self.microphone()
                .and_then(|endpoint| endpoint.GetMute().ok().map(|mute| mute.as_bool()))
        };
        if !self.brightness_pending
            && !self.brightness_drag
            && self
                .brightness_sample
                .is_none_or(|sample| sample.elapsed() >= Duration::from_secs(15))
        {
            self.brightness_pending = true;
            self.brightness_sample = Some(Instant::now());
            self.brightness.refresh();
        }
    }

    unsafe fn toggle_remote(&mut self, index: usize) {
        match index {
            0 => {
                if controls::keep_awake(!self.awake) {
                    self.awake = !self.awake;
                }
            }
            1 => {
                if controls::set_dark_theme(!self.dark) {
                    self.dark = !self.dark;
                }
            }
            2 => {
                if let Some(endpoint) = unsafe { self.microphone() } {
                    if let Ok(muted) = unsafe { endpoint.GetMute() } {
                        let next = !muted.as_bool();
                        if unsafe { endpoint.SetMute(next, null()) }.is_ok() {
                            self.mic = Some(next);
                        }
                    }
                }
            }
            3 => {
                if let Some(visible) = controls::icons_visible() {
                    if controls::set_icons_visible(!visible) {
                        self.icons = Some(!visible);
                    }
                }
            }
            _ => {}
        }
    }

    unsafe fn apply_volume(
        &mut self,
        endpoint: &IAudioEndpointVolume,
        volume: f32,
        unmute: bool,
    ) -> bool {
        unsafe {
            if endpoint.SetMasterVolumeLevelScalar(volume, null()).is_err() {
                return false;
            }
            let mut muted = endpoint.GetMute().ok().is_some_and(|value| value.as_bool());
            if muted && unmute && volume > 0.0 && endpoint.SetMute(false, null()).is_ok() {
                muted = false;
            }
            self.audio = Some((volume, muted));
            true
        }
    }

    unsafe fn set_volume(&mut self, x: f32) {
        if let Some(endpoint) = self.drag.clone() {
            let (left, width, _) = volume_track(self.tab);
            unsafe {
                self.apply_volume(&endpoint, ((x - left) / width).clamp(0.0, 1.0), true);
            }
        }
    }

    fn set_brightness(&mut self, x: f32) {
        self.brightness_value = Some(
            (((x - CONTROL_TRACK_X) / CONTROL_TRACK_WIDTH).clamp(0.0, 1.0) * 100.0).round() as u8,
        );
    }

    fn commit_brightness(&mut self) {
        if std::mem::take(&mut self.brightness_drag) {
            if let Some(value) = self.brightness_value {
                self.brightness_pending = true;
                self.brightness_sample = Some(Instant::now());
                self.brightness.set(value);
            }
        }
    }

    unsafe fn wheel(&mut self, hwnd: HWND, delta: i32) {
        if !self.wheel_ready() {
            return;
        }
        self.scroll_delta += delta;
        let steps = self.scroll_delta / 120;
        self.scroll_delta %= 120;
        if steps != 0 {
            if let Some(endpoint) = unsafe { self.endpoint() } {
                if let Ok(current) = unsafe { endpoint.GetMasterVolumeLevelScalar() } {
                    let level = (current + steps as f32 * 0.02).clamp(0.0, 1.0);
                    if unsafe { self.apply_volume(&endpoint, level, steps > 0) } {
                        let shown = if self.audio.is_some_and(|(_, muted)| muted) {
                            0.0
                        } else {
                            level
                        };
                        self.volume_overlay =
                            Some((Instant::now() + Duration::from_millis(1100), shown));
                        unsafe {
                            SetTimer(hwnd, VOLUME_TIMER, 1100, None);
                        }
                    }
                }
            }
        }
        unsafe {
            self.aim(hwnd);
            self.draw(hwnd);
        }
    }

    fn wheel_ready(&self) -> bool {
        self.visible
            && self.thin_target == 0.0
            && !self.position.held()
            && self.target == 0.0
            && !self.receiving
            && !self.outgoing
            && self.drag.is_none()
            && !self.brightness_drag
    }

    fn wheel_at(&self, x: i32, y: i32) -> bool {
        let notch = self.notch();
        let (width, height) = notch.dimensions(0.0, self.idle_level);
        let local_x = notch.local_x((x - self.origin.x) as f32 / self.scale);
        self.wheel_ready()
            && (local_x - WIDTH * 0.5).abs() <= width * 0.5
            && (y - self.monitor.top) as f32 <= height * self.scale
            && self.panel_hit(x, y)
    }

    unsafe fn click(&mut self, hwnd: HWND, pointer: f32, x: f32, y: f32) {
        let expanded = self.opening >= 0.96 && self.thin == 0.0;
        if expanded && gear_at(x, y) {
            if self.tab == Tab::Settings {
                self.select_tab(self.previous_tab);
            } else {
                self.previous_tab = self.tab;
                self.tab = Tab::Settings;
            }
        } else if let Some(tab) = expanded.then(|| tab_at(x, y)).flatten() {
            self.select_tab(tab);
        } else if y < 35.0 {
            self.position.begin(pointer, y);
            unsafe { SetCapture(hwnd) };
        } else if expanded {
            match self.tab {
                Tab::Media => unsafe {
                    self.click_media(hwnd, x, y);
                },
                Tab::Shelf => unsafe {
                    self.click_shelf(hwnd, x, y);
                },
                Tab::Remote => unsafe {
                    self.click_remote(hwnd, x, y);
                },
                Tab::Focus => self.click_focus(x, y),
                Tab::Settings => {
                    if let Some(setting) = setting_at(x, y) {
                        unsafe { self.change_setting(hwnd, setting) };
                    }
                }
            }
        }
        unsafe {
            self.aim(hwnd);
            self.draw(hwnd);
        }
    }

    fn select_tab(&mut self, tab: Tab) {
        if self.tab != tab {
            if tab == Tab::Remote {
                self.refresh_remote();
            } else if tab == Tab::Media {
                self.refresh_output();
            }
            self.tab = tab;
        }
    }

    fn persist_config(&mut self, next: config::Config) -> bool {
        if next.save().is_err() {
            self.settings_error = Some("Не удалось сохранить настройки");
            return false;
        }
        self.config = next;
        self.settings_error = None;
        true
    }

    unsafe fn change_setting(&mut self, hwnd: HWND, setting: Setting) {
        let mut next = self.config;
        match setting {
            Setting::Autostart => {
                next.autostart = !next.autostart;
                if !controls::set_autostart(next.autostart) {
                    self.settings_error = Some("Не удалось изменить автозапуск");
                    return;
                }
            }
            Setting::Mascot => next.live_emotions = !next.live_emotions,
            Setting::Tongue => next.hide_to_tongue = !next.hide_to_tongue,
            Setting::Center => next.x = 0.5,
            Setting::Update => {
                self.updater.click();
                return;
            }
            Setting::Exit => {
                unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                return;
            }
        }
        if self.persist_config(next) {
            match setting {
                Setting::Mascot => self.mascot = Mascot::new(next.live_emotions),
                Setting::Center => self.position.restore(next.x),
                _ => {}
            }
        } else if setting == Setting::Autostart {
            let _ = controls::set_autostart(self.config.autostart);
        }
    }

    unsafe fn start_volume(&mut self, hwnd: HWND, x: f32) {
        self.drag = unsafe { self.endpoint() };
        if self.drag.is_some() {
            unsafe {
                SetCapture(hwnd);
                self.set_volume(x);
            }
        }
    }

    unsafe fn click_media(&mut self, hwnd: HWND, x: f32, y: f32) {
        let (left, width, volume) = volume_track(Tab::Media);
        if (volume - 10.0..=volume + 10.0).contains(&y)
            && (left - 5.0..=left + width + 5.0).contains(&x)
        {
            unsafe { self.start_volume(hwnd, x) };
        } else if mute_at(x, y) {
            if let Some(endpoint) = unsafe { self.endpoint() }
                && let Ok(muted) = unsafe { endpoint.GetMute() }
            {
                let _ = unsafe { endpoint.SetMute(!muted.as_bool(), null()) };
                unsafe { self.refresh_audio() };
            }
        } else if output_at(x, y) && self.output.available {
            self.output_open = !self.output_open;
            self.output_offset = 0;
            self.output_scroll_delta = 0;
            self.output_error = None;
            self.refresh_output();
            let rows = self.output_rows();
            if rows > 0
                && let Some(current) = self.output.current.as_deref()
            {
                let index = self
                    .output
                    .devices
                    .iter()
                    .position(|device| device.id == current)
                    .unwrap_or(0);
                self.output_offset = index.saturating_sub(rows - 1);
            }
        } else if let Some(row) = output_row_at(x, y, self.output_rows())
            && let Some(device) = self.output.devices.get(self.output_offset + row)
        {
            let switched = self.output.current.as_deref() == Some(&device.id)
                || self
                    .enumerator
                    .as_ref()
                    .and_then(|enumerator| audio::select(enumerator, &device.id))
                    .is_some();
            self.output_error = (!switched).then(|| Instant::now() + Duration::from_secs(2));
            if switched {
                self.output_open = false;
                unsafe { self.refresh_audio() };
            }
            self.refresh_output();
        } else if self.track.is_some()
            && let Some(command) = media_at(x, y)
        {
            let _ = self.media.commands.send(command);
        }
    }

    unsafe fn click_shelf(&mut self, hwnd: HWND, x: f32, y: f32) {
        if self.receiving || self.outgoing {
            return;
        }
        let layout = self.shelf_layout();
        if let Some(action) = layout.action_at(x, y) {
            if self.shelf_notice.is_some()
                && matches!(action, ShelfAction::ClearFiles | ShelfAction::ToggleMore)
            {
                return;
            }
            match action {
                ShelfAction::ClearFiles => {
                    self.files.retain(|tile| {
                        tile.managed && tile.path.is_file() && shelf::archive(&tile.path).is_err()
                    });
                    if !self.files.is_empty() {
                        self.shelf_notice("Часть файлов осталась на полке");
                    }
                    self.toast = None;
                    self.copied = None;
                    self.shelf_page = 0;
                    self.shelf_expanded = false;
                    unsafe { KillTimer(hwnd, TOAST_TIMER) };
                }
                ShelfAction::ToggleMore => {
                    self.shelf_expanded = !self.shelf_expanded;
                    self.shelf_page = 0;
                }
                ShelfAction::ToggleHistory => {
                    self.history_open = !self.history_open;
                    self.shelf_page = 0;
                }
                ShelfAction::ClearHistory => {
                    if !self.history.is_empty() {
                        self.history.clear();
                        self.history_copied = None;
                        self.clipboard_seen = unsafe { GetClipboardSequenceNumber() };
                    }
                }
                ShelfAction::Previous => self.shelf_page = layout.page() - 1,
                ShelfAction::Next => self.shelf_page = layout.page() + 1,
            }
        } else if let Some((tile, remove)) = layout.tile_at(x, y) {
            if remove {
                let file = &self.files[tile];
                if !file.managed || !file.path.is_file() || shelf::archive(&file.path).is_ok() {
                    self.files.remove(tile);
                } else {
                    self.shelf_notice("Не удалось убрать файл");
                }
                self.hovered = None;
                self.shelf_page = self.shelf_layout().page();
            } else if let Some(file) = self.files.get(tile) {
                self.press = Some(Press {
                    item: DragItem::File(file.path.clone()),
                    x,
                    y,
                });
                unsafe {
                    SetCapture(hwnd);
                }
            }
        } else if self.history_open
            && let Some(index) = history_at(x, y, self.history.len())
        {
            self.press = Some(Press {
                item: DragItem::Text(self.history[index].text.clone()),
                x,
                y,
            });
            unsafe { SetCapture(hwnd) };
        }
    }

    unsafe fn click_remote(&mut self, hwnd: HWND, x: f32, y: f32) {
        if let Some(index) = toggle_at(x, y) {
            unsafe {
                self.toggle_remote(index);
            }
        } else if (CONTROL_TRACK_X - 5.0..=CONTROL_TRACK_X + CONTROL_TRACK_WIDTH + 5.0).contains(&x)
        {
            if (61.0..=80.0).contains(&y) {
                unsafe {
                    self.start_volume(hwnd, x);
                }
            } else if (BRIGHTNESS_Y - 10.0..=BRIGHTNESS_Y + 10.0).contains(&y)
                && self.brightness_value.is_some()
                && !self.brightness_pending
            {
                self.brightness_drag = true;
                unsafe {
                    SetCapture(hwnd);
                }
                self.set_brightness(x);
            }
        }
    }

    fn click_focus(&mut self, x: f32, y: f32) {
        if let Some(preset) = preset_at(x, y) {
            self.timer.set(preset);
        } else if let Some(start) = focus_action(x, y) {
            if start {
                self.timer.toggle();
            } else {
                self.timer.reset();
            }
        }
    }

    unsafe fn move_press(&mut self, hwnd: HWND, x: f32, y: f32) {
        if self
            .press
            .as_ref()
            .is_some_and(|press| (x - press.x).hypot(y - press.y) >= 5.0)
        {
            self.queued_drag = self.press.take().map(|press| press.item);
            unsafe {
                PostMessageW(hwnd, DRAG_OUT, 0, 0);
            }
        }
    }

    unsafe fn release(&mut self, hwnd: HWND) {
        if self.position.held() {
            self.update_position();
            if self.position.finish() {
                self.expanded = !self.expanded;
                self.dismiss_on_leave = self.expanded;
                self.far_since = None;
            } else if self.position.saved() != self.config.x {
                let next = config::Config {
                    x: self.position.saved(),
                    ..self.config
                };
                if !self.persist_config(next) {
                    self.position.restore(self.config.x);
                }
            }
        }
        if let Some(press) = self.press.take() {
            let copied = match &press.item {
                DragItem::File(path) => unsafe { shelf::copy(hwnd, path) },
                DragItem::Text(text) => unsafe { focus::copy(hwnd, text) },
            };
            if copied {
                self.clipboard_seen = unsafe { GetClipboardSequenceNumber() };
                let until = Instant::now() + Duration::from_secs(1);
                match press.item {
                    DragItem::File(path) => self.copied = Some((until, path)),
                    DragItem::Text(text) => {
                        focus::remember(&mut self.history, text);
                        self.history_copied = Some(until);
                    }
                }
                unsafe {
                    SetTimer(hwnd, COPY_TIMER, 1000, None);
                }
            }
            unsafe {
                self.draw(hwnd);
            }
        }
        self.drag = None;
        self.commit_brightness();
        unsafe {
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            self.aim(hwnd);
        }
    }
}

fn unit(value: bool) -> f32 {
    if value { 1.0 } else { 0.0 }
}

fn keep_until_stable(active: &mut bool, inactive_since: &mut Option<Instant>, observed: bool) {
    if observed {
        *active = true;
        *inactive_since = None;
    } else if *active
        && inactive_since.get_or_insert_with(Instant::now).elapsed() >= COVER_RELEASE_DELAY
    {
        // Foreground and fullscreen transitions can briefly report an intermediate window.
        *active = false;
        *inactive_since = None;
    }
}

fn user_idle() -> bool {
    let mut input = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    unsafe {
        GetLastInputInfo(&mut input) != 0
            && (GetTickCount().wrapping_sub(input.dwTime) as i32) >= 180_000
    }
}

fn approach(value: f32, target: f32, dt: f32) -> f32 {
    if (value - target).abs() < 0.006 {
        target
    } else {
        target + (value - target) * (-19.0 * dt).exp()
    }
}

fn dragging_out() -> bool {
    APP.with(|app| {
        app.try_borrow()
            .ok()
            .and_then(|state| state.as_ref().map(|app| app.outgoing))
            .unwrap_or(false)
    })
}

fn hit_test(x: i32, y: i32) -> Option<bool> {
    APP.with(|state| {
        let state = state.try_borrow().ok()?;
        let app = state.as_ref()?;
        Some(app.panel_hit(x, y))
    })
}

fn drag_in_area(x: i32, y: i32) -> bool {
    hit_test(x, y).unwrap_or(false)
}

unsafe extern "system" fn mouse_hook(code: i32, event: WPARAM, data: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 && data != 0 {
            let message = event as u32;
            let mouse = &*(data as *const MSLLHOOKSTRUCT);
            let action = match message {
                WM_MOUSEWHEEL | WM_LBUTTONDOWN | WM_RBUTTONDOWN => APP.with(|state| {
                    let state = state.try_borrow().ok()?;
                    let app = state.as_ref()?;
                    if message == WM_MOUSEWHEEL {
                        if app.output_wheel_at(mouse.pt.x, mouse.pt.y) {
                            Some(OUTPUT_SCROLL)
                        } else {
                            app.wheel_at(mouse.pt.x, mouse.pt.y).then_some(WHEEL_VOLUME)
                        }
                    } else {
                        (app.expanded && !app.panel_hit(mouse.pt.x, mouse.pt.y)).then_some(DISMISS)
                    }
                }),
                _ => None,
            };
            if let Some(action) = action {
                let window = FindWindowW(CLASS, null());
                if !window.is_null() {
                    let sent =
                        PostMessageW(window, action, 0, (mouse.mouseData >> 16) as i16 as LPARAM);
                    // An outside click must still reach its original window.
                    if matches!(action, WHEEL_VOLUME | OUTPUT_SCROLL) && sent != 0 {
                        return 1;
                    }
                }
            }
        }
        CallNextHookEx(null_mut(), code, event, data)
    }
}

fn drag_hover(hwnd: HWND, receiving: bool, copy: bool) {
    APP.with(|state| {
        if let Ok(mut state) = state.try_borrow_mut() {
            if let Some(app) = state.as_mut() {
                if app.receiving == receiving && app.receiving_copy == copy {
                    return;
                }
                app.receiving = receiving;
                app.receiving_copy = copy;
                if receiving {
                    app.tab = Tab::Shelf;
                }
                unsafe {
                    app.aim(hwnd);
                    app.draw(hwnd);
                }
            }
        }
    });
}

fn drop_files(hwnd: HWND, paths: Vec<PathBuf>, copy: bool) -> bool {
    APP.with(|state| {
        if let Ok(mut state) = state.try_borrow_mut() {
            if let Some(app) = state.as_mut() {
                let queued = !paths.is_empty() && app.imports.enqueue(paths, copy);
                app.tab = Tab::Shelf;
                app.expanded = true;
                app.dismiss_on_leave = true;
                app.far_since = None;
                if !queued {
                    app.shelf_notice("Не удалось добавить файлы");
                }
                unsafe {
                    app.aim(hwnd);
                    app.draw(hwnd);
                }
                return queued;
            }
        }
        false
    })
}

unsafe fn drag_out(hwnd: HWND) {
    let item = APP.with(|state| {
        let mut state = state.try_borrow_mut().ok()?;
        let app = state.as_mut()?;
        let item = app.queued_drag.take()?;
        app.drag_preview = match &item {
            DragItem::File(path) => app.file_preview_bounds(path).and_then(|bounds| {
                let image = app
                    .files
                    .iter()
                    .find(|file| file.path == *path)?
                    .preview
                    .as_ref()?;
                unsafe { DragPreview::new(image, bounds, app.scale, app.motion) }
            }),
            DragItem::Text(_) => None,
        };
        app.outgoing = true;
        app.fading_tile = match &item {
            DragItem::File(path) => Some(path.clone()),
            DragItem::Text(_) => None,
        };
        unsafe {
            app.aim(hwnd);
            app.draw(hwnd);
        }
        Some(item)
    });
    if let Some(item) = item {
        let dropped = unsafe {
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            if GetAsyncKeyState(VK_LBUTTON as i32) < 0 {
                let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_TRANSPARENT as isize);
                let dropped = match &item {
                    DragItem::File(path) => shelf::drag_out(path),
                    DragItem::Text(text) => {
                        shelf::drag_text(text);
                        false
                    }
                };
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
                dropped
            } else {
                false
            }
        };
        APP.with(|state| {
            if let Ok(mut state) = state.try_borrow_mut() {
                if let Some(app) = state.as_mut() {
                    app.outgoing = false;
                    let return_bounds = match &item {
                        DragItem::File(path) if !dropped => app.file_preview_bounds(path),
                        _ => None,
                    };
                    if !app
                        .drag_preview
                        .as_ref()
                        .zip(return_bounds)
                        .is_some_and(|(preview, bounds)| preview.return_to(bounds))
                    {
                        app.drag_preview = None;
                    }
                    unsafe {
                        app.aim(hwnd);
                    }
                }
            }
        });
    }
}

unsafe fn animations_enabled() -> bool {
    let mut enabled: i32 = 1;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        );
    }
    enabled != 0
}
unsafe fn placement(hwnd: HWND) -> Option<(Surface, RECT, POINT, f32)> {
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        let origin = POINT {
            x: info.rcMonitor.left,
            y: info.rcMonitor.top - TOP_OVERDRAW,
        };
        let width = info.rcMonitor.right - info.rcMonitor.left;
        Some((Surface::new(scale, width)?, info.rcMonitor, origin, scale))
    }
}

unsafe fn raise_notch(hwnd: HWND) {
    unsafe {
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }
}

unsafe fn small_app_icon(instance: HINSTANCE) -> HICON {
    unsafe {
        LoadImageW(
            instance,
            APP_ICON,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_SHARED,
        )
        .cast()
    }
}

unsafe fn tray(hwnd: HWND, action: NOTIFY_ICON_MESSAGE) -> bool {
    let icon = if action == NIM_ADD {
        unsafe { small_app_icon(GetModuleHandleW(null())) }
    } else {
        null_mut()
    };
    let mut info = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: TRAY,
        hIcon: icon,
        ..Default::default()
    };
    for (slot, unit) in info.szTip.iter_mut().zip("DesktopNotch".encode_utf16()) {
        *slot = unit;
    }
    unsafe { Shell_NotifyIconW(action, &info) != 0 }
}

unsafe fn tray_menu(hwnd: HWND, app: &mut Island) {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let toggle = if app.manually_hidden {
            w!("Показать островок")
        } else {
            w!("Скрыть островок")
        };
        AppendMenuW(menu, MF_STRING, 1, toggle);
        AppendMenuW(
            menu,
            MF_STRING
                | if app.config.autostart {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                },
            3,
            w!("Автозапуск с Windows"),
        );
        AppendMenuW(
            menu,
            MF_STRING
                | if app.config.live_emotions {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                },
            4,
            w!("Живые эмоции"),
        );
        AppendMenuW(menu, MF_STRING, 2, w!("Выход"));
        AppendMenuW(menu, MF_STRING, 5, w!("Открыть папку полки"));
        let mut cursor = POINT::default();
        GetCursorPos(&mut cursor);
        SetForegroundWindow(hwnd);
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            cursor.x,
            cursor.y,
            0,
            hwnd,
            null(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        match command {
            1 => {
                app.manually_hidden = !app.manually_hidden;
                app.refresh_visibility(hwnd);
            }
            2 => {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
            5 => {
                if let Ok(folder) = shelf::storage_path() {
                    ShellExecuteW(
                        hwnd,
                        w!("open"),
                        shelf::wide(&folder).as_ptr(),
                        null(),
                        null(),
                        SW_SHOWNORMAL,
                    );
                }
            }
            3 | 4 => {
                app.change_setting(
                    hwnd,
                    if command == 3 {
                        Setting::Autostart
                    } else {
                        Setting::Mascot
                    },
                );
                if app.visible {
                    app.aim(hwnd);
                    app.draw(hwnd);
                }
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn window(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_DESTROY => {
                UnregisterHotKey(hwnd, TOGGLE_HOTKEY);
                shelf::revoke(hwnd);
                RemoveClipboardFormatListener(hwnd);
                controls::keep_awake(false);
                tray(hwnd, NIM_DELETE);
                PostQuitMessage(0);
                return 0;
            }
            DRAG_OUT => {
                drag_out(hwnd);
                return 0;
            }
            WM_DROPFILES => {
                let drop = wparam as HDROP;
                let paths = shelf::paths(drop);
                DragFinish(drop);
                if !paths.is_empty() {
                    drop_files(hwnd, paths, GetAsyncKeyState(VK_CONTROL as i32) < 0);
                }
                return 0;
            }
            WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
            WM_NCHITTEST => {
                let x = lparam as i16 as i32;
                let y = (lparam >> 16) as i16 as i32;
                if let Some(hit) = hit_test(x, y) {
                    return if hit {
                        HTCLIENT as LRESULT
                    } else {
                        HTTRANSPARENT as LRESULT
                    };
                }
            }
            _ => {}
        }
        let handled = APP.with(|state| {
            let Ok(mut state) = state.try_borrow_mut() else {
                return false;
            };
            let Some(app) = state.as_mut() else {
                return false;
            };
            let pointer = (lparam as i16) as f32 / app.scale;
            let x = app.notch().local_x(pointer);
            let y = (((lparam >> 16) as i16) as i32 - TOP_OVERDRAW) as f32 / app.scale;
            match (message, wparam) {
                (WM_TIMER, STATUS) => {
                    let mut changed = app.refresh_status();
                    let (update_changed, restart) = app.updater.poll();
                    if restart {
                        PostMessageW(hwnd, WM_CLOSE, 0, 0);
                    }
                    changed |= update_changed && app.tab == Tab::Settings;
                    changed |= app.refresh_feeds(hwnd);
                    let timer_was_running = app.timer.running();
                    changed |= app.timer.tick();
                    if timer_was_running && !app.timer.running() {
                        app.mascot.react(Reaction::Timer);
                        changed = true;
                    }
                    if app.visible && app.mascot.enabled {
                        let sleeping = user_idle();
                        changed |= sleeping != app.mascot.sleeping;
                        app.mascot.sleeping = sleeping;
                    }
                    if let Some(value) = app.brightness.changes.try_iter().last() {
                        if !app.brightness_drag {
                            app.brightness_value = value;
                        }
                        app.brightness_pending = false;
                        changed = true;
                    }
                    if app.visible && app.tab == Tab::Remote && app.target > 0.0 {
                        app.refresh_remote();
                        changed = true;
                    }
                    if app.target > 0.0 && app.drag.is_none() {
                        changed |= app.refresh_audio();
                    }
                    if app.visible && app.tab == Tab::Media && app.target > 0.0 {
                        changed |= app.refresh_output();
                        changed |= app
                            .track
                            .as_ref()
                            .is_some_and(|track| track.playing && track.timeline.is_some());
                    }
                    if app
                        .output_error
                        .is_some_and(|until| Instant::now() >= until)
                    {
                        app.output_error = None;
                        changed = true;
                    }
                    if app.visible && changed {
                        app.aim(hwnd);
                        app.draw(hwnd);
                    }
                    app.refresh_visibility(hwnd);
                }
                (WM_TIMER, POINTER) => {
                    app.refresh_foreground(hwnd);
                    app.refresh_visibility(hwnd);
                    if !app.visible {
                        return true;
                    }
                    if (app.drag.is_some() || app.press.is_some() || app.brightness_drag)
                        && GetAsyncKeyState(VK_LBUTTON as i32) >= 0
                    {
                        app.drag = None;
                        app.press = None;
                        app.commit_brightness();
                        if GetCapture() == hwnd {
                            ReleaseCapture();
                        }
                    }
                    app.aim(hwnd);
                }
                (FRAME_TICK, _) => {
                    app.frame_pending = false;
                    if app.visible {
                        app.animate(hwnd);
                    }
                }
                (WM_TIMER, COPY_TIMER) => {
                    let now = Instant::now();
                    if app.copied.as_ref().is_some_and(|(until, _)| *until <= now) {
                        app.copied = None;
                    }
                    if app.history_copied.is_some_and(|until| until <= now) {
                        app.history_copied = None;
                    }
                    if app.copied.is_none() && app.history_copied.is_none() {
                        KillTimer(hwnd, COPY_TIMER);
                    } else {
                        SetTimer(hwnd, COPY_TIMER, 75, None);
                    }
                    if app.visible {
                        app.draw(hwnd);
                    }
                }
                (WM_TIMER, VOLUME_TIMER) => {
                    if app
                        .volume_overlay
                        .is_some_and(|(until, _)| until <= Instant::now())
                    {
                        app.volume_overlay = None;
                        KillTimer(hwnd, VOLUME_TIMER);
                        if app.visible {
                            app.aim(hwnd);
                            app.draw(hwnd);
                        }
                    }
                }
                (WHEEL_VOLUME, _) => app.wheel(hwnd, lparam as i32),
                (OUTPUT_SCROLL, _) => {
                    if app.scroll_output(lparam as i32) {
                        app.draw(hwnd);
                    }
                }
                (DISMISS, _) => {
                    app.expanded = false;
                    app.far_since = None;
                    app.aim(hwnd);
                }
                (WM_HOTKEY, id) if id == TOGGLE_HOTKEY as usize => {
                    app.refresh_foreground(hwnd);
                    if !app.game_hidden {
                        app.manually_hidden = false;
                        app.expanded = !app.expanded;
                        // Keyboard opening remains available until the cursor visits the panel.
                        app.dismiss_on_leave = false;
                        app.far_since = None;
                    }
                    let was_visible = app.visible;
                    app.refresh_visibility(hwnd);
                    if was_visible && app.visible {
                        app.aim(hwnd);
                    }
                }
                (WM_MOUSEWHEEL, _)
                    if app.output_wheel_at(lparam as i16 as i32, (lparam >> 16) as i16 as i32) =>
                {
                    if app.scroll_output((wparam >> 16) as i16 as i32) {
                        app.draw(hwnd);
                    }
                }
                (WM_MOUSEWHEEL, _)
                    if app.wheel_at(lparam as i16 as i32, (lparam >> 16) as i16 as i32) =>
                {
                    app.wheel(hwnd, (wparam >> 16) as i16 as i32)
                }
                (WM_TIMER, EQ_TIMER) if app.visible => {
                    if app.frame.is_none() {
                        app.phase = (app.phase + 0.56) % std::f32::consts::TAU;
                        app.draw(hwnd);
                    }
                }
                (WM_TIMER, TOAST_TIMER) => {
                    if app
                        .toast
                        .as_ref()
                        .is_some_and(|(until, _)| *until <= Instant::now())
                    {
                        KillTimer(hwnd, TOAST_TIMER);
                        app.toast = None;
                        if app.visible {
                            app.aim(hwnd);
                            app.draw(hwnd);
                        }
                    }
                }
                (WM_CLIPBOARDUPDATE, _) => {
                    let sequence = GetClipboardSequenceNumber();
                    if sequence != app.clipboard_seen {
                        if let Some(text) = focus::read(hwnd) {
                            focus::remember(&mut app.history, text);
                            if app.visible && app.tab == Tab::Shelf && app.opening > 0.96 {
                                app.draw(hwnd);
                            }
                        }
                        if let Some(path) = shelf::capture_clipboard(hwnd, sequence) {
                            app.clipboard_seen = sequence;
                            let bytes = shelf::image_bytes(&path);
                            if app.insert(hwnd, path.clone(), bytes, true) {
                                if app.visible {
                                    app.aim(hwnd);
                                    app.draw(hwnd);
                                }
                            } else {
                                // This path was created for this clipboard update alone.
                                let _ = std::fs::remove_file(path);
                            }
                        }
                    }
                }
                (WM_POWERBROADCAST, _) => {
                    if app.refresh_power() && app.visible {
                        app.aim(hwnd);
                        app.draw(hwnd);
                    }
                }
                (WM_TIMECHANGE, _) => {
                    if app.refresh_status() && app.visible {
                        app.draw(hwnd);
                    }
                }
                (WM_DPICHANGED | WM_DISPLAYCHANGE | WM_SETTINGCHANGE, _) => {
                    if message == WM_SETTINGCHANGE {
                        app.motion = animations_enabled();
                        if app.visible {
                            app.aim(hwnd);
                        }
                    }
                    if message != WM_SETTINGCHANGE {
                        if let Some((surface, monitor, origin, scale)) = placement(hwnd) {
                            (app.surface, app.monitor, app.origin, app.scale) =
                                (surface, monitor, origin, scale);
                            let was_held = app.position.held();
                            app.position
                                .resize((monitor.right - monitor.left) as f32 / scale);
                            if was_held && GetCapture() == hwnd {
                                ReleaseCapture();
                            }
                            app.refresh_foreground(hwnd);
                            app.refresh_visibility(hwnd);
                            if app.visible {
                                app.draw(hwnd);
                                app.aim(hwnd);
                            }
                        }
                    }
                }
                (WM_LBUTTONDOWN, _) => app.click(hwnd, pointer, x, y),

                (WM_MOUSEMOVE, _) if app.drag.is_some() => {
                    app.set_volume(x);
                    app.draw(hwnd);
                }
                (WM_MOUSEMOVE, _) if app.brightness_drag => {
                    app.set_brightness(x);
                    app.draw(hwnd);
                }
                (WM_MOUSEMOVE, _) if app.position.held() => app.update_position(),
                (WM_MOUSEMOVE, _) if app.visible => {
                    app.move_press(hwnd, x, y);
                    app.aim(hwnd);
                }
                (WM_LBUTTONUP, _) => app.release(hwnd),
                (WM_CAPTURECHANGED | WM_CANCELMODE, _) => {
                    if app.position.held() {
                        app.position.cancel();
                    }
                    app.press = None;
                    app.drag = None;
                    app.commit_brightness();
                    if message == WM_CANCELMODE && GetCapture() == hwnd {
                        ReleaseCapture();
                    }
                    app.aim(hwnd);
                }
                (TRAY, _) if lparam as u32 == WM_RBUTTONUP || lparam as u32 == WM_CONTEXTMENU => {
                    tray_menu(hwnd, app)
                }
                (TRAY, _) if lparam as u32 == WM_LBUTTONDBLCLK => {
                    app.manually_hidden = !app.manually_hidden;
                    app.refresh_visibility(hwnd);
                }
                (SHOW_ISLAND, _) => {
                    app.manually_hidden = false;
                    app.refresh_visibility(hwnd);
                }
                (_, _) if app.taskbar_created != 0 && message == app.taskbar_created => {
                    tray(hwnd, NIM_ADD);
                }
                _ => return false,
            }
            true
        });
        if handled {
            0
        } else {
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
    }
}

unsafe fn run() -> bool {
    unsafe {
        let existing = FindWindowW(CLASS, null());
        if !existing.is_null() {
            PostMessageW(existing, SHOW_ISLAND, 0, 0);
            return true;
        }
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(null());
        let class = WNDCLASSW {
            lpfnWndProc: Some(window),
            hInstance: instance,
            lpszClassName: CLASS,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hIcon: LoadIconW(instance, APP_ICON),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return false;
        }
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            CLASS,
            NAME,
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return false;
        }
        SendMessageW(
            hwnd,
            WM_SETICON,
            ICON_SMALL as usize,
            small_app_icon(instance) as LPARAM,
        );
        let Some(mut app) = Island::new(hwnd) else {
            DestroyWindow(hwnd);
            return false;
        };
        if !tray(hwnd, NIM_ADD) || !app.refresh_visibility(hwnd) {
            DestroyWindow(hwnd);
            return false;
        }
        APP.with(|state| *state.borrow_mut() = Some(app));
        if !shelf::register(hwnd) {
            DragAcceptFiles(hwnd, 1);
        }
        AddClipboardFormatListener(hwnd);
        RegisterHotKey(hwnd, TOGGLE_HOTKEY, MOD_ALT | MOD_NOREPEAT, VK_N as u32);
        let mouse_hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), instance, 0);
        let power = RegisterPowerSettingNotification(
            hwnd,
            &GUID_ACDC_POWER_SOURCE,
            DEVICE_NOTIFY_WINDOW_HANDLE,
        );
        let battery = RegisterPowerSettingNotification(
            hwnd,
            &GUID_BATTERY_PERCENTAGE_REMAINING,
            DEVICE_NOTIFY_WINDOW_HANDLE,
        );
        SetCoalescableTimer(hwnd, STATUS, 350, None, 45);
        SetCoalescableTimer(hwnd, POINTER, 80, None, 10);
        let mut message = MSG::default();
        let success = loop {
            match GetMessageW(&mut message, null_mut(), 0, 0) {
                0 => break true,
                -1 => {
                    DestroyWindow(hwnd);
                    break false;
                }
                _ => {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        };
        if !mouse_hook.is_null() {
            UnhookWindowsHookEx(mouse_hook);
        }
        if power != 0 {
            UnregisterPowerSettingNotification(power);
        }
        if battery != 0 {
            UnregisterPowerSettingNotification(battery);
        }
        APP.with(|state| {
            state.borrow_mut().take();
        });
        success
    }
}

fn main() {
    unsafe {
        let com = OleInitialize(None).is_ok();
        let mut gdiplus = 0;
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        let started = GdiplusStartup(&mut gdiplus, &input, null_mut()) == GDI_OK;
        let success = started && run();
        if started {
            GdiplusShutdown(gdiplus);
        }
        if com {
            OleUninitialize();
        }
        if !success {
            MessageBoxW(
                null_mut(),
                w!("Не удалось запустить островок."),
                NAME,
                MB_OK | MB_ICONERROR,
            );
            std::process::exit(1);
        }
    }
}
