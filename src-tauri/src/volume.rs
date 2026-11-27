use windows::Win32::{
    Media::Audio::{
        Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender,
    },
    System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx},
};

fn endpoint() -> Option<IAudioEndpointVolume> {
    unsafe {
        // no-op if COM is already initialized on this thread
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);

        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;

        device
            .Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
            .ok()
    }
}

#[tauri::command]
pub fn get_volume() -> Option<u32> {
    let level = unsafe { endpoint()?.GetMasterVolumeLevelScalar().ok()? };
    Some((level * 100.0).round() as u32)
}

#[tauri::command]
pub fn set_volume(level: u32) {
    if let Some(endpoint) = endpoint() {
        unsafe {
            let _ = endpoint
                .SetMasterVolumeLevelScalar(level.min(100) as f32 / 100.0, std::ptr::null());
        }
    }
}
