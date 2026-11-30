use std::{
    collections::VecDeque,
    ptr,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::{GlobalFree, HGLOBAL, HWND},
        System::{
            DataExchange::*,
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
            Ole::CF_UNICODETEXT,
        },
    },
    core::w,
};

pub const PRESETS: [u8; 3] = [5, 15, 25];

pub struct Timer {
    pub preset: usize,
    remaining: Duration,
    end: Option<Instant>,
    shown_seconds: u32,
}

impl Default for Timer {
    fn default() -> Self {
        let remaining = Duration::from_secs(25 * 60);
        Self {
            preset: 2,
            remaining,
            end: None,
            shown_seconds: 25 * 60,
        }
    }
}

impl Timer {
    pub fn set(&mut self, preset: usize) {
        self.preset = preset;
        self.reset();
    }

    pub fn reset(&mut self) {
        self.end = None;
        self.remaining = Duration::from_secs(u64::from(PRESETS[self.preset]) * 60);
        self.tick();
    }

    pub fn toggle(&mut self) {
        let now = Instant::now();
        if let Some(end) = self.end.take() {
            self.remaining = end.saturating_duration_since(now);
        } else {
            if self.remaining.is_zero() {
                self.reset();
            }
            self.end = Some(now + self.remaining);
        }
        self.tick();
    }

    pub fn running(&self) -> bool {
        self.end.is_some()
    }

    pub fn tick(&mut self) -> bool {
        let mut left = self.remaining;
        if let Some(end) = self.end {
            left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.end = None;
                self.remaining = Duration::ZERO;
            }
        }
        let seconds = left.as_millis().div_ceil(1000) as u32;
        let changed = seconds != self.shown_seconds;
        self.shown_seconds = seconds;
        changed
    }

    pub fn text(&self) -> String {
        format!(
            "{:02}:{:02}",
            self.shown_seconds / 60,
            self.shown_seconds % 60
        )
    }

    pub fn remaining_fraction(&self) -> f32 {
        self.shown_seconds as f32 / (f32::from(PRESETS[self.preset]) * 60.0)
    }
}

pub struct Entry {
    pub text: String,
    pub preview: String,
}

pub fn remember(history: &mut VecDeque<Entry>, value: String) {
    if value.trim().is_empty() {
        return;
    }
    history.retain(|entry| entry.text != value);
    let preview = value
        .trim()
        .chars()
        .take(160)
        .map(|character| {
            if character.is_whitespace() {
                ' '
            } else {
                character
            }
        })
        .collect();
    history.push_front(Entry {
        text: value,
        preview,
    });
    history.truncate(4);
}

pub unsafe fn read(hwnd: HWND) -> Option<String> {
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return None;
        }
        let data = (|| {
            let private =
                RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
            if private != 0 && IsClipboardFormatAvailable(private) != 0 {
                return None;
            }
            let history = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
            if history != 0 {
                let setting = GetClipboardData(history);
                if !setting.is_null() && GlobalSize(setting) >= 4 {
                    let value = GlobalLock(setting);
                    if !value.is_null() {
                        let excluded = ptr::read_unaligned(value.cast::<u32>()) == 0;
                        GlobalUnlock(setting);
                        if excluded {
                            return None;
                        }
                    }
                }
            }
            let memory = GetClipboardData(CF_UNICODETEXT as u32);
            if memory.is_null() || GlobalSize(memory) > 256 * 1024 {
                return None;
            }
            let data = GlobalLock(memory);
            if data.is_null() {
                return None;
            }
            let wide = std::slice::from_raw_parts(data.cast::<u16>(), GlobalSize(memory) / 2);
            let end = wide
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(wide.len());
            let text = String::from_utf16_lossy(&wide[..end]);
            GlobalUnlock(memory);
            Some(text)
        })();
        CloseClipboard();
        data
    }
}

pub fn text_memory(text: &str) -> Option<HGLOBAL> {
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
        if memory.is_null() {
            return None;
        }
        let address = GlobalLock(memory);
        if address.is_null() {
            GlobalFree(memory);
            return None;
        }
        ptr::copy_nonoverlapping(wide.as_ptr(), address.cast::<u16>(), wide.len());
        GlobalUnlock(memory);
        Some(memory)
    }
}

pub unsafe fn copy(hwnd: HWND, text: &str) -> bool {
    let Some(memory) = text_memory(text) else {
        return false;
    };
    unsafe {
        let copied = if OpenClipboard(hwnd) != 0 {
            let result =
                EmptyClipboard() != 0 && !SetClipboardData(CF_UNICODETEXT as u32, memory).is_null();
            CloseClipboard();
            result
        } else {
            false
        };
        if !copied {
            GlobalFree(memory);
        }
        copied
    }
}
