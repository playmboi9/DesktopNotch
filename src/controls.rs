use std::{
    mem::size_of,
    os::windows::{ffi::OsStrExt, process::CommandExt},
    process::Command,
    ptr::{null, null_mut},
    sync::mpsc::{self, Receiver, Sender},
    thread,
};
use windows_sys::{
    Win32::{
        Devices::Display::*,
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, FILETIME, HWND, LPARAM},
        Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint},
        System::{
            Power::{
                ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
            },
            Registry::*,
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::{CREATE_NO_WINDOW, GetSystemTimes},
        },
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

const PERSONALIZE: *const u16 =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
const APP_THEME: *const u16 = w!("AppsUseLightTheme");
const SYSTEM_THEME: *const u16 = w!("SystemUsesLightTheme");
const RUN: *const u16 = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_NAME: *const u16 = w!("DesktopNotch");

pub fn keep_awake(on: bool) -> bool {
    let state = ES_CONTINUOUS
        | if on {
            ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED
        } else {
            0
        };
    unsafe { SetThreadExecutionState(state) != 0 }
}

fn dword(key: *const u16, name: *const u16) -> Option<u32> {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        )
    };
    (status == ERROR_SUCCESS).then_some(value)
}

fn set_dword(key: *const u16, name: *const u16, value: u32) -> bool {
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            REG_DWORD,
            (&value as *const u32).cast(),
            size_of::<u32>() as u32,
        ) == ERROR_SUCCESS
    }
}

pub fn dark_theme() -> bool {
    dword(PERSONALIZE, APP_THEME) == Some(0)
}

pub fn set_dark_theme(dark: bool) -> bool {
    let before = dword(PERSONALIZE, APP_THEME);
    let value = u32::from(!dark);
    if !set_dword(PERSONALIZE, APP_THEME, value) {
        return false;
    }
    if !set_dword(PERSONALIZE, SYSTEM_THEME, value) {
        if let Some(before) = before {
            set_dword(PERSONALIZE, APP_THEME, before);
        } else {
            unsafe {
                RegDeleteKeyValueW(HKEY_CURRENT_USER, PERSONALIZE, APP_THEME);
            }
        }
        return false;
    }
    let _ = thread::Builder::new()
        .name("notch-theme".into())
        .spawn(|| unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                0,
                w!("ImmersiveColorSet") as LPARAM,
                SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG,
                150,
                null_mut(),
            );
        });
    true
}

pub fn autostart() -> bool {
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            RUN_NAME,
            RRF_RT_REG_SZ,
            null_mut(),
            null_mut(),
            &mut 0,
        ) == ERROR_SUCCESS
    }
}

pub fn set_autostart(enabled: bool) -> bool {
    unsafe {
        if !enabled {
            return matches!(
                RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, RUN_NAME),
                ERROR_SUCCESS | ERROR_FILE_NOT_FOUND
            );
        }
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let quoted: Vec<u16> = [34]
            .into_iter()
            .chain(exe.as_os_str().encode_wide())
            .chain([34, 0])
            .collect();
        quoted.len() <= 260
            && RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN,
                RUN_NAME,
                REG_SZ,
                quoted.as_ptr().cast(),
                (quoted.len() * 2) as u32,
            ) == ERROR_SUCCESS
    }
}

fn desktop_icons() -> HWND {
    unsafe extern "system" fn find(parent: HWND, state: LPARAM) -> i32 {
        unsafe {
            let view = FindWindowExW(parent, null_mut(), w!("SHELLDLL_DefView"), null());
            if view.is_null() {
                return 1;
            }
            let icons = FindWindowExW(view, null_mut(), w!("SysListView32"), null());
            if icons.is_null() {
                return 1;
            }
            *(state as *mut HWND) = icons;
            0
        }
    }
    let mut result: HWND = null_mut();
    unsafe {
        EnumWindows(Some(find), (&mut result as *mut HWND) as LPARAM);
    }
    result
}

pub fn icons_visible() -> Option<bool> {
    let icons = desktop_icons();
    (!icons.is_null()).then(|| unsafe { IsWindowVisible(icons) != 0 })
}

pub fn set_icons_visible(visible: bool) -> bool {
    let icons = desktop_icons();
    if icons.is_null() {
        return false;
    }
    unsafe { ShowWindowAsync(icons, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE }) != 0 }
}

#[derive(Default)]
pub struct Usage {
    previous: Option<(u64, u64)>,
    pub cpu: Option<u8>,
    pub ram: Option<(f32, f32)>,
}

