#![windows_subsystem = "windows"]

mod controls;
mod display;
mod focus;
mod media;
mod paint;
mod shelf;
mod typeface;

use paint::{
    BRIGHTNESS_Y, CONTROL_TRACK_WIDTH, CONTROL_TRACK_X, FocusView, Image, RemoteView,
    SHELF_CLEAR_X, Scene, Surface, TOP_OVERDRAW, Tab, Tile, WIDTH, dimensions, focus_action,
    history_at, media_at, preset_at, tab_at, tile_at, toggle_at, volume_track,
};
use std::{
    cell::RefCell,
    collections::VecDeque,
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
            Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
            Gdi::*,
            GdiPlus::{GdiplusShutdown, GdiplusStartup, GdiplusStartupInput, Ok as GDI_OK},
        },
        System::{
            DataExchange::{
                AddClipboardFormatListener, GetClipboardSequenceNumber,
                RemoveClipboardFormatListener,
            },
            LibraryLoader::GetModuleHandleW,
            Power::*,
            SystemInformation::GetLocalTime,
            SystemServices::{GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING},
        },
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::w,
};

const CLASS: *const u16 = w!("PersonalIslandWindow");
const NAME: *const u16 = w!("Островок");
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
const VOLUME_TIMER: usize = 7;
const HOVER_DELAY: Duration = Duration::from_millis(300);

struct FileTile {
    path: PathBuf,
    name: String,
    preview: Option<Image>,
    kind: String,
}

struct Press {
    path: PathBuf,
    x: f32,
    y: f32,
}

thread_local! {
    static APP: RefCell<Option<Island>> = const { RefCell::new(None) };
}

struct Island {
    surface: Surface,
    monitor: RECT,
    origin: POINT,
    scale: f32,
    time: String,
    date: String,

