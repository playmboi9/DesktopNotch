#![windows_subsystem = "windows"]

mod paint;

use paint::{SHELF_BOTTOM, SHELF_Y, Scene, Surface, TRACK_WIDTH, TRACK_X, WIDTH, dimensions};
use std::{
    cell::RefCell,
    collections::VecDeque,
    ffi::OsString,
    mem::size_of,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    ptr::{null, null_mut},
    time::Instant,
};
use windows::Win32::{
    Media::Audio::{
        Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator, eMultimedia,
        eRender,
    },
    System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    },
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::{
            Gdi::*,
            GdiPlus::{GdiplusShutdown, GdiplusStartup, GdiplusStartupInput, Ok as GDI_OK},
        },
        System::{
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
const FRAMES: usize = 3;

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
    enumerator: Option<IMMDeviceEnumerator>,
    drag: Option<IAudioEndpointVolume>,
    pinned: bool,
    suppress_hover: bool,
    files: VecDeque<PathBuf>,
    manually_hidden: bool,
    visible: bool,
    opening: f32,
    target: f32,
    velocity: f32,
    motion: bool,
    frame: Option<Instant>,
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
            enumerator: unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok(),
            drag: None,
            pinned: false,
            suppress_hover: false,
            files: VecDeque::new(),
            manually_hidden: false,
            visible: false,
            opening: 0.0,
            target: 0.0,
            velocity: 0.0,
            motion: unsafe { animations_enabled() },
            frame: None,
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
        let next_date = format!("{:02}.{:02}.{:04}", time.wDay, time.wMonth, time.wYear);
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

    unsafe fn draw(&self, hwnd: HWND) -> bool {
        let filename = self
            .files
            .back()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy());
        unsafe {
            self.surface.draw(
                hwnd,
                self.origin,
                Scene {
                    time: &self.time,
                    date: &self.date,
                    battery: self.battery,
                    audio: self.audio,
                    file: filename.as_deref(),
                    file_count: self.files.len(),
                    opening: self.opening,
                },
            )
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
            }
        } else {
            self.visible = false;
            self.pinned = false;
            self.suppress_hover = false;
            self.drag = None;
            self.frame = None;
            self.opening = 0.0;
            self.target = 0.0;
            self.velocity = 0.0;
            unsafe {
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
                KillTimer(hwnd, POINTER);
                KillTimer(hwnd, FRAMES);
                ShowWindow(hwnd, SW_HIDE);
            }
        }
        true
    }

    unsafe fn aim(&mut self, hwnd: HWND) {
        let mut cursor = POINT::default();
        let hovering = if unsafe { GetCursorPos(&mut cursor) } != 0 {
            let (width, height) = dimensions(self.opening);
            let x = (cursor.x - self.origin.x) as f32 / self.scale - WIDTH * 0.5;
            let y = (cursor.y - self.origin.y) as f32 / self.scale;
            // A small exit margin keeps the panel open during diagonal moves.
            let margin = if self.target > 0.0 { 8.0 } else { 0.0 };
            x.abs() <= width * 0.5 + margin && (0.0..=height + margin).contains(&y)
        } else {
            false
        };
        if !hovering {
            self.suppress_hover = false;
        }
        let open = self.pinned || self.drag.is_some() || (hovering && !self.suppress_hover);
        let target = if open { 1.0 } else { 0.0 };
        if target != self.target && open {
            unsafe { self.refresh_audio() };
        }
        self.target = target;
        if !self.motion {
            if self.opening != target || self.frame.is_some() {
                self.opening = target;
                self.velocity = 0.0;
                self.frame = None;
                unsafe {
                    KillTimer(hwnd, FRAMES);
                    self.draw(hwnd);
                }
            }
        } else if self.frame.is_none() && self.opening != target {
            self.frame = Some(Instant::now());
            unsafe { SetTimer(hwnd, FRAMES, 16, None) };
        }
    }

    unsafe fn animate(&mut self, hwnd: HWND) {
        let Some(previous) = self.frame else {
            return;
        };
        let now = Instant::now();
        let dt = now.duration_since(previous).as_secs_f32().min(0.05);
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
        if next.abs() < 0.002 && self.velocity.abs() < 0.05 {
            self.opening = self.target;
            self.velocity = 0.0;
            self.frame = None;
            unsafe { KillTimer(hwnd, FRAMES) };
        }
        unsafe { self.draw(hwnd) };
    }
    unsafe fn set_volume(&mut self, x: f32) {
        if let Some(endpoint) = &self.drag {
            let volume = ((x - TRACK_X) / TRACK_WIDTH).clamp(0.0, 1.0);
            if unsafe { endpoint.SetMasterVolumeLevelScalar(volume, null()) }.is_ok() {
                self.audio = Some((volume, self.audio.is_some_and(|(_, muted)| muted)));
            }
        }
    }

    unsafe fn click(&mut self, hwnd: HWND, x: f32, y: f32) {
        if y < 48.0 {
            self.pinned = !self.pinned;
            self.suppress_hover = !self.pinned;
        } else if self.opening >= 0.96 && (116.0..=140.0).contains(&y) {
            if (57.0..=369.0).contains(&x) {
                self.drag = unsafe { self.endpoint() };
                if self.drag.is_some() {
                    unsafe {
                        SetCapture(hwnd);
                        self.set_volume(x);
                    }
                }
            } else if (28.0..=53.0).contains(&x) {
                unsafe {
                    if let Some(endpoint) = self.endpoint() {
                        if let Ok(muted) = endpoint.GetMute() {
                            let _ = endpoint.SetMute(!muted.as_bool(), null());
                        }
                    }
                    self.refresh_audio();
                }
            }
        } else if self.opening >= 0.96
            && (SHELF_Y..=SHELF_BOTTOM).contains(&y)
            && (31.0..=369.0).contains(&x)
        {
            if let Some(path) = self.files.back() {
                let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
                let item = unsafe { ILCreateFromPathW(name.as_ptr()) };
                if !item.is_null() {
                    let result = unsafe { SHOpenFolderAndSelectItems(item, 0, null(), 0) };
                    unsafe { ILFree(item) };
                    if result >= 0 {
                        self.files.pop_back();
                    }
                }
            }
        }
        unsafe {
            self.aim(hwnd);
            self.draw(hwnd);
        }
    }

    unsafe fn receive_files(&mut self, hwnd: HWND, drop: HDROP) {
        const CAPACITY: usize = 12;
        unsafe {
            let count = DragQueryFileW(drop, u32::MAX, null_mut(), 0);
            for index in 0..count.min(CAPACITY as u32) {
                let length = DragQueryFileW(drop, index, null_mut(), 0);
                let mut name = vec![0; length as usize + 1];
                let written = DragQueryFileW(drop, index, name.as_mut_ptr(), name.len() as u32);
                if written != 0 {
                    let path = PathBuf::from(OsString::from_wide(&name[..written as usize]));
                    self.files.retain(|saved| *saved != path);
                    if self.files.len() == CAPACITY {
                        self.files.pop_front();
                    }
                    self.files.push_back(path);
                }
            }
            DragFinish(drop);
            self.pinned |= !self.files.is_empty();
            self.aim(hwnd);
            self.draw(hwnd);
        }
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
            y: info.rcMonitor.top,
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
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ) {
            return false;
        }
        let mut bounds = RECT::default();
        GetWindowRect(hwnd, &mut bounds) != 0
            && bounds.left <= monitor.left
            && bounds.top <= monitor.top
            && bounds.right >= monitor.right
            && bounds.bottom >= monitor.bottom
            && GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CAPTION != WS_CAPTION
    }
}

