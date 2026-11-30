use std::{
    sync::mpsc::{self, SyncSender},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput};
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::{
        Dwm::DwmFlush,
        Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint},
    },
    UI::WindowsAndMessaging::PostMessageW,
};

pub struct Frames(SyncSender<()>);

impl Frames {
    pub fn new(hwnd: HWND, message: u32) -> Option<Self> {
        let hwnd = hwnd as usize;
        let (sender, receiver) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("notch-vblank".into())
            .spawn(move || {
                let mut monitor = 0;
                let mut output: Option<IDXGIOutput> = None;
                let mut probe = Instant::now();
                while receiver.recv().is_ok() {
                    let primary =
                        unsafe { MonitorFromPoint(Default::default(), MONITOR_DEFAULTTOPRIMARY) }
                            as usize;
                    if primary != monitor
                        || (output.is_none() && probe.elapsed() >= Duration::from_secs(1))
                    {
                        monitor = primary;
                        probe = Instant::now();
                        output = unsafe { find_output(monitor) };
                    }
                    let started = Instant::now();
                    if !output
                        .as_ref()
                        .is_some_and(|output| unsafe { output.WaitForVBlank() }.is_ok())
                    {
                        output = None;
                        unsafe {
                            DwmFlush();
                        }
                        // Some remote sessions return immediately from both APIs.
                        if started.elapsed() < Duration::from_millis(2) {
                            thread::sleep(Duration::from_millis(16));
                        }
                    }
                    if unsafe { PostMessageW(hwnd as HWND, message, 0, 0) } == 0 {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self(sender))
    }

    pub fn next(&self) -> bool {
        self.0.try_send(()).is_ok()
    }
}

unsafe fn find_output(monitor: usize) -> Option<IDXGIOutput> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        for index in 0.. {
            let Ok(adapter) = factory.EnumAdapters1(index) else {
                break;
            };
            for index in 0.. {
                let Ok(output) = adapter.EnumOutputs(index) else {
                    break;
                };
                if output.GetDesc().is_ok_and(|desc| {
                    desc.Monitor.0 as usize == monitor && desc.AttachedToDesktop.as_bool()
                }) {
                    return Some(output);
                }
            }
        }
        None
    }
}