    battery: Option<(u8, bool)>,
    audio: Option<(f32, bool)>,
    tab: Tab,
    hover_since: Option<Instant>,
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
    pinned: bool,
    suppress_hover: bool,
    files: VecDeque<FileTile>,
    screenshots: shelf::Watch,
    media: media::Feed,
    track: Option<media::Track>,
    cover: Option<Image>,
    toast: Option<(Instant, PathBuf)>,
    copied: Option<(Instant, PathBuf)>,
    receiving: bool,
    receiving_level: f32,
    hovered: Option<usize>,
    fading_tile: Option<PathBuf>,
    fade_level: f32,
    press: Option<Press>,
    queued_drag: Option<PathBuf>,
    outgoing: bool,
    own_clipboard: u32,
    idle_level: f32,
    playback_level: f32,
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
        let mut island = Self {
            surface,
            monitor,
            origin,
            scale,
            time: String::new(),
            date: String::new(),

            battery: None,
            audio: None,
            tab: Tab::Hub,
            hover_since: None,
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
            pinned: false,
            suppress_hover: false,
            files: VecDeque::new(),
            screenshots: shelf::Watch::start(),
            media: media::Feed::start(),
            track: None,
            cover: None,
            toast: None,
            copied: None,
            receiving: false,
            receiving_level: 0.0,
            hovered: None,
            fading_tile: None,
            fade_level: 0.0,
            press: None,
            queued_drag: None,
            outgoing: false,
            own_clipboard: 0,
            idle_level: 0.0,
            playback_level: 0.0,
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

    fn playing(&self) -> bool {
        self.track.as_ref().is_some_and(|track| track.playing)
    }

    fn dimensions(&self) -> (f32, f32) {
        dimensions(self.opening, self.idle_level)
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
    fn playback_target(&self) -> f32 {
        if self.playing() { 1.0 } else { 0.0 }
    }

    unsafe fn draw(&self, hwnd: HWND) -> bool {
        let timer = self.timer.text();
        let history = self
            .history
            .iter()
            .map(|entry| entry.preview.as_str())
            .collect::<Vec<_>>();
        let tiles = self
            .files
            .iter()
            .enumerate()
            .map(|(index, file)| Tile {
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
                        history: &history,
                        copied: self.history_copied.is_some(),
                    },
                    volume_feedback: self.volume_overlay.map(|(_, value)| value),
                    time: &self.time,
                    date: &self.date,
                    battery: self.battery,
                    audio: self.audio,
                    track: self.track.as_ref(),
                    cover: self.cover.as_ref(),
                    toast,
                    tiles: &tiles,
                    receiving: self.receiving,
                    receiving_level: self.receiving_level,
                    motion: self.motion,
                    copied: self.copied.is_some(),
                    opening: self.opening,
                    idle_level: self.idle_level,
                    playback_level: self.playback_level,
                    phase: self.phase,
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
    ) {
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        let preview = bytes
            .as_deref()
            .and_then(|bytes| unsafe { Image::from_bytes(bytes) });
        self.files.retain(|tile| tile.path != path);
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
        });
        self.files.truncate(shelf::CAPACITY);
        if screenshot {
            self.toast = Some((Instant::now() + Duration::from_millis(2500), path));
            unsafe {
                SetTimer(hwnd, TOAST_TIMER, 2500, None);
            }
        }
    }

    unsafe fn refresh_feeds(&mut self, hwnd: HWND) -> bool {
        let mut changed = false;
        let next = self.media.tracks.try_iter().last();
        if let Some(next) = next {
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
            unsafe {
                self.insert(hwnd, path, bytes, true);
            }
            changed = true;
        }
        changed
    }

    unsafe fn sync_equalizer(&mut self, hwnd: HWND) {
        let wanted = self.visible
            && self.motion
            && self.playing()
            && self.toast.is_none()
            && self.volume_overlay.is_none()
            && !self.timer.running()
            && self.target == 0.0;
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
        let wanted = !self.manually_hidden && !unsafe { fullscreen(hwnd, &self.monitor) };
        if wanted == self.visible {
            return true;
        }
        if wanted {
            if !unsafe { self.draw(hwnd) } {
                return false;
            }
            self.visible = true;
            unsafe {
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                SetCoalescableTimer(hwnd, POINTER, 80, None, 10);
                self.aim(hwnd);
            }
        } else {
            self.visible = false;
            self.pinned = false;
            self.hover_since = None;
            self.brightness_drag = false;
            self.suppress_hover = false;
            self.drag = None;
            self.press = None;
            self.receiving = false;
            self.receiving_level = 0.0;
            self.hovered = None;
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
                KillTimer(hwnd, POINTER);

                ShowWindow(hwnd, SW_HIDE);
                self.sync_equalizer(hwnd);
            }
        }
        true
    }

