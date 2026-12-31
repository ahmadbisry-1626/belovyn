use std::{
    sync::{
        Arc, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Sender},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::{
    Foundation::TypedEventHandler,
    Graphics::Imaging::*,
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    },
    Storage::Streams::IRandomAccessStreamWithContentType,
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize},
        UI::WindowsAndMessaging::{PostMessageW, WM_APP},
    },
};

pub const WM_MEDIA: u32 = WM_APP + 2;
pub const ART: u32 = 192; // square cover in pixels
pub const DEFAULT_TINT: u32 = 0xD4BBFF; // lavender, when there is no cover
const WIN_EPOCH_OFFSET_TICKS: i64 = 116_444_736_000_000_000;

#[derive(Clone)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub duration_ms: u64,
    position_ms: u64,
    read_at: Instant,
    pub art: Option<Arc<Vec<u8>>>,
    pub art_id: u64, // 0 = no art, changes only when a new cover is decoded
    pub tint: u32,   // accent color picked from the cover
}

impl Track {
    pub fn position(&self) -> u64 {
        let passed = |since: Instant| {
            if self.playing {
                since.elapsed().as_millis() as u64
            } else {
                0
            }
        };
        let reported = (self.position_ms + passed(self.read_at)).min(self.duration_ms);
        // ignore the player's old spot right after a seek
        match *seeking() {
            Some((target, at)) if at.elapsed() < SEEK_HOLD => {
                let expected = (target + passed(at)).min(self.duration_ms);
                if reported.abs_diff(expected) > 1000 {
                    expected
                } else {
                    reported
                }
            }
            _ => reported,
        }
    }
}

#[derive(Clone, Copy)]
pub enum Control {
    Toggle,
    Next,
    Prev,
    Seek(u64),
}

enum Msg {
    Changed,
    SessionChanged,
    Control(Control),
}

static NOW: Mutex<Option<Track>> = Mutex::new(None);
static SENDER: OnceLock<Sender<Msg>> = OnceLock::new();
static ART_ID: AtomicU64 = AtomicU64::new(1);
// where we asked the player to go, and when
static SEEKING: Mutex<Option<(u64, Instant)>> = Mutex::new(None);
const SEEK_HOLD: Duration = Duration::from_secs(2);

fn seeking() -> MutexGuard<'static, Option<(u64, Instant)>> {
    SEEKING.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn now() -> MutexGuard<'static, Option<Track>> {
    NOW.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn send(control: Control) {
    *seeking() = match control {
        Control::Seek(ms) => Some((ms, Instant::now())),
        _ => None, // play, pause or skip: trust the player again
    };
    if let Some(tx) = SENDER.get() {
        let _ = tx.send(Msg::Control(control));
    }
}

fn run(session: &Session, control: Control) {
    let _ = match control {
        Control::Toggle => session.TryTogglePlayPauseAsync(),
        Control::Next => session.TrySkipNextAsync(),
        Control::Prev => session.TrySkipPreviousAsync(),
        Control::Seek(ms) => session.TryChangePlaybackPositionAsync(ms as i64 * 10_000),
    };
}

fn read(session: &Session) -> Option<Track> {
    let props = session.TryGetMediaPropertiesAsync().ok()?.get().ok()?;
    let playing = session.GetPlaybackInfo().ok()?.PlaybackStatus().ok()? == Status::Playing;
    let timeline = session.GetTimelineProperties().ok()?;

    let start = timeline.StartTime().map(|t| t.Duration).unwrap_or(0);
    let end = timeline.EndTime().map(|t| t.Duration).unwrap_or(0);
    let duration = (end - start).max(0);
    let mut position = timeline.Position().map(|t| t.Duration).unwrap_or(0);
    let updated = timeline
        .LastUpdatedTime()
        .map(|t| t.UniversalTime)
        .unwrap_or(0);
    if playing && updated > 0 {
        let unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let ticks = (unix.as_nanos() / 100) as i64 + WIN_EPOCH_OFFSET_TICKS;
        position += (ticks - updated).max(0);
    }

    Some(Track {
        title: props.Title().ok()?.to_string(),
        artist: props.Artist().map(|s| s.to_string()).unwrap_or_default(),
        playing,
        duration_ms: (duration / 10_000) as u64,
        position_ms: (position.max(0) / 10_000) as u64,
        read_at: Instant::now(),
        art: None,
        art_id: 0,
        tint: DEFAULT_TINT,
    })
}

// Decode, shrink and center-crop the cover so it stays tiny in memory
fn read_art(session: &Session) -> windows::core::Result<Vec<u8>> {
    let props = session.TryGetMediaPropertiesAsync()?.get()?;
    decode_square(&props.Thumbnail()?.OpenReadAsync()?.get()?)
}

// Any Windows image stream to ART x ART pixels (also used for app icons)
pub fn decode_square(
    stream: &IRandomAccessStreamWithContentType,
) -> windows::core::Result<Vec<u8>> {
    let decoder = BitmapDecoder::CreateAsync(stream)?.get()?;
    let (w, h) = (decoder.PixelWidth()?.max(1), decoder.PixelHeight()?.max(1));
    let short = w.min(h);
    let (sw, sh) = ((w * ART).div_ceil(short), (h * ART).div_ceil(short));

    let transform = BitmapTransform::new()?;
    transform.SetScaledWidth(sw)?;
    transform.SetScaledHeight(sh)?;
    transform.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
    transform.SetBounds(BitmapBounds {
        X: (sw - ART) / 2,
        Y: (sh - ART) / 2,
        Width: ART,
        Height: ART,
    })?;
    let data = decoder
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Premultiplied,
            &transform,
            ExifOrientationMode::IgnoreExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )?
        .get()?;
    Ok(data.DetachPixelData()?.to_vec())
}

