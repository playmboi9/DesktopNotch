use std::{
    sync::Arc,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionMediaProperties as Properties,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Playback,
    },
    Storage::Streams::DataReader,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};
use windows_sys::Win32::{
    Foundation::FILETIME, System::SystemInformation::GetSystemTimeAsFileTime,
};

pub const TICKS_PER_SECOND: i64 = 10_000_000;

#[derive(Clone, Copy)]
pub enum Command {
    Previous,
    Toggle,
    Next,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Track {
    pub source: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub timeline: Option<Timeline>,
    pub cover: Option<Arc<[u8]>>,
}

#[derive(PartialEq, Eq)]
struct TrackKey {
    source: String,
    title: String,
    artist: String,
    album: String,
    album_artist: String,
    number: i32,
}

#[derive(Default)]
struct Artwork {
    track: Option<TrackKey>,
    cover: Option<Arc<[u8]>>,
    previous_cover: Option<Arc<[u8]>>,
    next_read: Option<Instant>,
}

impl Artwork {
    fn read(&mut self, track: TrackKey, properties: &Properties) -> Option<Arc<[u8]>> {
        let now = Instant::now();
        if self.track.as_ref() != Some(&track) {
            // Some players publish the new metadata before replacing the old thumbnail.
            // A confirmed shared album may legitimately use the same image across tracks.
            self.previous_cover = match self.track.as_ref() {
                Some(old) if old.source == track.source => {
                    let same_album = !track.album.trim().is_empty()
                        && track.album == old.album
                        && track.album_artist == old.album_artist
                        && (!track.album_artist.trim().is_empty() || track.artist == old.artist);
                    if same_album && self.cover.is_some() {
                        None
                    } else {
                        self.cover.take().or(self.previous_cover.take())
                    }
                }
                _ => None,
            };
            self.cover = None;
            self.track = Some(track);
            self.next_read = None;
        }
        if self.next_read.is_none_or(|deadline| now >= deadline) {
            let cover = thumbnail(properties)
                .filter(|bytes| self.previous_cover.as_deref() != Some(bytes.as_slice()));
            self.cover = match cover {
                Some(bytes) if self.cover.as_deref() == Some(bytes.as_slice()) => self.cover.take(),
                other => other.map(Into::into),
            };
            let seconds = if self.cover.is_some() { 8 } else { 2 };
            self.next_read = Some(Instant::now() + Duration::from_secs(seconds));
        }
        self.cover.clone()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Timeline {
    pub duration: i64,
    position: i64,
    updated_at: i64,
    rate_per_mille: i64,
}

impl Timeline {
    fn read(session: &Session, rate: f64) -> Option<Self> {
        let properties = session.GetTimelineProperties().ok()?;
        let start = properties.StartTime().ok()?.Duration;
        let duration = properties.EndTime().ok()?.Duration.checked_sub(start)?;
        if duration <= 0 {
            return None;
        }
        let position = properties
            .Position()
            .ok()?
            .Duration
            .saturating_sub(start)
            .clamp(0, duration);
        Some(Self {
            duration,
            position,
            updated_at: properties
                .LastUpdatedTime()
                .map_or(0, |time| time.UniversalTime),
            rate_per_mille: (rate * 1000.0).round() as i64,
        })
    }

    pub fn elapsed(self, playing: bool) -> i64 {
        if !playing || self.updated_at <= 0 {
            return self.position;
        }
        let mut now = FILETIME::default();
        unsafe { GetSystemTimeAsFileTime(&mut now) };
        let now = ((i64::from(now.dwHighDateTime)) << 32) | i64::from(now.dwLowDateTime);
        let since_update = now.saturating_sub(self.updated_at).max(0);
        let advance = since_update.saturating_mul(self.rate_per_mille) / 1000;
        self.position.saturating_add(advance).min(self.duration)
    }
}

pub struct Feed {
    pub tracks: Receiver<Option<Track>>,
    pub commands: Sender<Command>,
}

impl Feed {
    pub fn start() -> Self {
        let (commands, input) = mpsc::channel();
        let (output, tracks) = mpsc::channel();
        let _ = thread::Builder::new()
            .name("notch-media".into())
            .spawn(move || {
                if unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok() {
                    watch(input, output);
                    unsafe {
                        RoUninitialize();
                    }
                }
            });
        Self { tracks, commands }
    }
}

fn watch(input: Receiver<Command>, output: Sender<Option<Track>>) {
    let mut manager = None;
    let mut previous: Option<Track> = None;
    let mut artwork = Artwork::default();
    let mut command = None;
    loop {
        if manager.is_none() {
            manager = Manager::RequestAsync()
                .and_then(|request| request.join())
                .ok();
        }
        let current = manager.as_ref().and_then(selected_session);
        if let (Some(action), Some(session)) = (command.take(), current.as_ref()) {
            let operation = match action {
                Command::Previous => session.TrySkipPreviousAsync(),
                Command::Toggle => session.TryTogglePlayPauseAsync(),
                Command::Next => session.TrySkipNextAsync(),
            };
            let _ = operation.and_then(|result| result.join());
        }
        let next = current.and_then(|session| {
            let playback = session.GetPlaybackInfo().ok();
            let playing = playback
                .as_ref()
                .and_then(|info| info.PlaybackStatus().ok())
                == Some(Playback::Playing);
            let rate = playback
                .and_then(|info| info.PlaybackRate().ok())
                .and_then(|rate| rate.Value().ok())
                .filter(|rate| rate.is_finite() && *rate > 0.0)
                .unwrap_or(1.0);
            let source = session.SourceAppUserModelId().ok()?.to_string();
            let properties = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
            let title = properties
                .Title()
                .map(|s| s.to_string())
                .unwrap_or_default();
            let artist = properties
                .Artist()
                .map(|s| s.to_string())
                .unwrap_or_default();
            if title.trim().is_empty() && !playing {
                return None;
            }
            let cover = artwork.read(
                TrackKey {
                    source: source.clone(),
                    title: title.clone(),
                    artist: artist.clone(),
                    album: properties
                        .AlbumTitle()
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                    album_artist: properties
                        .AlbumArtist()
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                    number: properties.TrackNumber().unwrap_or_default(),
                },
                &properties,
            );
            Some(Track {
                source,
                title,
                artist,
                playing,
                timeline: Timeline::read(&session, rate),
                cover,
            })
        });
        if next != previous {
            previous = next.clone();
            if output.send(next).is_err() {
                break;
            }
        }
        let interval = if manager.is_some() { 700 } else { 2500 };
        match input.recv_timeout(Duration::from_millis(interval)) {
            Ok(action) => command = Some(action),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn selected_session(manager: &Manager) -> Option<Session> {
    let current = manager.GetCurrentSession().ok();
    if current.as_ref().is_some_and(is_playing) {
        return current;
    }
    manager
        .GetSessions()
        .ok()
        .and_then(|sessions| sessions.into_iter().find(is_playing))
        .or(current)
}

fn is_playing(session: &Session) -> bool {
    session
        .GetPlaybackInfo()
        .and_then(|info| info.PlaybackStatus())
        == Ok(Playback::Playing)
}

fn thumbnail(properties: &Properties) -> Option<Vec<u8>> {
    let stream = properties
        .Thumbnail()
        .ok()?
        .OpenReadAsync()
        .ok()?
        .join()
        .ok()?;
    let size = stream.Size().ok()?;
    if size == 0 || size > 4 * 1024 * 1024 {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    let read = reader.LoadAsync(size as u32).ok()?.join().ok()?;
    let mut bytes = vec![0; read as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    (!bytes.is_empty()).then_some(bytes)
}
