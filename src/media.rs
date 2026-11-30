use std::{
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::Duration,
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
    pub cover: Option<std::sync::Arc<[u8]>>,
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
            let playing = is_playing(&session);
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
            let cover = match previous.as_ref() {
                Some(old) if old.source == source && old.title == title && old.artist == artist => {
                    old.cover.clone()
                }
                _ => thumbnail(&properties).map(Into::into),
            };
            Some(Track {
                source,
                title,
                artist,
                playing,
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
    Some(bytes)
}
