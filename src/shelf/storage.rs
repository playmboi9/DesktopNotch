use super::{image_bytes, wide};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread,
};
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS},
    Storage::FileSystem::{CopyFileW, MOVEFILE_COPY_ALLOWED, MoveFileExW},
};

const MAX_IMPORT_BYTES: u64 = 100_000_000;

pub enum ImportEvent {
    File {
        path: PathBuf,
        preview: Option<Vec<u8>>,
        source: Option<PathBuf>,
    },
    Notice(&'static str),
}

pub struct Imports {
    requests: Sender<(Vec<PathBuf>, bool)>,
    pub events: Receiver<ImportEvent>,
}

impl Imports {
    pub fn start() -> Self {
        let (requests, queue) = mpsc::channel::<(Vec<PathBuf>, bool)>();
        let (ready, events) = mpsc::channel();
        let _ = thread::Builder::new()
            .name("notch-shelf-storage".into())
            .spawn(move || {
                for path in saved_files() {
                    let bytes = image_bytes(&path);
                    if ready
                        .send(ImportEvent::File {
                            path,
                            preview: bytes,
                            source: None,
                        })
                        .is_err()
                    {
                        return;
                    }
                }
                while let Ok((paths, copy)) = queue.recv() {
                    let mut rejected = false;
                    let mut failed = false;
                    let mut kept_original = false;
                    for source in paths.into_iter().rev() {
                        match fs::symlink_metadata(&source) {
                            Ok(info) if info.is_file() && info.len() <= MAX_IMPORT_BYTES => {}
                            Ok(_) => {
                                rejected = true;
                                continue;
                            }
                            Err(_) => {
                                failed = true;
                                continue;
                            }
                        }
                        match save(&source, copy) {
                            Ok(path) => {
                                kept_original |= !copy && source != path && source.exists();
                                let bytes = image_bytes(&path);
                                if ready
                                    .send(ImportEvent::File {
                                        path,
                                        preview: bytes,
                                        source: Some(source),
                                    })
                                    .is_err()
                                {
                                    return;
                                }
                            }
                            Err(_) => failed = true,
                        }
                    }
                    let notice = match (rejected, failed, kept_original) {
                        (true, _, _) => "Только файлы до 100 МБ",
                        (_, true, _) => "Некоторые файлы не добавлены",
                        (_, _, true) => "Оригинал остался на месте",
                        _ => continue,
                    };
                    if ready.send(ImportEvent::Notice(notice)).is_err() {
                        return;
                    }
                }
            });
        Self { requests, events }
    }

    pub fn enqueue(&self, paths: Vec<PathBuf>, copy: bool) -> bool {
        self.requests.send((paths, copy)).is_ok()
    }
}

pub fn storage_path() -> io::Result<PathBuf> {
    let root = env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "LOCALAPPDATA"))?
        .join("DesktopNotch")
        .join("Shelf");
    fs::create_dir_all(root.join("Archive"))?;
    Ok(root)
}

fn saved_files() -> Vec<PathBuf> {
    let mut files: Vec<_> = storage_path()
        .and_then(fs::read_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let metadata = entry.metadata().ok()?;
            metadata
                .is_file()
                .then(|| (metadata.created().ok(), entry.path()))
        })
        .collect();
    files.sort_unstable();
    files.into_iter().map(|(_, path)| path).collect()
}

fn save(source: &Path, copy: bool) -> io::Result<PathBuf> {
    let root = storage_path()?;
    if !copy && source.parent() == Some(root.as_path()) {
        return Ok(source.to_owned());
    }
    transfer(source, &root, copy, MOVEFILE_COPY_ALLOWED)
}

pub fn archive(source: &Path) -> io::Result<()> {
    let root = storage_path()?;
    let archive = root.join("Archive");
    transfer(source, &archive, false, 0).map(|_| ())
}

fn transfer(source: &Path, folder: &Path, copy: bool, flags: u32) -> io::Result<PathBuf> {
    let name = source
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing file name"))?;
    let original = wide(source);
    for index in 1.. {
        let target = if index == 1 {
            folder.join(name)
        } else {
            let mut name = source.file_stem().unwrap_or(name).to_os_string();
            name.push(format!(" ({index})"));
            if let Some(extension) = source.extension() {
                name.push(".");
                name.push(extension);
            }
            folder.join(name)
        };
        if target.is_dir() {
            continue;
        }
        let destination = wide(&target);
        let done = unsafe {
            if copy {
                CopyFileW(original.as_ptr(), destination.as_ptr(), 1)
            } else {
                MoveFileExW(original.as_ptr(), destination.as_ptr(), flags)
            }
        };
        if done != 0 {
            return Ok(target);
        }
        let error = io::Error::last_os_error();
        if !error
            .raw_os_error()
            .is_some_and(|code| matches!(code as u32, ERROR_ALREADY_EXISTS | ERROR_FILE_EXISTS))
        {
            return Err(error);
        }
    }
    unreachable!()
}