unsafe fn tray(hwnd: HWND, action: NOTIFY_ICON_MESSAGE) -> bool {
    let mut info = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: TRAY,
        hIcon: unsafe { LoadIconW(null_mut(), IDI_APPLICATION) },
        ..Default::default()
    };
    for (slot, unit) in info.szTip.iter_mut().zip("Островок".encode_utf16()) {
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
                tray(hwnd, NIM_DELETE);
                PostQuitMessage(0);
                return 0;
            }
            WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
            _ => {}
        }
        let handled = APP.with(|state| {
            let Ok(mut state) = state.try_borrow_mut() else {
                return false;
            };
            let Some(app) = state.as_mut() else {
                return false;
            };
            let (width, _) = dimensions(app.opening);
            let client_left = ((WIDTH - width) * 0.5 * app.scale).floor();
            let x = ((lparam as i16) as f32 + client_left) / app.scale;
            let y = ((lparam >> 16) as i16) as f32 / app.scale;
            match (message, wparam) {
                (WM_TIMER, STATUS) => {
                    let mut changed = app.refresh_status();
                    if app.target > 0.0 && app.drag.is_none() {
                        changed |= app.refresh_audio();
                    }
                    if app.visible && changed {
                        app.draw(hwnd);
                    }
                    app.refresh_visibility(hwnd);
                }
                (WM_TIMER, POINTER) if app.visible => {
                    if app.drag.is_some() && GetAsyncKeyState(VK_LBUTTON as i32) >= 0 {
                        app.drag = None;
                        if GetCapture() == hwnd {
                            ReleaseCapture();
                        }
                    }
                    app.aim(hwnd);
                }
                (WM_TIMER, FRAMES) if app.visible => app.animate(hwnd),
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
                    if let Some((surface, monitor, origin, scale)) = placement(hwnd) {
                        (app.surface, app.monitor, app.origin, app.scale) =
                            (surface, monitor, origin, scale);
                        if app.visible {
                            app.draw(hwnd);
                        }
                    }
                }
                (WM_LBUTTONDOWN, _) => app.click(hwnd, x, y),
                (WM_DROPFILES, _) => app.receive_files(hwnd, wparam as HDROP),
                (WM_MOUSEMOVE, _) if app.drag.is_some() => {
                    app.set_volume(x);
                    app.draw(hwnd);
                }
                (WM_MOUSEMOVE, _) if app.visible => app.aim(hwnd),
                (WM_LBUTTONUP | WM_CAPTURECHANGED, _) if app.drag.take().is_some() => {
                    if GetCapture() == hwnd {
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
        DragAcceptFiles(hwnd, 1);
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
        SetCoalescableTimer(hwnd, STATUS, 900, None, 100);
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
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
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
            CoUninitialize();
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
