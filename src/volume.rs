// The master volume of the default speaker or headset
use std::{cell::Cell, time::Instant};
use windows::Win32::{
    Media::Audio::{
        Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender,
    },
    System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx},
};

thread_local! {
    // (level 0..1, muted, when it was read)
    static CACHE: Cell<Option<(f32, bool, Instant)>> = const { Cell::new(None) };
}

// Asked fresh each time, so switching to a headset just works
fn endpoint() -> Option<IAudioEndpointVolume> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); // no-op after the first
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        device.Activate(CLSCTX_ALL, None).ok()
    }
}

// (level, muted), re-read at most twice a second so animations stay cheap
pub fn get() -> (f32, bool) {
    if let Some((level, muted, at)) = CACHE.get() {
        if at.elapsed().as_millis() < 500 {
            return (level, muted);
        }
    }
    let read = endpoint().and_then(|e| unsafe {
        Some((
            e.GetMasterVolumeLevelScalar().ok()?,
            e.GetMute().ok()?.as_bool(),
        ))
    });
    let (level, muted) = read.unwrap_or((0.0, false));
    CACHE.set(Some((level, muted, Instant::now())));
    (level, muted)
}

pub fn set(level: f32) {
    let level = level.clamp(0.0, 1.0);
    let Some(endpoint) = endpoint() else { return };
    unsafe {
        let _ = endpoint.SetMasterVolumeLevelScalar(level, std::ptr::null());
        let _ = endpoint.SetMute(false, std::ptr::null());
    }
    CACHE.set(Some((level, false, Instant::now())));
}

pub fn toggle_mute() {
    let (level, muted) = get();
    let Some(endpoint) = endpoint() else { return };
    unsafe {
        let _ = endpoint.SetMute(!muted, std::ptr::null());
    }
    CACHE.set(Some((level, !muted, Instant::now())));
}

// One notch of the mouse wheel
pub fn step(down: bool) {
    set(get().0 + if down { -0.04 } else { 0.04 });
}