// A pastel version of the cover's main color, favoring vivid pixels
fn tint(pixels: &[u8]) -> u32 {
    let mut sum = [0.0_f32; 4]; // red, green, blue, weight
    for p in pixels.chunks_exact(4).step_by(4) {
        let [b, g, r] = [p[0], p[1], p[2]].map(|c| f32::from(c) / 255.0);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let sat = if max > 0.0 { (max - min) / max } else { 0.0 };
        let weight = 0.02 + sat * sat * max;
        for (total, value) in sum.iter_mut().zip([r, g, b, 1.0]) {
            *total += value * weight;
        }
    }
    let [r, g, b, weight] = sum;
    let [r, g, b] = [r, g, b].map(|c| c / weight.max(0.001));
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let spread = max - min;
    let saturation = spread / (1.0 - (max + min - 1.0).abs()).max(0.001);
    if saturation < 0.08 {
        return 0xC8C0D6; // black and white cover
    }
    // same hue, fixed lightness so it reads well on the dark panel
    let chroma = (1.0 - (2.0_f32 * 0.76 - 1.0).abs()) * saturation.clamp(0.45, 0.85);
    let low = 0.76 - chroma / 2.0;
    let channel = |c: f32| ((low + (c - min) / spread * chroma) * 255.0).round() as u32;
    channel(r) << 16 | channel(g) << 8 | channel(b)
}

// Keeps the event subscriptions for one player, unsubscribes on drop
struct Binding {
    session: Session,
    tokens: [i64; 3],
}

impl Drop for Binding {
    fn drop(&mut self) {
        let _ = self.session.RemoveMediaPropertiesChanged(self.tokens[0]);
        let _ = self.session.RemovePlaybackInfoChanged(self.tokens[1]);
        let _ = self.session.RemoveTimelinePropertiesChanged(self.tokens[2]);
    }
}

fn bind(session: Session, tx: &Sender<Msg>) -> windows::core::Result<Binding> {
    let (a, b, c) = (tx.clone(), tx.clone(), tx.clone());
    let tokens = [
        session.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
            let _ = a.send(Msg::Changed);
            Ok(())
        }))?,
        session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
            let _ = b.send(Msg::Changed);
            Ok(())
        }))?,
        session.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
            let _ = c.send(Msg::Changed);
            Ok(())
        }))?,
    ];
    Ok(Binding { session, tokens })
}

// Event driven: the thread sleeps until Windows or a button wakes it
pub fn start(hwnd: HWND) {
    let (tx, rx) = mpsc::channel();
    let _ = SENDER.set(tx.clone());
    let window = hwnd.0 as isize;

    thread::spawn(move || {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let Ok(manager) = Manager::RequestAsync().and_then(|op| op.get()) else {
            return;
        };
        let changed = tx.clone();
        let _ = manager.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            let _ = changed.send(Msg::SessionChanged);
            Ok(())
        }));

        let mut binding: Option<Binding> = None;
        let mut rebind = true;
        loop {
            if rebind {
                binding = manager.GetCurrentSession().and_then(|s| bind(s, &tx)).ok();
                let app = binding
                    .as_ref()
                    .and_then(|b| b.session.SourceAppUserModelId().ok());
                crate::volume::follow(app.map(|id| id.to_string()).unwrap_or_default());
            }

            let mut track = binding.as_ref().and_then(|b| read(&b.session));
            if let (Some(track), Some(b)) = (&mut track, &binding) {
                let cached = now()
                    .as_ref()
                    .filter(|old| old.title == track.title && old.artist == track.artist)
                    .map(|old| (old.art.clone(), old.art_id));
                if cached.is_none() {
                    *seeking() = None; // new song
                }
                if let Some((Some(art), id)) = cached {
                    track.art = Some(art);
                    track.art_id = id;
                } else if let Ok(art) = read_art(&b.session) {
                    track.art_id = ART_ID.fetch_add(1, Ordering::Relaxed);
                    track.art = Some(Arc::new(art));
                }
                track.tint = track.art.as_deref().map_or(DEFAULT_TINT, |a| tint(a));
            }
            *now() = track;
            crate::lyrics::request(window);
            unsafe {
                let hwnd = HWND(window as *mut _);
                let _ = PostMessageW(Some(hwnd), WM_MEDIA, WPARAM(0), LPARAM(0));
            }

            // sleep, then merge the burst of events
            let Ok(first) = rx.recv() else { break };
            rebind = false;
            let mut next = Some(first);
            while let Some(msg) = next {
                match msg {
                    Msg::SessionChanged => rebind = true,
                    Msg::Control(control) => {
                        if let Some(b) = &binding {
                            run(&b.session, control);
                        }
                    }
                    Msg::Changed => {}
                }
                next = rx.recv_timeout(Duration::from_millis(80)).ok();
            }
        }
    });
}
