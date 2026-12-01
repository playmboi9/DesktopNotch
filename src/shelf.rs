use std::{
    cell::Cell,
    collections::HashMap,
    ffi::OsString,
    fs,
    mem::size_of,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr::{copy_nonoverlapping, null, null_mut},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, SystemTime},
};
use windows::{
    Win32::{
        Foundation::{
            DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, HGLOBAL,
            HWND as OleWindow, POINTL,
        },
        System::{
            Com::{
                CoTaskMemFree, DVASPECT_CONTENT, FORMATETC, IDataObject, STGMEDIUM, STGMEDIUM_0,
                TYMED_HGLOBAL,
            },
            Ole::*,
            SystemServices::{MK_CONTROL, MK_LBUTTON, MODIFIERKEYS_FLAGS},
        },
        UI::Shell::{
            BHID_DataObject, FOLDERID_Screenshots, IShellItem, KF_FLAG_DONT_VERIFY,
            SHCreateDataObject, SHCreateItemFromParsingName, SHGetKnownFolderPath,
        },
    },
    core::{BOOL, HRESULT, PCWSTR, Ref, implement},
};
use windows_sys::{
    Win32::{
        Foundation::{GlobalFree, HWND},
        Graphics::{
            Gdi::{DeleteObject, HBITMAP},
            GdiPlus::*,
        },
        System::{
            DataExchange::*,
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
            Ole::{CF_BITMAP, CF_HDROP as DROP_FORMAT, CF_UNICODETEXT},
        },
        UI::{
            Shell::{DROPFILES, DragQueryFileW, HDROP},
            WindowsAndMessaging::{CopyImage, IMAGE_BITMAP, LR_CREATEDIBSECTION},
        },
    },
    core::GUID,
};

mod storage;
pub use storage::{ImportEvent, Imports, archive, storage_path};

pub const CAPACITY: usize = 30;
const PNG_ENCODER: GUID = GUID::from_u128(0x557cf406_1a04_11d3_9a73_0000f81ef32e);
const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;

pub fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

pub fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "bmp" | "gif" | "tiff" | "webp"
            )
        })
}

pub fn image_bytes(path: &Path) -> Option<Vec<u8>> {
    if !is_image(path) || fs::metadata(path).ok()?.len() > MAX_IMAGE_BYTES {
        return None;
    }
    fs::read(path).ok()
}

pub struct Watch {
    pub screenshots: Receiver<(PathBuf, Option<Vec<u8>>)>,
    _stop: Sender<()>,
}

impl Watch {
    pub fn start() -> Self {
        let (sender, screenshots) = mpsc::channel();
        let (stop, shutdown) = mpsc::channel();
        let folders = folders();
        let _ = thread::Builder::new()
            .name("notch-screenshots".into())
            .spawn(move || {
                let started = SystemTime::now();
                let mut known = scan(&folders);
                known.retain(|_, stamp| stamp.0 < started);
                let mut pending = HashMap::new();
                while shutdown.recv_timeout(Duration::from_millis(600))
                    == Err(RecvTimeoutError::Timeout)
                {
                    let snapshot = scan(&folders);
                    let mut ready = Vec::new();
                    for (path, stamp) in &snapshot {
                        if known.get(path) == Some(stamp) {
                            continue;
                        }
                        if pending.get(path) == Some(stamp) {
                            ready.push((stamp.0, path.clone()));
                        } else {
                            pending.insert(path.clone(), *stamp);
                        }
                    }
                    ready.sort_unstable();
                    for (_, path) in ready {
                        let preview = image_bytes(&path);
                        if preview.is_none() && snapshot[&path].1 <= MAX_IMAGE_BYTES {
                            continue;
                        }
                        known.insert(path.clone(), snapshot[&path]);
                        pending.remove(&path);
                        if sender.send((path, preview)).is_err() {
                            return;
                        }
                    }
                    known.retain(|path, _| snapshot.contains_key(path));
                    pending.retain(|path, _| snapshot.contains_key(path));
                }
            });
        Self {
            screenshots,
            _stop: stop,
        }
    }
}

