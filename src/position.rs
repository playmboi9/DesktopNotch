use std::{
    env, fs,
    path::PathBuf,
    time::{Duration, Instant},
};

use crate::paint::WIDTH;

pub const ANCHORS: [f32; 3] = [0.33, 0.50, 0.67];
const EDGE_MARGIN: f32 = 12.0;
const SNAP_DISTANCE: f32 = 46.0;

struct Hold {
    pointer: f32,
    pointer_y: f32,
    center: f32,
    moving: bool,
    moved_vertically: bool,
    began: Instant,
    shake: Shake,
}

struct Shake {
    sample: (f32, Instant),
    window: Instant,
    direction: i8,
    reversals: u8,
    last_shake: Option<Instant>,
}

impl Shake {
    fn new(pointer: f32) -> Self {
        let now = Instant::now();
        Self {
            sample: (pointer, now),
            window: now,
            direction: 0,
            reversals: 0,
            last_shake: None,
        }
    }

    fn update(&mut self, pointer: f32) -> bool {
        let now = Instant::now();
        let (previous, sampled) = self.sample;
        let dx = pointer - previous;
        if dx.abs() < 4.0 {
            return false;
        }
        self.sample = (pointer, now);
        let dt = now.duration_since(sampled).as_secs_f32();
        if dt <= 0.0 || dx.abs() / dt < 825.0 {
            return false;
        }
        let direction = if dx > 0.0 { 1 } else { -1 };
        if now.duration_since(self.window) > Duration::from_millis(520) {
            self.window = now;
            self.direction = direction;
            self.reversals = 0;
            return false;
        }
        if self.direction != 0 && self.direction != direction {
            self.reversals += 1;
        }
        self.direction = direction;
        if self.reversals >= 3 {
            self.reversals = 0;
            self.window = now;
            if self
                .last_shake
                .is_none_or(|last| now.duration_since(last) >= Duration::from_millis(1350))
            {
                self.last_shake = Some(now);
                return true;
            }
        }
        false
    }
}

pub enum DragMotion {
    None,
    Snap,
    Shake,
}

pub struct Position {
    pub center: f32,
    pub guides: f32,
    width: f32,
    saved: f32,
    target: f32,
    velocity: f32,
    alt: bool,
    snapped: Option<usize>,
    hold: Option<Hold>,
}

impl Position {
    pub fn new(width: f32) -> Self {
        let saved = config_path()
            .and_then(|path| fs::read_to_string(path).ok())
            .and_then(|json| {
                let (key, value) = json
                    .trim()
                    .strip_prefix('{')?
                    .strip_suffix('}')?
                    .split_once(':')?;
                if key.trim() != "\"x\"" {
                    return None;
                }
                value.trim().parse::<f32>().ok()
            })
            .filter(|x| (0.0..=1.0).contains(x))
            .unwrap_or(0.5);
        let mut position = Self {
            center: 0.0,
            guides: 0.0,
            width,
            saved,
            target: 0.0,
            velocity: 0.0,
            alt: false,
            snapped: None,
            hold: None,
        };
        position.resize(width);
        position
    }

    fn clamp(&self, center: f32) -> f32 {
        let margin = (WIDTH * 0.5 + EDGE_MARGIN).min(self.width * ANCHORS[0]);
        center.clamp(margin, self.width - margin)
    }

    pub fn resize(&mut self, width: f32) {
        self.width = width;
        self.cancel();
        self.center = self.target;
        self.velocity = 0.0;
        self.guides = 0.0;
    }

    pub fn anchors(&self) -> [f32; 3] {
        ANCHORS.map(|fraction| self.clamp(fraction * self.width))
    }

    pub fn held(&self) -> bool {
        self.hold.is_some()
    }

    pub fn begin(&mut self, pointer: f32, y: f32) {
        self.hold = Some(Hold {
            pointer,
            pointer_y: y,
            center: self.center,
            moving: false,
            moved_vertically: false,
            began: Instant::now(),
            shake: Shake::new(pointer),
        });
    }

