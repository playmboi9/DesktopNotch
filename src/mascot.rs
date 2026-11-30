use std::{
    env, fs, io,
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq)]
pub struct Eyes {
    pub width: f32,
    pub height: f32,
    pub smile: f32,
    pub lean: f32,
    pub look: (f32, f32),
    pub blink: f32,
    pub dizzy: f32,
    pub orbit: f32,
}

impl Eyes {
    const REST: Self = Self {
        width: 8.0,
        height: 11.0,
        smile: 0.0,
        lean: 0.0,
        look: (0.0, 0.0),
        blink: 0.0,
        dizzy: 0.0,
        orbit: 0.0,
    };

    pub fn center(opening: f32, idle: f32) -> f32 {
        let compact = crate::paint::WIDTH * 0.5 + 69.0 * idle;
        compact + (535.0 - compact) * opening
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reaction {
    Media,
    Toast,
    Snap,
    Dizzy,
    Drop,
    Timer,
}

impl Reaction {
    fn duration(self) -> Duration {
        Duration::from_millis(match self {
            Self::Media => 450,
            Self::Toast => 550,
            Self::Snap => 1000,
            Self::Dizzy => 1350,
            Self::Drop => 680,
            Self::Timer => 1400,
        })
    }
}

pub struct Input {
    pub offset: Option<(f32, f32)>,
    pub file: bool,
    pub drag_speed: Option<f32>,
    pub low_battery: bool,
    pub music_phase: Option<f32>,
}

pub struct Mascot {
    pub enabled: bool,
    pub eyes: Eyes,
    pub sleeping: bool,
    reaction: Option<(Reaction, Instant)>,
    blink_due: Instant,
    blink_started: Option<Instant>,
    blink_interval: usize,
}

impl Mascot {
    pub fn new() -> Self {
        let enabled = config_path()
            .ok()
            .and_then(|path| fs::read_to_string(path).ok())
            .and_then(|json| {
                let (key, value) = json
                    .trim()
                    .strip_prefix('{')?
                    .strip_suffix('}')?
                    .split_once(':')?;
                if key.trim() != "\"enabled\"" {
                    return None;
                }
                value.trim().parse::<bool>().ok()
            })
            .unwrap_or(true);
        Self {
            enabled,
            eyes: Eyes::REST,
            sleeping: false,
            reaction: None,
            blink_due: Instant::now() + Duration::from_millis(4700),
            blink_started: None,
            blink_interval: 0,
        }
    }

    pub fn toggle(&mut self) -> io::Result<()> {
        let path = config_path()?;
        fs::create_dir_all(path.parent().expect("mascot config directory"))?;
        let pending = path.with_extension("tmp");
        let enabled = !self.enabled;
        fs::write(&pending, format!("{{\"enabled\":{enabled}}}\n"))?;
        fs::rename(pending, path)?;
        self.enabled = enabled;
        self.eyes = Eyes::REST;
        self.reaction = None;
        self.blink_started = None;
        self.blink_due = Instant::now() + Duration::from_millis(4700);
        Ok(())
    }

    pub fn react(&mut self, reaction: Reaction) {
        let now = Instant::now();
        if self.enabled
            && !self.reaction.is_some_and(|(current, started)| {
                current > reaction && now.duration_since(started) < current.duration()
            })
        {
            self.reaction = Some((reaction, now));
            self.blink_started = None;
        }
    }

    pub fn update(&mut self, now: Instant, dt: f32, motion: bool, input: Input) -> bool {
        let mut eyes = Eyes::REST;
        let mut pulsing = false;
        let mut resting = false;
        let offset = input
            .offset
            .filter(|(x, y)| input.file || x.hypot(*y) <= 180.0);
        if let Some((x, y)) = offset {
            eyes.look = ((x / 32.0).clamp(-3.1, 3.1), (y / 36.0).clamp(-2.0, 2.0));
        }
        if self.reaction.is_some_and(|(reaction, started)| {
            now.saturating_duration_since(started) >= reaction.duration()
        }) {
            self.reaction = None;
        }
        match self.reaction {
            Some((Reaction::Dizzy, started)) => {
                let t = (now.saturating_duration_since(started).as_secs_f32() / 1.35).min(1.0);
                let strength = (1.0 - t).powf(0.7);
                eyes.width = 8.7;
                eyes.height = 9.6;
                eyes.dizzy = strength;
                if motion {
                    // Angular velocity falls as the pupils return to rest.
                    eyes.orbit = (2.0 * t - t * t) * std::f32::consts::TAU * 2.1;
                    eyes.lean = eyes.orbit.sin() * strength * 1.4;
                    eyes.look = (
                        eyes.orbit.sin() * strength * 2.1,
                        eyes.orbit.cos() * strength,
                    );
                    pulsing = true;
                }
            }
            Some((reaction @ (Reaction::Snap | Reaction::Drop | Reaction::Timer), started)) => {
                let elapsed = now.saturating_duration_since(started).as_secs_f32();
                eyes.width = 2.7;
                eyes.height = 2.7;
                eyes.smile = 1.0;
                if motion && reaction == Reaction::Timer {
                    let pulse = (elapsed * 15.0).sin();
                    eyes.width += 0.55 * pulse;
                    eyes.height = eyes.width;
                    eyes.look.1 -= 1.1 * pulse;
                    pulsing = true;
                } else if reaction == Reaction::Drop {
                    eyes.look.1 -= 1.4;
                }
            }
            _ if input.file => {
                eyes.width = 8.7;
                eyes.height = 13.4;
            }
            _ if let Some(speed) = input.drag_speed => {
                let lean = (speed / 1100.0).clamp(-1.0, 1.0);
                eyes.width = 9.5 - 3.8 * lean.abs();
                eyes.height = 12.2 - 5.0 * lean.abs();
                eyes.lean = 2.5 * lean;
                eyes.look.0 = 2.0 * lean;
            }
            Some((reaction @ (Reaction::Toast | Reaction::Media), _)) => {
                eyes.look = if reaction == Reaction::Toast {
                    (-3.8, 1.8)
                } else {
                    (-3.0, 0.0)
                };
                eyes.height = 12.0;
            }
            _ if self.sleeping => {
                eyes.width = 4.0;
                eyes.height = 4.0;
                eyes.smile = 0.32;
                eyes.look = (0.0, 1.8);
            }
            _ => {
                resting = true;
                if input.low_battery {
                    eyes.width = 6.0;
                    eyes.height = 6.0;
                    eyes.smile = 0.26;
                    eyes.lean = -1.0;
                    eyes.look.1 += 1.0;
                }
                if motion && let Some(phase) = input.music_phase {
                    let beat = 0.5 + 0.5 * phase.cos();
                    eyes.height -= 1.15 * beat;
                    eyes.look.1 += 0.9 * beat;
                    eyes.lean += 0.45 * phase.sin();
                    pulsing = true;
                }
            }
        }

        if !motion || !resting {
            self.blink_started = None;
        } else if self.blink_started.is_none() && now >= self.blink_due {
            const INTERVALS: [u64; 5] = [5320, 4210, 5840, 4670, 5550];
            self.blink_started = Some(now);
            self.blink_due = now + Duration::from_millis(INTERVALS[self.blink_interval]);
            self.blink_interval = (self.blink_interval + 1) % INTERVALS.len();
        }
        if let Some(started) = self.blink_started {
            let ms = now.saturating_duration_since(started).as_secs_f32() * 1000.0;
            if ms >= 180.0 {
                self.blink_started = None;
            } else {
                eyes.blink = (ms / 58.0).min((180.0 - ms) / 105.0).min(1.0);
            }
        }

        if motion {
            let track = |value, target| crate::approach(value, target, dt);
            self.eyes.width = track(self.eyes.width, eyes.width);
            self.eyes.height = track(self.eyes.height, eyes.height);
            self.eyes.smile = track(self.eyes.smile, eyes.smile);
            self.eyes.lean = track(self.eyes.lean, eyes.lean);
            self.eyes.look.0 = track(self.eyes.look.0, eyes.look.0);
            self.eyes.look.1 = track(self.eyes.look.1, eyes.look.1);
            self.eyes.blink = eyes.blink;
            self.eyes.dizzy = track(self.eyes.dizzy, eyes.dizzy);
            if eyes.dizzy > 0.0 || self.eyes.dizzy == 0.0 {
                self.eyes.orbit = eyes.orbit;
            }
        } else {
            self.eyes = eyes;
        }
        pulsing || self.blink_started.is_some() || self.eyes != eyes
    }
}

fn config_path() -> io::Result<PathBuf> {
    let root = env::var_os("LOCALAPPDATA")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "LOCALAPPDATA"))?;
    Ok(PathBuf::from(root).join("DesktopNotch").join("mascot.json"))
}
