use std::{
    sync::mpsc::{self, Sender},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use windows::{
    Foundation::TypedEventHandler,
    Media::Control::{
        CurrentSessionChangedEventArgs, GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
        MediaPropertiesChangedEventArgs, PlaybackInfoChangedEventArgs,
        TimelinePropertiesChangedEventArgs,
    },
    Storage::Streams::DataReader,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize},
};

const MAX_ART_BYTES: u32 = 2_000_000;
const WIN_EPOCH_OFFSET_TICKS: i64 = 116_444_736_000_000_000;

/// Ordered by priority: a merged burst keeps the strongest signal.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sig {
    Update,
    Refresh,
    Session,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaInfo {
    title: String,
    artist: String,
    album: String,
    app_id: String,
    playing: bool,
    duration_ms: u64,
    /// position at the moment of emit; the UI extrapolates from here
    position_ms: u64,
}

pub enum Ctl {
    Toggle,
    Next,
    Prev,
    Seek(u64),
}

pub struct MediaHandle {
    sig: Sender<Sig>,
    ctl: Sender<Ctl>,
}

impl MediaHandle {
    fn send(&self, c: Ctl) {
        let _ = self.ctl.send(c);
        let _ = self.sig.send(Sig::Update); // wakes the media thread
    }
}

#[tauri::command]
pub fn media_refresh(handle: State<'_, MediaHandle>) {
    let _ = handle.sig.send(Sig::Refresh);
}

#[tauri::command]
pub fn media_toggle(handle: State<'_, MediaHandle>) {
    handle.send(Ctl::Toggle);
}

#[tauri::command]
pub fn media_next(handle: State<'_, MediaHandle>) {
    handle.send(Ctl::Next);
}

#[tauri::command]
pub fn media_prev(handle: State<'_, MediaHandle>) {
    handle.send(Ctl::Prev);
}

#[tauri::command]
pub fn media_seek(handle: State<'_, MediaHandle>, position_ms: u64) {
    handle.send(Ctl::Seek(position_ms));
}

fn run(session: &Session, c: Ctl) {
    match c {
        Ctl::Toggle => {
            let _ = session.TryTogglePlayPauseAsync();
        }
        Ctl::Next => {
            let _ = session.TrySkipNextAsync();
        }
        Ctl::Prev => {
            let _ = session.TrySkipPreviousAsync();
        }
        Ctl::Seek(ms) => {
            let _ = session.TryChangePlaybackPositionAsync(ms as i64 * 10_000);
        }
    }
}

fn now_ticks() -> i64 {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    ms * 10_000 + WIN_EPOCH_OFFSET_TICKS
}

fn read_info(session: &Session) -> Option<MediaInfo> {
    let props = session.TryGetMediaPropertiesAsync().ok()?.get().ok()?;
    let playing = session.GetPlaybackInfo().ok()?.PlaybackStatus().ok()? == Status::Playing;
    let timeline = session.GetTimelineProperties().ok()?;

    let start = timeline.StartTime().map(|t| t.Duration).unwrap_or(0);
    let end = timeline.EndTime().map(|t| t.Duration).unwrap_or(0);
    let duration = (end - start).max(0);

    let mut pos = timeline.Position().map(|t| t.Duration).unwrap_or(0);
    let updated = timeline
        .LastUpdatedTime()
        .map(|t| t.UniversalTime)
        .unwrap_or(0);

    // Windows reports position as of LastUpdatedTime, so catch up to "now"
    if playing && updated > 0 {
        pos += (now_ticks() - updated).max(0);
    }
    if duration > 0 {
        pos = pos.clamp(0, duration);
    }

    Some(MediaInfo {
        title: props.Title().ok()?.to_string(),
        artist: props.Artist().map(|s| s.to_string()).unwrap_or_default(),
        album: props
            .AlbumTitle()
            .map(|s| s.to_string())
            .unwrap_or_default(),
        app_id: session
            .SourceAppUserModelId()
            .map(|s| s.to_string())
            .unwrap_or_default(),
        playing,
        duration_ms: (duration / 10_000) as u64,
        position_ms: (pos.max(0) / 10_000) as u64,
    })
}