impl Usage {
    pub fn sample(&mut self) {
        unsafe {
            let (mut idle, mut kernel, mut user) = (
                FILETIME::default(),
                FILETIME::default(),
                FILETIME::default(),
            );
            if GetSystemTimes(&mut idle, &mut kernel, &mut user) != 0 {
                let ticks = |time: FILETIME| {
                    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
                };
                let sample = (ticks(idle), ticks(kernel) + ticks(user));
                if let Some((old_idle, old_total)) = self.previous.replace(sample) {
                    let total = sample.1.saturating_sub(old_total);
                    let idle = sample.0.saturating_sub(old_idle).min(total);
                    if total != 0 {
                        self.cpu = Some(((100 * (total - idle) + total / 2) / total) as u8);
                    }
                }
            }
            let mut memory = MEMORYSTATUSEX {
                dwLength: size_of::<MEMORYSTATUSEX>() as u32,
                ..Default::default()
            };
            if GlobalMemoryStatusEx(&mut memory) != 0 {
                let gib = 1024.0 * 1024.0 * 1024.0;
                self.ram = Some((
                    (memory.ullTotalPhys - memory.ullAvailPhys) as f32 / gib,
                    memory.ullTotalPhys as f32 / gib,
                ));
            }
        }
    }
}

pub struct Brightness {
    commands: Sender<Option<u8>>,
    pub changes: Receiver<Option<u8>>,
}

impl Brightness {
    pub fn start() -> Self {
        let (commands, input) = mpsc::channel();
        let (send, changes) = mpsc::channel();
        let _ = thread::Builder::new()
            .name("notch-brightness".into())
            .spawn(move || {
                while let Ok(command) = input.recv() {
                    let result = ddc(command).or_else(|| wmi(command));
                    if send.send(result).is_err() {
                        break;
                    }
                }
            });
        Self { commands, changes }
    }
    pub fn refresh(&self) {
        let _ = self.commands.send(None);
    }
    pub fn set(&self, percent: u8) {
        let _ = self.commands.send(Some(percent.min(100)));
    }
}

fn ddc(percent: Option<u8>) -> Option<u8> {
    unsafe {
        let monitor = MonitorFromPoint(Default::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut count = 0;
        if GetNumberOfPhysicalMonitorsFromHMONITOR(monitor, &mut count) == 0 || count == 0 {
            return None;
        }
        let mut displays = vec![PHYSICAL_MONITOR::default(); count as usize];
        if GetPhysicalMonitorsFromHMONITOR(monitor, count, displays.as_mut_ptr()) == 0 {
            return None;
        }
        let result = displays.iter().find_map(|display| {
            let (mut low, mut current, mut high) = (0u32, 0u32, 0u32);
            let handle = display.hPhysicalMonitor;
            if GetMonitorBrightness(handle, &mut low, &mut current, &mut high) == 0 || high <= low {
                return None;
            }
            if let Some(percent) = percent {
                let target =
                    u64::from(low) + (u64::from(high - low) * u64::from(percent) + 50) / 100;
                return (SetMonitorBrightness(handle, target as u32) != 0).then_some(percent);
            }
            Some((100 * u64::from(current.clamp(low, high) - low) / u64::from(high - low)) as u8)
        });
        DestroyPhysicalMonitors(count, displays.as_ptr());
        result
    }
}

fn wmi(percent: Option<u8>) -> Option<u8> {
    let system = std::env::var_os("SystemRoot")?;
    let powershell =
        std::path::PathBuf::from(system).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let script = if let Some(percent) = percent {
        format!(
            r"$ErrorActionPreference='Stop'; $m=Get-CimInstance -Namespace root\wmi -ClassName WmiMonitorBrightnessMethods | Where-Object Active | Select-Object -First 1; if($m) {{ $r=Invoke-CimMethod -InputObject $m -MethodName WmiSetBrightness -Arguments @{{Timeout=[uint32]0;Brightness=[byte]{percent}}}; if($r.ReturnValue -eq 0) {{ {percent} }} }}"
        )
    } else {
        r"$ErrorActionPreference='Stop'; Get-CimInstance -Namespace root\wmi -ClassName WmiMonitorBrightness | Where-Object Active | Select-Object -First 1 -ExpandProperty CurrentBrightness".into()
    };
    let result = Command::new(powershell)
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    result
        .status
        .success()
        .then(|| {
            String::from_utf8_lossy(&result.stdout)
                .trim()
                .parse::<u8>()
                .ok()
        })
        .flatten()
}