fn folders() -> Vec<PathBuf> {
    let mut folders = Vec::new();
    unsafe {
        if let std::result::Result::Ok(path) =
            SHGetKnownFolderPath(&FOLDERID_Screenshots, KF_FLAG_DONT_VERIFY, None)
        {
            if !path.is_null() {
                folders.push(PathBuf::from(OsString::from_wide(path.as_wide())));
            }
            CoTaskMemFree(Some(path.0.cast()));
        }
    }
    for key in [
        "USERPROFILE",
        "OneDrive",
        "OneDriveConsumer",
        "OneDriveCommercial",
    ] {
        if let Some(root) = std::env::var_os(key).map(PathBuf::from) {
            for pictures in ["Pictures", "Изображения"] {
                for screenshots in ["Screenshots", "Снимки экрана"] {
                    folders.push(root.join(pictures).join(screenshots));
                    if key == "USERPROFILE" {
                        folders.push(root.join("OneDrive").join(pictures).join(screenshots));
                    }
                }
            }
        }
    }
    folders.sort();
    folders.dedup();
    folders
}

fn scan(folders: &[PathBuf]) -> HashMap<PathBuf, (SystemTime, u64)> {
    folders
        .iter()
        .filter_map(|folder| fs::read_dir(folder).ok())
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !is_image(&path) {
                return None;
            }
            let info = entry.metadata().ok()?;
            if !info.is_file() || info.len() == 0 {
                return None;
            }
            let modified = info.modified().ok()?;
            let stamp = info
                .created()
                .map_or(modified, |created| created.max(modified));
            Some((path, (stamp, info.len())))
        })
        .collect()
}

fn capture_path(sequence: u32) -> Option<PathBuf> {
    let root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)?
        .join("DesktopNotch")
        .join("Captures");
    fs::create_dir_all(&root).ok()?;
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()?
        .as_millis();
    let path = root.join(format!(
        "Screenshot-{now}-{}-{sequence}.png",
        std::process::id()
    ));
    // Age out only our own clipboard snapshots. User files are references.
    if let std::result::Result::Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with("Screenshot-")
                && entry.path().extension().is_some_and(|ext| ext == "png")
                && entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|time| time.elapsed().ok())
                    .is_some_and(|age| age > Duration::from_secs(86_400))
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    Some(path)
}

pub unsafe fn capture_clipboard(hwnd: HWND, sequence: u32) -> Option<PathBuf> {
    unsafe {
        if GetClipboardOwner() == hwnd || OpenClipboard(hwnd) == 0 {
            return None;
        }
        let png = RegisterClipboardFormatW(windows_sys::core::w!("PNG"));
        let memory = if png == 0 {
            null_mut()
        } else {
            GetClipboardData(png)
        };
        let bytes = if memory.is_null() {
            None
        } else {
            let size = GlobalSize(memory);
            let data = GlobalLock(memory);
            if data.is_null() {
                None
            } else {
                let bytes = (size <= MAX_IMAGE_BYTES as usize)
                    .then(|| std::slice::from_raw_parts(data.cast::<u8>(), size).to_vec());
                GlobalUnlock(memory);
                bytes.filter(|data| data.starts_with(b"\x89PNG\r\n\x1a\n"))
            }
        };
        let bitmap = if bytes.is_none() {
            let source = GetClipboardData(CF_BITMAP as u32);
            if source.is_null() {
                null_mut()
            } else {
                CopyImage(source, IMAGE_BITMAP, 0, 0, LR_CREATEDIBSECTION)
            }
        } else {
            null_mut()
        };
        CloseClipboard();
        if bytes.is_none() && bitmap.is_null() {
            return None;
        }
        let path = capture_path(sequence);
        if let Some(bytes) = bytes {
            let path = path?;
            return fs::write(&path, bytes).ok().map(|_| path);
        }
        let mut image = null_mut();
        let result = if GdipCreateBitmapFromHBITMAP(bitmap as HBITMAP, null_mut(), &mut image) == Ok
        {
            let saved = path.filter(|path| {
                GdipSaveImageToFile(image.cast(), wide(path).as_ptr(), &PNG_ENCODER, null()) == Ok
            });
            GdipDisposeImage(image.cast());
            saved
        } else {
            None
        };
        DeleteObject(bitmap);
        result
    }
}

