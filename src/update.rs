use serde::Deserialize;
use std::{
    env, fs, io,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{self, Command},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

const REPO: &str = "playmboi9/DesktopNotch";
const EXE: &str = "DesktopNotch.exe";
const MAX_BYTES: u64 = 32 * 1024 * 1024;
const CHECK: &str = r#"
    $ErrorActionPreference = 'Stop'
    [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    (Invoke-WebRequest -UseBasicParsing -TimeoutSec 15 -Uri $env:DESKTOPNOTCH_UPDATE_URL).Content
"#;
const DOWNLOAD: &str = r#"
    $ErrorActionPreference = 'Stop'
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    $file = $env:DESKTOPNOTCH_UPDATE_FILE
    Invoke-WebRequest -UseBasicParsing -TimeoutSec 60 -MaximumRedirection 5 `
        -Uri $env:DESKTOPNOTCH_UPDATE_URL -OutFile $file
    if ((Get-Item -LiteralPath $file).Length -ne [long]$env:DESKTOPNOTCH_UPDATE_SIZE -or
        (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $env:DESKTOPNOTCH_UPDATE_HASH) {
        exit 1
    }
"#;

type UpdateResult = Result<Outcome, &'static str>;

enum Outcome {
    Current,
    Available(Release),
    Downloaded(Prepared),
}

enum Status {
    Idle,
    Checking,
    Current,
    Available(Release),
    Downloading,
    Restarting,
    Error(&'static str),
}

pub struct Updater {
    status: Status,
    result: Option<Receiver<UpdateResult>>,
}

impl Updater {
    pub fn new() -> Self {
        let failed = env::args_os().skip(1).any(|arg| arg == "--update-failed");
        Self {
            status: if failed {
                Status::Error("Установка не удалась")
            } else {
                Status::Idle
            },
            result: None,
        }
    }

    pub fn button(&self) -> Option<String> {
        match &self.status {
            Status::Available(release) => Some(format!("Обновить до {}", release.tag)),
            Status::Checking | Status::Downloading | Status::Restarting => None,
            _ => Some("Проверить обновления".into()),
        }
    }

    pub fn message(&self) -> &'static str {
        match self.status {
            Status::Checking => "Проверяем обновления…",
            Status::Current => "У вас свежая версия",
            Status::Downloading => "Скачиваем обновление…",
            Status::Restarting => "Перезапуск…",
            Status::Error(message) => message,
            _ => "",
        }
    }

    pub fn click(&mut self) {
        if self.button().is_none() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let operation = match std::mem::replace(&mut self.status, Status::Checking) {
            Status::Available(release) => {
                self.status = Status::Downloading;
                Some(release)
            }
            _ => None,
        };
        let spawned = thread::Builder::new()
            .name("notch-update".into())
            .spawn(move || {
                let result = match operation {
                    Some(release) => prepare(release).map(Outcome::Downloaded),
                    None => check(),
                };
                let _ = sender.send(result);
            });
        if spawned.is_ok() {
            self.result = Some(receiver);
        } else {
            self.status = Status::Error("Не удалось запустить обновление");
        }
    }

    // Returns whether the view changed and whether the app should close for replacement.
    pub fn poll(&mut self) -> (bool, bool) {
        let Some(receiver) = &self.result else {
            return (false, false);
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return (false, false),
            Err(TryRecvError::Disconnected) => Err("Обновление прервано"),
        };
        self.result = None;
        self.status = match result {
            Ok(Outcome::Current) => Status::Current,
            Ok(Outcome::Available(release)) => Status::Available(release),
            Ok(Outcome::Downloaded(mut prepared)) => {
                if prepared.launch().is_ok() {
                    Status::Restarting
                } else {
                    Status::Error("Не удалось запустить установку")
                }
            }
            Err(message) => Status::Error(message),
        };
        (true, matches!(self.status, Status::Restarting))
    }
}

#[derive(Deserialize)]
struct Release {
    #[serde(rename = "tag_name")]
    tag: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}

fn version(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.split('.');
    let version = [
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ];
    (parts.next().is_none() && text == format!("{}.{}.{}", version[0], version[1], version[2]))
        .then_some(version)
}

fn shell(script: &str) -> io::Result<Command> {
    let root = env::var_os("SystemRoot").ok_or(io::ErrorKind::NotFound)?;
    let mut command =
        Command::new(PathBuf::from(root).join("System32/WindowsPowerShell/v1.0/powershell.exe"));
    command.creation_flags(CREATE_NO_WINDOW).args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        script,
    ]);
    Ok(command)
}

fn check() -> UpdateResult {
    let output = shell(CHECK)
        .and_then(|mut command| {
            command
                .env(
                    "DESKTOPNOTCH_UPDATE_URL",
                    format!("https://api.github.com/repos/{REPO}/releases/latest"),
                )
                .output()
        })
        .ok()
        .filter(|output| output.status.success())
        .ok_or("GitHub недоступен. Повторите позже")?;
    let release: Release =
        serde_json::from_slice(&output.stdout).map_err(|_| "Не удалось прочитать данные релиза")?;
    let current = version(env!("CARGO_PKG_VERSION")).ok_or("Версия приложения неизвестна")?;
    let latest = release
        .tag
        .strip_prefix('v')
        .and_then(version)
        .ok_or("Не удалось прочитать версию релиза")?;
    if latest <= current {
        return Ok(Outcome::Current);
    }
    release.asset().ok_or("Файл обновления недоступен")?;
    Ok(Outcome::Available(release))
}

impl Release {
    fn asset(&self) -> Option<(&Asset, &str)> {
        let asset = self.assets.iter().find(|asset| asset.name == EXE)?;
        let hash = asset.digest.as_deref()?.strip_prefix("sha256:")?;
        (hash.len() == 64
            && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
            && (1..=MAX_BYTES).contains(&asset.size))
        .then_some((asset, hash))
    }
}

struct Prepared {
    target: PathBuf,
    directory: PathBuf,
    hash: String,
    handed_off: bool,
}

fn prepare(release: Release) -> Result<Prepared, &'static str> {
    let (asset, hash) = release.asset().ok_or("Файл обновления недоступен")?;
    let target = env::current_exe().map_err(|_| "Не удалось найти файл приложения")?;
    let parent = target.parent().ok_or("Не удалось найти папку приложения")?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let directory = parent.join(format!(".desktopnotch-update-{}-{stamp}", process::id()));
    fs::create_dir(&directory).map_err(|_| "Нет доступа к папке приложения")?;
    let prepared = Prepared {
        target,
        directory,
        hash: hash.into(),
        handed_off: false,
    };
    let output = shell(DOWNLOAD).and_then(|mut command| {
        command
            .env("DESKTOPNOTCH_UPDATE_FILE", prepared.directory.join(EXE))
            .env(
                "DESKTOPNOTCH_UPDATE_URL",
                format!(
                    "https://github.com/{REPO}/releases/download/{}/{EXE}",
                    release.tag
                ),
            )
            .env("DESKTOPNOTCH_UPDATE_SIZE", asset.size.to_string())
            .env("DESKTOPNOTCH_UPDATE_HASH", hash)
            .output()
    });
    if !output.is_ok_and(|output| output.status.success()) {
        return Err("Не удалось скачать или проверить файл");
    }
    Ok(prepared)
}

impl Prepared {
    fn launch(&mut self) -> io::Result<()> {
        let mut command = shell(include_str!("update/install.ps1"))?;
        command
            .env("DESKTOPNOTCH_UPDATE_TARGET", &self.target)
            .env("DESKTOPNOTCH_UPDATE_DIR", &self.directory)
            .env("DESKTOPNOTCH_UPDATE_HASH", &self.hash)
            .env("DESKTOPNOTCH_UPDATE_PID", process::id().to_string())
            .spawn()?;
        // The helper now owns the staged files, even if shutdown takes a moment.
        self.handed_off = true;
        Ok(())
    }
}

impl Drop for Prepared {
    fn drop(&mut self) {
        if !self.handed_off {
            let _ = fs::remove_file(self.directory.join(EXE));
            let _ = fs::remove_dir(&self.directory);
        }
    }
}