fn read_art(session: &Session) -> Option<String> {
    let props = session.TryGetMediaPropertiesAsync().ok()?.get().ok()?;
    let stream = props.Thumbnail().ok()?.OpenReadAsync().ok()?.get().ok()?;

    let size = stream.Size().ok()? as u32;
    if size == 0 || size > MAX_ART_BYTES {
        return None;
    }

    let mime = stream
        .ContentType()
        .map(|s| s.to_string())
        .unwrap_or_default();
    let mime = if mime.is_empty() {
        "image/jpeg".into()
    } else {
        mime
    };

    let reader = DataReader::CreateDataReader(&stream).ok()?;
    reader.LoadAsync(size).ok()?.get().ok()?;

    let mut buf = vec![0u8; size as usize];
    reader.ReadBytes(&mut buf).ok()?;

    Some(format!("data:{mime};base64,{}", STANDARD.encode(buf)))
}

/// Holds the event registrations for one session; unsubscribes on drop.
struct Binding {
    session: Session,
    tokens: (i64, i64, i64),
}

impl Drop for Binding {
    fn drop(&mut self) {
        let _ = self.session.RemoveMediaPropertiesChanged(self.tokens.0);
        let _ = self.session.RemovePlaybackInfoChanged(self.tokens.1);
        let _ = self.session.RemoveTimelinePropertiesChanged(self.tokens.2);
    }
}

fn bind(session: Session, tx: &Sender<Sig>) -> Option<Binding> {
    let (a, b, c) = (tx.clone(), tx.clone(), tx.clone());

    let t0 = session
        .MediaPropertiesChanged(
            &TypedEventHandler::<Session, MediaPropertiesChangedEventArgs>::new(move |_, _| {
                let _ = a.send(Sig::Update);
                Ok(())
            }),
        )
        .ok()?;
    let t1 = session
        .PlaybackInfoChanged(
            &TypedEventHandler::<Session, PlaybackInfoChangedEventArgs>::new(move |_, _| {
                let _ = b.send(Sig::Update);
                Ok(())
            }),
        )
        .ok()?;
    let t2 = session
        .TimelinePropertiesChanged(&TypedEventHandler::<
            Session,
            TimelinePropertiesChangedEventArgs,
        >::new(move |_, _| {
            let _ = c.send(Sig::Update);
            Ok(())
        }))
        .ok()?;

    Some(Binding {
        session,
        tokens: (t0, t1, t2),
    })
}

pub fn start(app: AppHandle) -> MediaHandle {
    let (tx, rx) = mpsc::channel::<Sig>();
    let (ctl_tx, ctl_rx) = mpsc::channel::<Ctl>();
    let handle = MediaHandle {
        sig: tx.clone(),
        ctl: ctl_tx,
    };

    thread::spawn(move || {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }

        let Some(manager) = Manager::RequestAsync().ok().and_then(|op| op.get().ok()) else {
            return;
        };

        let t = tx.clone();
        let _ = manager.CurrentSessionChanged(&TypedEventHandler::<
            Manager,
            CurrentSessionChangedEventArgs,
        >::new(move |_, _| {
            let _ = t.send(Sig::Session);
            Ok(())
        }));

        let mut binding: Option<Binding> = None;
        let mut key = String::new();
        let mut art_sent = false;
        let mut sig = Sig::Session;

        loop {
            if sig == Sig::Session {
                binding = manager.GetCurrentSession().ok().and_then(|s| bind(s, &tx));
            }

            while let Ok(c) = ctl_rx.try_recv() {
                if let Some(b) = &binding {
                    run(&b.session, c);
                }
            }

            let info = binding.as_ref().and_then(|b| read_info(&b.session));

            match (&info, &binding) {
                (Some(i), Some(b)) => {
                    let k = format!("{}\u{1}{}\u{1}{}", i.title, i.artist, i.album);

                    if k != key {
                        key = k;
                        art_sent = false;
                        let _ = app.emit("media-art", None::<String>);
                    }
                    if sig == Sig::Refresh {
                        art_sent = false;
                    }
                    // art can arrive late, so retry on later events until we get it
                    if !art_sent {
                        if let Some(art) = read_art(&b.session) {
                            art_sent = true;
                            let _ = app.emit("media-art", Some(art));
                        }
                    }

                    let _ = app.emit("media-update", Some(i));
                }
                _ => {
                    if !key.is_empty() {
                        key.clear();
                        let _ = app.emit("media-art", None::<String>);
                    }
                    art_sent = false;
                    let _ = app.emit("media-update", None::<MediaInfo>);
                }
            }

            // sleep until something happens, then merge the burst
            sig = match rx.recv() {
                Ok(s) => s,
                Err(_) => break,
            };
            while let Ok(next) = rx.recv_timeout(Duration::from_millis(80)) {
                sig = sig.max(next);
            }
        }
    });

    handle
}
