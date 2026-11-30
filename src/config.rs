use serde::{Deserialize, Serialize};
use std::{env, fs, io, path::PathBuf};

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    pub autostart: bool,
    pub live_emotions: bool,
    pub hide_to_tongue: bool,
    pub x: f32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            autostart: false,
            live_emotions: true,
            hide_to_tongue: true,
            x: 0.5,
        }
    }
}

impl Config {
    pub fn load() -> Self {
        let path = match config_path() {
            Ok(path) => path,
            Err(_) => return Self::migrate(),
        };
        match fs::read(&path) {
            Ok(bytes) => {
                let mut config: Self =
                    serde_json::from_slice(&bytes).unwrap_or_else(|_| Self::migrate());
                config.x = valid_position(config.x);
                config
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let config = Self::migrate();
                let _ = config.save();
                config
            }
            Err(_) => Self::migrate(),
        }
    }

    fn migrate() -> Self {
        let mut config = Self {
            autostart: crate::controls::autostart(),
            ..Self::default()
        };
        if let Some(root) = env::var_os("LOCALAPPDATA") {
            let old = PathBuf::from(root).join("DesktopNotch");
            let read = |file| -> Option<serde_json::Value> {
                serde_json::from_slice(&fs::read(old.join(file)).ok()?).ok()
            };
            if let Some(enabled) = read("mascot.json").and_then(|json| json["enabled"].as_bool()) {
                config.live_emotions = enabled;
            }
            if let Some(x) = read("position.json").and_then(|json| json["x"].as_f64()) {
                config.x = valid_position(x as f32);
            }
        }
        config
    }

    pub fn save(self) -> io::Result<()> {
        let path = config_path()?;
        let parent = path.parent().expect("DesktopNotch config directory");
        fs::create_dir_all(parent)?;
        let pending = path.with_extension("tmp");
        let mut bytes = serde_json::to_vec_pretty(&self)?;
        bytes.push(b'\n');
        fs::write(&pending, bytes)?;
        fs::rename(pending, path)
    }
}

fn valid_position(x: f32) -> f32 {
    if (0.0..=1.0).contains(&x) { x } else { 0.5 }
}

fn config_path() -> io::Result<PathBuf> {
    let appdata =
        env::var_os("APPDATA").ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "APPDATA"))?;
    Ok(PathBuf::from(appdata)
        .join("DesktopNotch")
        .join("config.json"))
}