pub unsafe fn copy(hwnd: HWND, path: &Path) -> bool {
    unsafe {
        if is_image(path) {
            let mut image = null_mut();
            if GdipCreateBitmapFromFile(wide(path).as_ptr(), &mut image) == Ok {
                let mut bitmap = null_mut();
                let made = GdipCreateHBITMAPFromBitmap(image, &mut bitmap, 0xffffffff) == Ok;
                GdipDisposeImage(image.cast());
                if made {
                    if OpenClipboard(hwnd) != 0 {
                        let copied = EmptyClipboard() != 0
                            && !SetClipboardData(CF_BITMAP as u32, bitmap).is_null();
                        CloseClipboard();
                        if copied {
                            return true;
                        }
                    }
                    DeleteObject(bitmap);
                }
            }
        }
        data_object(path)
            .is_some_and(|object| OleSetClipboard(&object).is_ok() && OleFlushClipboard().is_ok())
    }
}

unsafe fn data_object(path: &Path) -> Option<IDataObject> {
    unsafe {
        let name = wide(path);
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None).ok()?;
        item.BindToHandler(None, &BHID_DataObject).ok()
    }
}

#[implement(IDropSource)]
struct Source;

impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if keys.0 & MK_LBUTTON.0 == 0 {
            DRAGDROP_S_DROP
        } else {
            HRESULT(0)
        }
    }
    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

pub unsafe fn drag_out(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    let mut name = wide(path);
    name.push(0);
    let header_size = size_of::<DROPFILES>();
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, header_size + name.len() * size_of::<u16>());
        if memory.is_null() {
            return false;
        }
        let header = GlobalLock(memory).cast::<DROPFILES>();
        if header.is_null() {
            GlobalFree(memory);
            return false;
        }
        header.write(DROPFILES {
            pFiles: header_size as u32,
            fWide: 1,
            ..Default::default()
        });
        copy_nonoverlapping(name.as_ptr(), header.add(1).cast::<u16>(), name.len());
        GlobalUnlock(memory);
        drag_payload(DROP_FORMAT, memory)
    }
}

pub unsafe fn drag_text(text: &str) {
    if let Some(memory) = crate::focus::text_memory(text) {
        unsafe { drag_payload(CF_UNICODETEXT, memory) };
    }
}

unsafe fn drag_payload(format: u16, memory: windows_sys::Win32::Foundation::HGLOBAL) -> bool {
    let std::result::Result::Ok(object) =
        (unsafe { SHCreateDataObject::<_, IDataObject>(None, None, None) })
    else {
        unsafe { GlobalFree(memory) };
        return false;
    };
    let format = FORMATETC {
        cfFormat: format,
        ..file_format()
    };
    let medium = STGMEDIUM {
        tymed: TYMED_HGLOBAL.0 as u32,
        u: STGMEDIUM_0 {
            hGlobal: HGLOBAL(memory),
        },
        ..Default::default()
    };
    unsafe {
        if object.SetData(&format, &medium, true).is_ok() {
            drag_data(&object)
        } else {
            GlobalFree(memory);
            false
        }
    }
}

unsafe fn drag_data(object: &IDataObject) -> bool {
    let source: IDropSource = Source.into();
    let mut effect = DROPEFFECT_NONE;
    unsafe {
        DoDragDrop(object, &source, DROPEFFECT_COPY, &mut effect) == DRAGDROP_S_DROP
            && effect != DROPEFFECT_NONE
    }
}