    pub fn update(&mut self, pointer: f32, y: f32, alt: bool) -> DragMotion {
        let Some(hold) = &mut self.hold else {
            return DragMotion::None;
        };
        let delta = pointer - hold.pointer;
        hold.moved_vertically |= (y - hold.pointer_y).abs() >= 5.0;
        hold.moving |= delta.abs() >= 5.0;
        if !hold.moving {
            return DragMotion::None;
        }
        let shook = hold.shake.update(pointer);
        let desired = hold.center + delta;
        let center = self.clamp(desired);
        self.alt = alt;
        let anchors = self.anchors();
        let snap = if alt {
            anchors
                .into_iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| (a - center).abs().total_cmp(&(b - center).abs()))
                .filter(|(_, anchor)| (anchor - center).abs() <= SNAP_DISTANCE)
                .map(|(index, _)| index)
        } else {
            None
        };
        self.target = snap.map_or(center, |index| anchors[index]);
        let entered_anchor = snap.is_some() && snap != self.snapped;
        self.snapped = snap;
        if shook {
            DragMotion::Shake
        } else if entered_anchor {
            DragMotion::Snap
        } else {
            DragMotion::None
        }
    }

    pub fn drag_speed(&self) -> Option<f32> {
        self.held().then_some(self.velocity)
    }

    // Returns true for a click on the header.
    pub fn finish(&mut self) -> bool {
        self.alt = false;
        self.snapped = None;
        let Some(hold) = self.hold.take() else {
            return false;
        };
        if !hold.moving {
            return !hold.moved_vertically && hold.began.elapsed() <= Duration::from_millis(500);
        }
        self.saved = self.target / self.width;
        if let Some(path) = config_path() {
            let _ = (|| -> std::io::Result<()> {
                fs::create_dir_all(path.parent().expect("config directory"))?;
                let pending = path.with_extension("tmp");
                fs::write(&pending, format!("{{\"x\":{}}}\n", self.saved))?;
                fs::rename(pending, path)
            })();
        }
        false
    }

    pub fn cancel(&mut self) {
        self.hold = None;
        self.alt = false;
        self.snapped = None;
        self.target = self.clamp(self.saved * self.width);
    }

    pub fn stretch(&self) -> f32 {
        let bubble = 1.0 + (self.velocity.abs() * 0.000055).min(0.065);
        let available = self.center.min(self.width - self.center) - EDGE_MARGIN * 0.5;
        bubble.min((available * 2.0 / WIDTH).max(0.01))
    }

    pub fn animating(&self) -> bool {
        self.center != self.target || self.velocity != 0.0 || self.guides != crate::unit(self.alt)
    }

    pub fn step(&mut self, dt: f32, motion: bool) {
        if !motion {
            self.center = self.target;
            self.velocity = 0.0;
            self.guides = crate::unit(self.alt);
            return;
        }
        // Exact underdamped spring step, independent of the display refresh rate.
        const DAMPING: f32 = 18.0;
        const FREQUENCY: f32 = 17.0;
        let offset = self.center - self.target;
        let impulse = (self.velocity + DAMPING * offset) / FREQUENCY;
        let (sin, cos) = (FREQUENCY * dt).sin_cos();
        let decay = (-DAMPING * dt).exp();
        let next = offset * cos + impulse * sin;
        self.velocity = (FREQUENCY * (impulse * cos - offset * sin) - DAMPING * next) * decay;
        let center = self.target + next * decay;
        // The margin also gives the spring room to overshoot a resting edge position.
        let margin = self.clamp(0.0) - EDGE_MARGIN.min(self.width * 0.1);
        self.center = center.clamp(margin, self.width - margin);
        if (self.center - self.target).abs() < 0.08 && self.velocity.abs() < 1.0 {
            self.center = self.target;
            self.velocity = 0.0;
        }
        self.guides = crate::approach(self.guides, crate::unit(self.alt), dt);
    }
}

fn config_path() -> Option<PathBuf> {
    Some(
        PathBuf::from(env::var_os("LOCALAPPDATA")?)
            .join("DesktopNotch")
            .join("position.json"),
    )
}