    unsafe fn aim(&mut self, hwnd: HWND) {
        let mut cursor = POINT::default();
        let previous_hover = self.hovered;
        self.hovered = None;
        let mut file_near = false;
        let hovering = if unsafe { GetCursorPos(&mut cursor) } != 0 {
            let (width, height) = self.dimensions();
            let x = (cursor.x - self.origin.x) as f32 / self.scale;
            let y = (cursor.y - self.origin.y - TOP_OVERDRAW) as f32 / self.scale;
            if self.tab == Tab::Hub && self.opening >= 0.96 {
                self.hovered = tile_at(x, y, self.files.len()).map(|hit| hit.0);
            }
            let dx = (x - WIDTH * 0.5).abs();
            let margin = if self.target > 0.0 { 8.0 } else { 0.0 };
            file_near = !self.outgoing
                && unsafe { GetAsyncKeyState(VK_LBUTTON as i32) } < 0
                && dx < 120.0
                && (0.0..=36.0).contains(&y)
                && self.press.is_none()
                && self.drag.is_none()
                && !self.brightness_drag;
            dx <= width * 0.5 + margin && (0.0..=height + margin).contains(&y)
        } else {
            false
        };
        if !hovering {
            self.hover_since = None;
            self.suppress_hover = false;
        }
        let hover_open = hovering
            && !self.suppress_hover
            && self.hover_since.get_or_insert_with(Instant::now).elapsed() >= HOVER_DELAY;
        if file_near && self.target == 0.0 && !self.suppress_hover {
            self.tab = Tab::Hub;
        }
        let open = self.pinned
            || self.receiving
            || self.outgoing
            || self.press.is_some()
            || self.drag.is_some()
            || self.brightness_drag
            || hover_open
            || (file_near && !self.suppress_hover);
        let target = if open { 1.0 } else { 0.0 };
        if target != self.target && open {
            unsafe { self.refresh_audio() };
            if self.tab == Tab::Remote {
                self.refresh_remote();
            }
        }
        self.target = target;
        unsafe {
            self.sync_equalizer(hwnd);
        }
        let idle = self.idle_target();
        let playback = self.playback_target();
        let shape_changed =
            self.opening != target || self.idle_level != idle || self.playback_level != playback;
        if !self.motion && shape_changed {
            self.opening = target;
            self.idle_level = idle;
            self.playback_level = playback;
            self.velocity = 0.0;
        }
        let effects =
            self.receiving_level != unit(self.receiving) || self.fade_level != unit(self.outgoing);
        if self.frame.is_none() && ((self.motion && shape_changed) || effects) && self.visible {
            if self.motion {
                self.velocity = (target - self.opening) * 5.0;
            }
            self.frame = Some(Instant::now());
            self.request_frame();
        }
        if previous_hover != self.hovered || (!self.motion && shape_changed) {
            unsafe {
                self.draw(hwnd);
            }
        }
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
        let playback = self.playback_target();
        self.idle_level = approach(self.idle_level, idle, dt);
        self.playback_level = approach(self.playback_level, playback, dt);
        let shape_done = next.abs() < 0.002 && self.velocity.abs() < 0.05;
        if shape_done {
            self.opening = self.target;
            self.velocity = 0.0;
        }
        let receive = unit(self.receiving);
        let fade = unit(self.outgoing);
        self.receiving_level = approach(self.receiving_level, receive, dt);
        self.fade_level = approach(self.fade_level, fade, dt);
        if fade == 0.0 && self.fade_level == 0.0 {
            self.fading_tile = None;
        }
        if shape_done
            && self.idle_level == idle
            && self.playback_level == playback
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
            let (left, width, _) = volume_track(self.tab, self.playback_level);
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
        self.suppress_hover = true;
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
            && !self.pinned
            && !self.receiving
            && !self.outgoing
            && self.drag.is_none()
            && !self.brightness_drag
    }

    fn wheel_at(&self, x: i32, y: i32) -> bool {
        let (width, height) = dimensions(0.0, self.idle_level);
        let x = x - self.origin.x;
        let y = y - self.origin.y;
        let centered = (x as f32 / self.scale - WIDTH * 0.5).abs() <= width * 0.5;
        self.wheel_ready()
            && centered
            && (0.0..=height + TOP_OVERDRAW as f32 / self.scale).contains(&(y as f32 / self.scale))
            && self.surface.hit(x, y)
    }