fn file_format() -> FORMATETC {
    FORMATETC {
        cfFormat: DROP_FORMAT,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    }
}

#[implement(IDropTarget)]
struct Target {
    hwnd: usize,
    accepts: Cell<bool>,
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let accepts = !crate::dragging_out()
            && data
                .as_ref()
                .is_some_and(|object| unsafe { object.QueryGetData(&file_format()).is_ok() });
        self.accepts.set(accepts);
        let over = accepts && crate::drag_in_area(point.x, point.y);
        crate::drag_hover(self.hwnd as HWND, over, keys.0 & MK_CONTROL.0 != 0);
        set_effect(effect, over);
        std::result::Result::Ok(())
    }
    fn DragOver(
        &self,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let over = self.accepts.get() && crate::drag_in_area(point.x, point.y);
        crate::drag_hover(self.hwnd as HWND, over, keys.0 & MK_CONTROL.0 != 0);
        set_effect(effect, over);
        std::result::Result::Ok(())
    }
    fn DragLeave(&self) -> windows::core::Result<()> {
        self.accepts.set(false);
        crate::drag_hover(self.hwnd as HWND, false, false);
        std::result::Result::Ok(())
    }
    fn Drop(
        &self,
        data: Ref<IDataObject>,
        keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let mut files = Vec::new();
        // Use COPY only to obtain the source paths. The storage worker performs any move
        // itself so OLE never asks the source to delete files before they're saved.
        if self.accepts.replace(false)
            && offers_copy(effect)
            && crate::drag_in_area(point.x, point.y)
        {
            if let Some(data) = data.as_ref() {
                if let std::result::Result::Ok(mut medium) = unsafe { data.GetData(&file_format()) }
                {
                    files = unsafe { paths(medium.u.hGlobal.0 as HDROP) };
                    unsafe {
                        ReleaseStgMedium(&mut medium);
                    }
                }
            }
        }
        let accepted = !files.is_empty()
            && crate::drop_files(self.hwnd as HWND, files, keys.0 & MK_CONTROL.0 != 0);
        crate::drag_hover(self.hwnd as HWND, false, false);
        set_effect(effect, accepted);
        std::result::Result::Ok(())
    }
}

fn offers_copy(effect: *const DROPEFFECT) -> bool {
    unsafe { effect.as_ref() }.is_some_and(|effect| effect.0 & DROPEFFECT_COPY.0 != 0)
}

fn set_effect(effect: *mut DROPEFFECT, accepted: bool) {
    if let Some(effect) = unsafe { effect.as_mut() } {
        *effect = if accepted && effect.0 & DROPEFFECT_COPY.0 != 0 {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        };
    }
}

pub unsafe fn paths(drop: HDROP) -> Vec<PathBuf> {
    unsafe {
        (0..DragQueryFileW(drop, u32::MAX, null_mut(), 0).min(CAPACITY as u32))
            .filter_map(|index| {
                let length = DragQueryFileW(drop, index, null_mut(), 0);
                let mut name = vec![0; length as usize + 1];
                let copied = DragQueryFileW(drop, index, name.as_mut_ptr(), length + 1);
                (copied > 0).then(|| PathBuf::from(OsString::from_wide(&name[..copied as usize])))
            })
            .collect()
    }
}

pub unsafe fn register(hwnd: HWND) -> bool {
    let target: IDropTarget = Target {
        hwnd: hwnd as usize,
        accepts: Cell::new(false),
    }
    .into();
    unsafe { RegisterDragDrop(OleWindow(hwnd), &target) }.is_ok()
}

pub unsafe fn revoke(hwnd: HWND) {
    unsafe {
        let _ = RevokeDragDrop(OleWindow(hwnd));
    }
}
