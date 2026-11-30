use std::mem::size_of;
use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, POINT, RECT},
    Graphics::{
        Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
        Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
            MonitorFromPoint, MonitorFromWindow,
        },
    },
    System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    },
    UI::{
        Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState},
        WindowsAndMessaging::*,
    },
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Reading {
    pub covered: bool,
    pub game: bool,
    window: HWND,
}

#[derive(Default, PartialEq, Eq)]
enum Kind {
    Desktop,
    Game,
    GameSurface,
    #[default]
    Regular,
}

#[derive(Default)]
pub struct Foreground {
    window: Option<(HWND, u32)>,
    kind: Kind,
    reading: Reading,
}

impl Foreground {
    pub fn reading(&self) -> Reading {
        self.reading
    }

    pub fn read(&mut self, island: HWND, primary_bounds: &RECT) -> Reading {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd == island {
                // The tray menu briefly activates our own window.
                return self.reading;
            }
            self.reading = if hwnd.is_null()
                || hwnd == GetShellWindow()
                || hwnd == GetDesktopWindow()
                || IsIconic(hwnd) != 0
            {
                Reading::default()
            } else {
                self.inspect(hwnd, primary_bounds)
            };
            self.reading.window = hwnd;
            self.reading
        }
    }

    unsafe fn inspect(&mut self, hwnd: HWND, primary_bounds: &RECT) -> Reading {
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if self.window != Some((hwnd, pid)) {
                self.kind = classify(hwnd, pid);
                self.window = Some((hwnd, pid));
            }
            if self.kind == Kind::Desktop {
                return Reading::default();
            }
            if self.kind == Kind::Game {
                return Reading {
                    game: true,
                    ..Reading::default()
                };
            }

            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
            if monitor.is_null() {
                return Reading::default();
            }
            let on_primary =
                monitor == MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
            let maximized = IsZoomed(hwnd) != 0;
            let monitor_bounds = if on_primary {
                *primary_bounds
            } else {
                let mut info = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(monitor, &mut info) == 0 {
                    return Reading::default();
                }
                info.rcMonitor
            };
            let mut bounds = RECT::default();
            let measured = DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&mut bounds as *mut RECT).cast(),
                size_of::<RECT>() as u32,
            ) >= 0
                || GetWindowRect(hwnd, &mut bounds) != 0;
            let full_screen = measured
                && bounds.left <= monitor_bounds.left
                && bounds.top <= monitor_bounds.top
                && bounds.right >= monitor_bounds.right
                && bounds.bottom >= monitor_bounds.bottom;

            // The shell flag describes the session, not the foreground process.
            let game = full_screen && self.kind == Kind::GameSurface && {
                let borderless =
                    GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CAPTION != WS_CAPTION;
                let mut state = 0;
                borderless
                    || (SHQueryUserNotificationState(&mut state) >= 0
                        && state == QUNS_RUNNING_D3D_FULL_SCREEN)
            };
            Reading {
                covered: on_primary && (maximized || full_screen),
                game,
                ..Reading::default()
            }
        }
    }
}

unsafe fn classify(hwnd: HWND, pid: u32) -> Kind {
    let mut name = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) }.max(0) as usize;
    let class = String::from_utf16_lossy(&name[..len]).to_ascii_lowercase();
    if matches!(
        class.as_str(),
        "progman" | "workerw" | "shell_traywnd" | "shell_secondarytraywnd"
    ) {
        return Kind::Desktop;
    }
    let path = process_path(pid).unwrap_or_default();
    let exe = path.rsplit('\\').next().unwrap_or_default();
    if matches!(
        exe,
        "unity.exe" | "unrealeditor.exe" | "unrealcefsubprocess.exe"
    ) || exe.contains("launcher")
        || exe.starts_with("riotclient")
        || class.starts_with("chrome_widgetwin_")
        || class == "mozillawindowclass"
    {
        return Kind::Regular;
    }
    let game_folder = [
        "\\steamapps\\common\\",
        "\\xboxgames\\",
        "\\epic games\\",
        "\\gog games\\",
        "\\gog galaxy\\games\\",
        "\\riot games\\",
        "\\.minecraft\\",
    ]
    .iter()
    .any(|folder| path.contains(folder));
    if game_folder
        || exe.ends_with("-win64-shipping.exe")
        || matches!(exe, "robloxplayerbeta.exe" | "minecraft.windows.exe")
        || matches!(
            class.as_str(),
            "unitywndclass"
                | "unrealwindow"
                | "valve001"
                | "grcwindow"
                | "gxwindowclass"
                | "cryengine"
        )
    {
        Kind::Game
    } else if matches!(class.as_str(), "sdl_app" | "glfw30" | "glfw") {
        Kind::GameSurface
    } else {
        Kind::Regular
    }
}

fn process_path(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut path = [0u16; 4096];
        let mut len = path.len() as u32;
        let found = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len) != 0;
        CloseHandle(process);
        found.then(|| String::from_utf16_lossy(&path[..len as usize]).to_ascii_lowercase())
    }
}