    unsafe fn click(&mut self, hwnd: HWND, x: f32, y: f32) {
        if self.opening < 0.96 {
            self.pinned = !self.pinned;
            self.suppress_hover = !self.pinned;
        } else if let Some(tab) = tab_at(x, y) {
            if self.tab != tab && tab == Tab::Remote {
                self.refresh_remote();
            }
            self.tab = tab;
        } else if y < 35.0 {
            self.pinned = !self.pinned;
            self.suppress_hover = !self.pinned;
        } else {
            match self.tab {
                Tab::Hub => unsafe {
                    self.click_hub(hwnd, x, y);
                },
                Tab::Remote => unsafe {
                    self.click_remote(hwnd, x, y);
                },
                Tab::Focus => unsafe {
                    self.click_focus(hwnd, x, y);
                },
            }
        }
        unsafe {
            self.aim(hwnd);
            self.draw(hwnd);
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

    unsafe fn click_hub(&mut self, hwnd: HWND, x: f32, y: f32) {
        let (left, width, volume) = volume_track(self.tab, self.playback_level);
        if (volume - 10.0..=volume + 10.0).contains(&y) && x < 252.0 {
            if (left - 5.0..=left + width + 5.0).contains(&x) {
                unsafe {
                    self.start_volume(hwnd, x);
                }
            } else if (27.0..=51.0).contains(&x) {
                if let Some(endpoint) = unsafe { self.endpoint() } {
                    if let Ok(muted) = unsafe { endpoint.GetMute() } {
                        let _ = unsafe { endpoint.SetMute(!muted.as_bool(), null()) };
                    }
                }
                unsafe {
                    self.refresh_audio();
                }
            }
        } else if !self.receiving
            && (41.0..=62.0).contains(&y)
            && (SHELF_CLEAR_X..=551.0).contains(&x)
        {
            self.files.clear();
            self.toast = None;
            self.copied = None;
            unsafe {
                KillTimer(hwnd, TOAST_TIMER);
            }
        } else if let Some((tile, remove)) = tile_at(x, y, self.files.len()) {
            if remove && !self.receiving && !self.outgoing {
                self.files.remove(tile);
                self.hovered = None;
            } else if let Some(file) = self.files.get(tile) {
                self.press = Some(Press {
                    path: file.path.clone(),
                    x,
                    y,
                });
                unsafe {
                    SetCapture(hwnd);
                }
            }
        } else if self.track.is_some() {
            if let Some(command) = media_at(x, y, self.playing() && self.playback_level > 0.85) {
                let _ = self.media.commands.send(command);
            }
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

    unsafe fn click_focus(&mut self, hwnd: HWND, x: f32, y: f32) {
        if let Some(preset) = preset_at(x, y) {
            self.timer.set(preset);
        } else if let Some(start) = focus_action(x, y) {
            if start {
                self.timer.toggle();
            } else {
                self.timer.reset();
            }
        } else if let Some(index) = history_at(x, y, self.history.len()) {
            if unsafe { focus::copy(hwnd, &self.history[index].text) } {
                if let Some(entry) = self.history.remove(index) {
                    self.history.push_front(entry);
                }
                self.own_clipboard = unsafe { GetClipboardSequenceNumber() };
                self.history_copied = Some(Instant::now() + Duration::from_secs(1));
                unsafe {
                    SetTimer(hwnd, COPY_TIMER, 1000, None);
                }
            }
        }
    }

    unsafe fn move_press(&mut self, hwnd: HWND, x: f32, y: f32) {
        if self
            .press
            .as_ref()
            .is_some_and(|press| (x - press.x).hypot(y - press.y) >= 5.0)
        {
            self.queued_drag = self.press.take().map(|press| press.path);
            unsafe {
                PostMessageW(hwnd, DRAG_OUT, 0, 0);
            }
        }
    }

    unsafe fn release(&mut self, hwnd: HWND) {
        if let Some(press) = self.press.take() {
            if unsafe { shelf::copy(hwnd, &press.path) } {
                self.own_clipboard = unsafe { GetClipboardSequenceNumber() };
                self.copied = Some((Instant::now() + Duration::from_secs(1), press.path));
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
        Some(app.visible && app.surface.hit(x - app.origin.x, y - app.origin.y))
    })
}

fn drag_in_area(x: i32, y: i32) -> bool {
    hit_test(x, y).unwrap_or(false)
}

unsafe extern "system" fn wheel_hook(code: i32, event: WPARAM, data: LPARAM) -> LRESULT {
    unsafe {
        if code >= 0 && event == WM_MOUSEWHEEL as usize && data != 0 {
            // Only consume wheel events on the visible pixels of the collapsed notch.
            let mouse = &*(data as *const MSLLHOOKSTRUCT);
            let ready = APP.with(|state| {
                state
                    .try_borrow()
                    .ok()
                    .and_then(|state| {
                        Some(
                            state
                                .as_ref()
                                .is_some_and(|app| app.wheel_at(mouse.pt.x, mouse.pt.y)),
                        )
                    })
                    .unwrap_or(false)
            });
            if ready {
                let window = FindWindowW(CLASS, null());
                if !window.is_null()
                    && PostMessageW(
                        window,
                        WHEEL_VOLUME,
                        0,
                        (mouse.mouseData >> 16) as i16 as LPARAM,
                    ) != 0
                {
                    return 1;
                }
            }
        }
        CallNextHookEx(null_mut(), code, event, data)
    }
}

fn drag_hover(hwnd: HWND, receiving: bool) {
    APP.with(|state| {
        if let Ok(mut state) = state.try_borrow_mut() {
            if let Some(app) = state.as_mut() {
                if app.receiving == receiving {
                    return;
                }
                app.receiving = receiving;
                if receiving {
                    app.tab = Tab::Hub;
                }
                unsafe {
                    app.aim(hwnd);
                    app.draw(hwnd);
                }
            }
        }
    });
}

fn drop_files(hwnd: HWND, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    APP.with(|state| {
        if let Ok(mut state) = state.try_borrow_mut() {
            if let Some(app) = state.as_mut() {
                for path in paths.into_iter().rev() {
                    let preview = shelf::image_bytes(&path);
                    unsafe {
                        app.insert(hwnd, path, preview, false);
                    }
                }
                unsafe {
                    app.aim(hwnd);
                    app.draw(hwnd);
                }
            }
        }
    });
}

unsafe fn drag_out(hwnd: HWND) {
    let path = APP.with(|state| {
        let mut state = state.try_borrow_mut().ok()?;
        let app = state.as_mut()?;
        let path = app.queued_drag.take()?;
        app.outgoing = true;
        app.fading_tile = Some(path.clone());
        unsafe {
            app.aim(hwnd);
            app.draw(hwnd);
        }
        Some(path)
    });
    if let Some(path) = path {
        unsafe {
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
            if GetAsyncKeyState(VK_LBUTTON as i32) < 0 {
                shelf::drag_out(&path);
            }
        }
        APP.with(|state| {
            if let Ok(mut state) = state.try_borrow_mut() {
                if let Some(app) = state.as_mut() {
                    app.outgoing = false;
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
            x: (info.rcMonitor.left + info.rcMonitor.right - (WIDTH * scale).ceil() as i32) / 2,
            y: info.rcMonitor.top - TOP_OVERDRAW,
        };
        Some((Surface::new(scale)?, info.rcMonitor, origin, scale))
    }
}

unsafe fn fullscreen(island: HWND, monitor: &RECT) -> bool {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() || hwnd == island || hwnd == GetShellWindow() || IsIconic(hwnd) != 0 {
            return false;
        }
        let mut name = [0u16; 32];
        let len = GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32).max(0) as usize;
        if matches!(
            String::from_utf16_lossy(&name[..len]).as_str(),
            "Progman" | "WorkerW"
        ) {
            return false;
        }
        if MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL)
            != MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY)
        {
            return false;
        }
        let mut bounds = RECT::default();
        let measured = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS as u32,
            (&mut bounds as *mut RECT).cast(),
            size_of::<RECT>() as u32,
        ) >= 0
            || GetWindowRect(hwnd, &mut bounds) != 0;
        measured
            && bounds.left <= monitor.left
            && bounds.top <= monitor.top
            && bounds.right >= monitor.right
            && bounds.bottom >= monitor.bottom
            && (IsZoomed(hwnd) == 0
                || GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CAPTION != WS_CAPTION)
    }
}

unsafe fn tray(hwnd: HWND, action: NOTIFY_ICON_MESSAGE) -> bool {
    let icon = if action == NIM_ADD {
        paint::tray_icon()
    } else {
        null_mut()
    };
    let mut info = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: TRAY,
        hIcon: if icon.is_null() {
            unsafe { LoadIconW(null_mut(), IDI_APPLICATION) }
        } else {
            icon
        },
        ..Default::default()
    };
    for (slot, unit) in info.szTip.iter_mut().zip("Островок".encode_utf16()) {
        *slot = unit;
    }
    unsafe {
        let result = Shell_NotifyIconW(action, &info) != 0;
        if !icon.is_null() {
            DestroyIcon(icon);
        }
        result
    }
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
                | if controls::autostart() {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                },
            3,
            w!("Автозапуск с Windows"),
        );
        AppendMenuW(menu, MF_STRING, 2, w!("Выход"));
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
            3 => {
                if !controls::set_autostart(!controls::autostart()) {
                    MessageBoxW(
                        hwnd,
                        w!("Не удалось изменить автозапуск."),
                        NAME,
                        MB_OK | MB_ICONERROR,
                    );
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
                drop_files(hwnd, paths);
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
            let x = (lparam as i16) as f32 / app.scale;
            let y = (((lparam >> 16) as i16) as i32 - TOP_OVERDRAW) as f32 / app.scale;
            match (message, wparam) {
                (WM_TIMER, STATUS) => {
                    let mut changed = app.refresh_status();
                    changed |= app.refresh_feeds(hwnd);
                    changed |= app.timer.tick();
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
                    if app.visible && changed {
                        app.aim(hwnd);
                        app.draw(hwnd);
                    }
                    app.refresh_visibility(hwnd);
                }
                (WM_TIMER, POINTER) if app.visible => {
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
                (WM_MOUSEWHEEL, _)
                    if app.wheel_at(lparam as i16 as i32, (lparam >> 16) as i16 as i32) =>
                {
                    app.wheel(hwnd, (wparam >> 16) as i16 as i32)
                }
                (WM_TIMER, EQ_TIMER) if app.visible => {
                    app.phase = (app.phase + 0.56) % std::f32::consts::TAU;
                    app.draw(hwnd);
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
                    if GetClipboardSequenceNumber() != app.own_clipboard {
                        if let Some(text) = focus::read(hwnd) {
                            focus::remember(&mut app.history, text);
                            if app.visible && app.tab == Tab::Focus && app.opening > 0.96 {
                                app.draw(hwnd);
                            }
                        }
                        if let Some(path) = shelf::capture_clipboard(hwnd) {
                            let bytes = shelf::image_bytes(&path);
                            app.insert(hwnd, path, bytes, true);
                            if app.visible {
                                app.aim(hwnd);
                                app.draw(hwnd);
                            }
                        }
                    }
                }
                (WM_POWERBROADCAST, _) => {
                    if app.refresh_power() && app.visible {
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
                            if app.visible {
                                app.draw(hwnd);
                            }
                        }
                    }
                }
                (WM_LBUTTONDOWN, _) => app.click(hwnd, x, y),

                (WM_MOUSEMOVE, _) if app.drag.is_some() => {
                    app.set_volume(x);
                    app.draw(hwnd);
                }
                (WM_MOUSEMOVE, _) if app.brightness_drag => {
                    app.set_brightness(x);
                    app.draw(hwnd);
                }
                (WM_MOUSEMOVE, _) if app.visible => {
                    app.move_press(hwnd, x, y);
                    app.aim(hwnd);
                }
                (WM_LBUTTONUP, _) => app.release(hwnd),
                (WM_CAPTURECHANGED, _) => {
                    app.press = None;
                    app.drag = None;
                    app.commit_brightness();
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
        let wheel_hook = SetWindowsHookExW(WH_MOUSE_LL, Some(wheel_hook), instance, 0);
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
        if !wheel_hook.is_null() {
            UnhookWindowsHookEx(wheel_hook);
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
