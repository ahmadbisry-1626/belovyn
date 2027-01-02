// Quick Control: volume, output, brightness, stay awake and microphone
use crate::{
    eyes, fx, system, timers, toggles,
    ui::{Fonts, rgba, rounded},
};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    sync::{
        OnceLock,
        atomic::{AtomicI32, Ordering},
        mpsc::{Sender, channel},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Devices::{
            DeviceAndDriverInstallation::*, Display::*,
            FunctionDiscovery::PKEY_Device_FriendlyName, Properties::DEVPROPTYPE,
        },
        Foundation::{CloseHandle, DEVPROPKEY, HANDLE, HWND, LPARAM, POINT, PROPERTYKEY, WPARAM},
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint},
        },
        Media::Audio::{Endpoints::IAudioEndpointVolume, *},
        Storage::FileSystem::*,
        System::{
            Com::{
                CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoTaskMemFree, STGM_READ, StructuredStorage::*,
            },
            IO::DeviceIoControl,
            Power::*,
        },
        UI::WindowsAndMessaging::{PostMessageW, SetTimer, WM_APP},
    },
    core::{GUID, PCWSTR, w},
};
use windows_core::HRESULT;
use windows_numerics::Vector2;

pub const WM_CONTROLS: u32 = WM_APP + 41;
pub const MIC_TIMER: usize = 13;

const PAD: f32 = 16.0;
const GAP: f32 = 8.0;
const TOP: f32 = 92.0;
const JAR_W: f32 = 84.0;
const BODY_H: f32 = 156.0;
const OUT_H: f32 = 52.0;
const TILE_H: f32 = 44.0;
const TILES: usize = 4;
const OTHERS: usize = 2;
const BATTERY_EVERY: Duration = Duration::from_secs(60);

const SURFACE: u32 = 0x2B2635;
const INK: u32 = 0xFFF6FA;
const DARK: u32 = 0x1E1B24;
const MUTED: u32 = 0x9A93A8;
const LILAC: u32 = 0xD8BBFF;
const BUTTER: u32 = 0xFFE599;
const MINT: u32 = 0x9DF3C4;
const CORAL: u32 = 0xF08A70;

// -1 = this screen can't change brightness
static BRIGHTNESS: AtomicI32 = AtomicI32::new(-1);
static WORKER: OnceLock<Sender<Job>> = OnceLock::new();

#[derive(Clone, Copy, Default, PartialEq)]
struct Audio {
    volume: f32,
    muted: bool,
    mic_muted: Option<bool>, // None = no microphone
}

#[derive(Clone)]
struct Output {
    id: String,
    name: String, // "WH-1000XM4"
    kind: String, // "Headphones"
    headphones: bool,
    battery: Option<u8>,
}

thread_local! {
    static OUTPUTS: RefCell<Vec<Output>> = const { RefCell::new(Vec::new()) };
    static CURRENT: RefCell<String> = const { RefCell::new(String::new()) };
    static SCANNED: Cell<Option<Instant>> = const { Cell::new(None) };
    static COUNT: Cell<u32> = const { Cell::new(0) }; // active outputs
    static FIRST: Cell<usize> = const { Cell::new(0) }; // first row shown in the list
    static AUDIO: Cell<Audio> = Cell::new(Audio::default());
    static AWAKE: Cell<bool> = const { Cell::new(false) };
    static NIGHT: Cell<Option<bool>> = const { Cell::new(None) }; // None = can't control it
    static DND: Cell<Option<bool>> = const { Cell::new(None) };
    static MIC: Cell<Option<bool>> = const { Cell::new(None) }; // watched even when closed
    static QUIET: Cell<Option<bool>> = const { Cell::new(None) }; // do not disturb, watched
    static DRAGGING: Cell<Option<usize>> = const { Cell::new(None) }; // 0 = volume, 1 = brightness
    static TAP: Cell<Option<f32>> = const { Cell::new(None) }; // where the speaker icon was pressed
    static ENUMERATOR: RefCell<Option<IMMDeviceEnumerator>> = const { RefCell::new(None) };
    static KNOWN_BUF: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static UTF16_BUF: RefCell<Vec<u16>> = const { RefCell::new(Vec::new()) };
}

// ---------- audio ----------

fn devices() -> Option<IMMDeviceEnumerator> {
    ENUMERATOR.with_borrow_mut(|slot| {
        if slot.is_none() {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); // no-op after the first
                *slot = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok();
            }
        }
        slot.clone()
    })
}

fn endpoint(flow: EDataFlow, role: ERole) -> Option<IAudioEndpointVolume> {
    unsafe {
        devices()?
            .GetDefaultAudioEndpoint(flow, role)
            .ok()?
            .Activate(CLSCTX_ALL, None)
            .ok()
    }
}

fn read_audio() -> Audio {
    let mut audio = Audio::default();
    unsafe {
        if let Some(out) = endpoint(eRender, eConsole) {
            audio.volume = out.GetMasterVolumeLevelScalar().unwrap_or(0.0);
            audio.muted = out.GetMute().is_ok_and(|m| m.as_bool());
        }
        audio.mic_muted = mic_state();
    }
    audio
}

fn mic_state() -> Option<bool> {
    let mic = endpoint(eCapture, eConsole)?;
    unsafe { mic.GetMute() }.ok().map(|m| m.as_bool())
}

pub fn mic_muted() -> bool {
    MIC.get() == Some(true)
}

// True when the notch needs a redraw
fn watch_mic() -> bool {
    let now = mic_state();
    let before = MIC.replace(now);
    if let (Some(a), Some(b)) = (before, now)
        && a != b
    {
        eyes::mic(b);
    }
    before != now || eyes::reacting()
}

pub fn dnd_on() -> bool {
    QUIET.get() == Some(true)
}

fn note_dnd(now: Option<bool>) -> bool {
    let before = QUIET.replace(now);
    if let (Some(a), Some(b)) = (before, now)
        && a != b
    {
        eyes::mask();
    }
    before != now
}

pub fn watch() -> bool {
    let mic = watch_mic();
    let dnd = if crate::screenshot::overlay_recently() || crate::eyedropper::overlay_recently() {
        false // leave QUIET alone, this DND is Windows reacting to our overlay
    } else if system::fullscreen_recently() {
        // Sync quietly while entering/leaving fullscreen so Windows auto-DND doesn't trigger the mask
        QUIET.set(toggles::dnd());
        false
    } else {
        note_dnd(toggles::dnd())
    };
    let device = watch_devices();
    mic || dnd || device
}

// Other apps and headset buttons can mute too, so look once a second
pub fn watch_start(hwnd: HWND) {
    watch();
    unsafe { SetTimer(Some(hwnd), MIC_TIMER, 1000, None) };
}

fn set_volume(level: f32) {
    let Some(out) = endpoint(eRender, eConsole) else {
        return;
    };
    unsafe {
        let _ = out.SetMasterVolumeLevelScalar(level, std::ptr::null());
        let _ = out.SetMute(false, std::ptr::null());
    }
    AUDIO.set(Audio {
        volume: level,
        muted: false,
        ..AUDIO.get()
    });
}

fn toggle_mute() {
    let Some(out) = endpoint(eRender, eConsole) else {
        return;
    };
    let muted = !AUDIO.get().muted;
    unsafe {
        let _ = out.SetMute(muted, std::ptr::null());
    }
    AUDIO.set(Audio {
        muted,
        ..AUDIO.get()
    });
}

// Call apps often use the "communications" microphone, so mute both
fn toggle_mic() {
    let Some(muted) = AUDIO.get().mic_muted else {
        return;
    };
    for role in [eConsole, eCommunications] {
        if let Some(mic) = endpoint(eCapture, role) {
            unsafe {
                let _ = mic.SetMute(!muted, std::ptr::null());
            }
        }
    }
    AUDIO.set(read_audio());
    watch_mic();
}

// ---------- outputs ----------

// Windows has no public call for changing the default device. This is the one its own apps use
#[windows_core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: windows_core::IUnknown {
    // unused slots, only here to keep set_default_endpoint at the right position
    unsafe fn get_mix_format(&self) -> HRESULT;
    unsafe fn get_device_format(&self) -> HRESULT;
    unsafe fn reset_device_format(&self) -> HRESULT;
    unsafe fn set_device_format(&self) -> HRESULT;
    unsafe fn get_processing_period(&self) -> HRESULT;
    unsafe fn set_processing_period(&self) -> HRESULT;
    unsafe fn get_share_mode(&self) -> HRESULT;
    unsafe fn set_share_mode(&self) -> HRESULT;
    unsafe fn get_property_value(&self) -> HRESULT;
    unsafe fn set_property_value(&self) -> HRESULT;
    unsafe fn set_default_endpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
}

const POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

fn make_default(id: &str) {
    let id: Vec<u16> = id.encode_utf16().chain([0]).collect();
    unsafe {
        let Ok(policy) = CoCreateInstance::<_, IPolicyConfig>(&POLICY_CONFIG, None, CLSCTX_ALL)
        else {
            return;
        };
        for role in [eConsole, eMultimedia, eCommunications] {
            let _ = policy.set_default_endpoint(PCWSTR(id.as_ptr()), role);
        }
    }
}

fn id_of(device: &IMMDevice) -> Option<String> {
    unsafe {
        let raw = device.GetId().ok()?;
        let id = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0.cast()));
        id
    }
}

fn default_output() -> Option<String> {
    unsafe { id_of(&devices()?.GetDefaultAudioEndpoint(eRender, eConsole).ok()?) }
}

// The container ID is what ties an audio output to its Bluetooth device
fn describe(device: &IMMDevice) -> Option<(Output, GUID)> {
    const CONTAINER: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c),
        pid: 2,
    };
    const FORM_FACTOR: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e),
        pid: 0,
    };
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ).ok()?;
        let full = store.GetValue(&PKEY_Device_FriendlyName).ok()?.to_string();
        let form = store
            .GetValue(&FORM_FACTOR)
            .ok()
            .and_then(|v| PropVariantToUInt32(&v).ok());
        let container = store
            .GetValue(&CONTAINER)
            .ok()
            .and_then(|v| PropVariantToGUID(&v).ok())
            .unwrap_or_default();

        // "Headphones (WH-1000XM4)" becomes a name and a kind
        let (kind, name) = match full.split_once(" (") {
            Some((kind, rest)) => (kind, rest.strip_suffix(')').unwrap_or(rest)),
            None => ("Output", full.as_str()),
        };
        let output = Output {
            id: id_of(device)?,
            name: name.into(),
            kind: kind.into(),
            headphones: matches!(form, Some(3 | 5)), // headphones, headset
            battery: None,
        };
        Some((output, container))
    }
}

// Battery of every Bluetooth device that reports one to Windows
fn batteries() -> Vec<(GUID, u8)> {
    const BATTERY: DEVPROPKEY = DEVPROPKEY {
        fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5),
        pid: 2,
    };
    const CONTAINER: DEVPROPKEY = DEVPROPKEY {
        fmtid: GUID::from_u128(0x8c7ed206_3f8a_4827_b3ab_ae9e1faefc6c),
        pid: 2,
    };
    let mut found = Vec::new();
    for bus in [w!("BTHENUM"), w!("BTHLE")] {
        unsafe {
            let Ok(list) = SetupDiGetClassDevsW(None, bus, None, DIGCF_ALLCLASSES | DIGCF_PRESENT)
            else {
                continue;
            };
            let mut info = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            let mut i = 0;
            while SetupDiEnumDeviceInfo(list, i, &mut info).is_ok() {
                i += 1;
                let mut kind = DEVPROPTYPE::default();
                let mut level = [0_u8; 1];
                if SetupDiGetDevicePropertyW(
                    list,
                    &info,
                    &BATTERY,
                    &mut kind,
                    Some(&mut level),
                    None,
                    0,
                )
                .is_err()
                {
                    continue;
                }
                let mut id = [0_u8; 16];
                if SetupDiGetDevicePropertyW(
                    list,
                    &info,
                    &CONTAINER,
                    &mut kind,
                    Some(&mut id),
                    None,
                    0,
                )
                .is_ok()
                {
                    let id = std::mem::transmute::<[u8; 16], GUID>(id);
                    found.push((id, level[0].min(100)));
                }
            }
            let _ = SetupDiDestroyDeviceInfoList(list);
        }
    }
    found
}

fn scan_outputs() {
    let levels = batteries();
    let mut outputs = Vec::new();
    unsafe {
        if let Some(all) = devices()
            && let Ok(list) = all.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
        {
            for i in 0..list.GetCount().unwrap_or(0) {
                let Some((mut output, container)) = list.Item(i).ok().and_then(|d| describe(&d))
                else {
                    continue;
                };
                output.battery = levels.iter().find(|l| l.0 == container).map(|l| l.1);
                outputs.push(output);
            }
        }
    }
    FIRST.set(FIRST.get().min(outputs.len().saturating_sub(OTHERS + 1)));
    OUTPUTS.set(outputs);
    SCANNED.set(Some(Instant::now()));
}

fn active_outputs() -> u32 {
    let list = devices()
        .and_then(|all| unsafe { all.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE).ok() });
    list.and_then(|l| unsafe { l.GetCount() }.ok()).unwrap_or(0)
}

// Rescans only when the default output changed, or the battery reading is old
fn sample_outputs() -> bool {
    let now = default_output().unwrap_or_default();
    let changed = CURRENT.with_borrow(|c| *c != now);
    let old = SCANNED.get().is_none_or(|at| at.elapsed() >= BATTERY_EVERY);
    let count = active_outputs();
    if COUNT.replace(count) != count || changed || old {
        CURRENT.set(now);
        scan_outputs();
        true
    } else {
        false
    }
}

fn current_output() -> Option<Output> {
    CURRENT.with_borrow(|id| OUTPUTS.with_borrow(|all| all.iter().find(|o| o.id == *id).cloned()))
}

// ---------- newly connected devices ----------

const SHOW: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub struct Connected {
    pub name: String,
    pub headphones: bool,
    pub battery: Option<u8>,
    pub filled_at: Option<Instant>, // when the bar starts filling
    container: GUID,
    since: Instant,
}

thread_local! {
    static KNOWN: RefCell<Option<HashSet<String>>> = const { RefCell::new(None) };
    static CONNECTED: RefCell<Option<Connected>> = const { RefCell::new(None) };
}

pub fn connected() -> Option<Connected> {
    CONNECTED.with_borrow(|c| c.clone().filter(|c| c.since.elapsed() < SHOW))
}

// True when the notch needs a redraw
fn watch_devices() -> bool {
    let Some(all) = devices() else { return false };
    let mut fresh = None;
    let ok = KNOWN_BUF.with_borrow_mut(|now| {
        now.clear();
        unsafe {
            let Ok(list) = all.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
                return false;
            };
            KNOWN.with_borrow(|known| {
                for i in 0..list.GetCount().unwrap_or(0) {
                    let Ok(device) = list.Item(i) else { continue };
                    let Some(id) = id_of(&device) else { continue };
                    // nothing counts as new on the first look
                    if known.as_ref().is_some_and(|k| !k.contains(&id)) {
                        fresh = describe(&device);
                    }
                    now.insert(id);
                }
            });
        }
        true
    });
    if !ok {
        return false;
    }
    KNOWN.with_borrow_mut(|known| {
        let prev = known.get_or_insert_with(HashSet::new);
        KNOWN_BUF.with_borrow_mut(|now| std::mem::swap(prev, now));
    });

    let mut dirty = false;
    if let Some((output, container)) = fresh {
        eyes::wink();
        CONNECTED.set(Some(Connected {
            name: output.name,
            headphones: output.headphones,
            battery: None,
            filled_at: None,
            container,
            since: Instant::now(),
        }));
        dirty = true;
    }

    let Some(mut device) = CONNECTED.take() else {
        return dirty;
    };
    if device.since.elapsed() >= SHOW {
        return true; // time's up, redraw without it
    }
    // the battery often arrives a moment after the audio does
    if device.battery.is_none() {
        device.battery = batteries()
            .iter()
            .find(|b| b.0 == device.container)
            .map(|b| b.1);
        if device.battery.is_some() {
            device.filled_at = Some(Instant::now());
            device.since = Instant::now();
            dirty = true;
        }
    }
    CONNECTED.set(Some(device));
    dirty
}

// ---------- brightness ----------

// External monitors (DDC/CI). Reads when `set` is None, returns the percentage
fn monitor_brightness(at: POINT, set: Option<i32>) -> Option<i32> {
    unsafe {
        let monitor = MonitorFromPoint(at, MONITOR_DEFAULTTOPRIMARY);
        let mut count = 0;
        GetNumberOfPhysicalMonitorsFromHMONITOR(monitor, &mut count).ok()?;
        let mut list = vec![PHYSICAL_MONITOR::default(); count as usize];
        GetPhysicalMonitorsFromHMONITOR(monitor, &mut list).ok()?;

        let result = list.first().and_then(|first| {
            let handle = first.hPhysicalMonitor;
            let (mut min, mut now, mut max) = (0, 0, 0);
            if GetMonitorBrightness(handle, &mut min, &mut now, &mut max) == 0 || max <= min {
                return None;
            }
            let range = max - min;
            match set {
                Some(p) => {
                    let value = min + range * p as u32 / 100;
                    (SetMonitorBrightness(handle, value) != 0).then_some(p)
                }
                None => Some((now.saturating_sub(min) * 100 / range) as i32),
            }
        });
        let _ = DestroyPhysicalMonitors(&list);
        result
    }
}

// Laptop screens
fn panel_brightness(set: Option<i32>) -> Option<i32> {
    const QUERY: u32 = 0x0023_0498; // IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS
    const SET: u32 = 0x0023_049C; // IOCTL_VIDEO_SET_DISPLAY_BRIGHTNESS
    unsafe {
        let lcd: HANDLE = CreateFileW(
            w!(r"\\.\LCD"),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
        .ok()?;
        let mut used = 0;
        let result = match set {
            Some(p) => {
                let input = [3_u8, p as u8, p as u8]; // both plugged in and on battery
                DeviceIoControl(
                    lcd,
                    SET,
                    Some(input.as_ptr().cast()),
                    3,
                    None,
                    0,
                    Some(&mut used),
                    None,
                )
                .ok()
                .map(|_| p)
            }
            None => {
                let mut out = [0_u8; 3];
                let mut power = SYSTEM_POWER_STATUS::default();
                let _ = GetSystemPowerStatus(&mut power);
                DeviceIoControl(
                    lcd,
                    QUERY,
                    None,
                    0,
                    Some(out.as_mut_ptr().cast()),
                    3,
                    Some(&mut used),
                    None,
                )
                .ok()
                .map(|_| {
                    i32::from(if power.ACLineStatus == 0 {
                        out[2]
                    } else {
                        out[1]
                    })
                })
            }
        };
        let _ = CloseHandle(lcd);
        result
    }
}

enum Job {
    Read(POINT),
    Set(POINT, i32),
}

// Monitors answer slowly, so brightness lives on its own thread. It sleeps until asked
fn worker(hwnd: HWND) -> &'static Sender<Job> {
    let window = hwnd.0 as isize;
    WORKER.get_or_init(move || {
        let (send, jobs) = channel::<Job>();
        std::thread::spawn(move || {
            while let Ok(mut job) = jobs.recv() {
                // while dragging, only the newest value matters
                for next in jobs.try_iter() {
                    if matches!(next, Job::Set(..)) {
                        job = next;
                    }
                }
                let (at, set) = match job {
                    Job::Read(at) => (at, None),
                    Job::Set(at, value) => (at, Some(value)),
                };
                let level = monitor_brightness(at, set).or_else(|| panel_brightness(set));
                if set.is_none() {
                    BRIGHTNESS.store(level.unwrap_or(-1), Ordering::Release);
                    let window = HWND(window as *mut _);
                    unsafe {
                        let _ = PostMessageW(Some(window), WM_CONTROLS, WPARAM(0), LPARAM(0));
                    }
                }
            }
        });
        send
    })
}

// the middle of the screen the island lives on
fn screen_point() -> POINT {
    let r = system::screen_rect();
    POINT {
        x: (r.left + r.right) / 2,
        y: (r.top + r.bottom) / 2,
    }
}

fn set_brightness(level: f32) {
    let percent = (level * 100.0).round() as i32;
    if BRIGHTNESS.load(Ordering::Acquire) < 0 {
        return;
    }
    if BRIGHTNESS.swap(percent, Ordering::AcqRel) != percent
        && let Some(worker) = WORKER.get()
    {
        let _ = worker.send(Job::Set(screen_point(), percent));
    }
}

// Runs when the tab opens and on the 1s tick; returns true if anything displayed changed
pub fn sample(hwnd: HWND) -> bool {
    let audio_changed = AUDIO.replace(read_audio()) != AUDIO.get();
    let outputs_changed = sample_outputs();
    let night_changed = NIGHT.replace(toggles::night_light()) != NIGHT.get();
    let dnd_changed = DND.replace(toggles::dnd()) != DND.get();
    let worker = worker(hwnd);
    if DRAGGING.get().is_none() {
        let _ = worker.send(Job::Read(screen_point()));
    }
    audio_changed || outputs_changed || night_changed || dnd_changed
}

// ---------- layout ----------

// volume and brightness stand side by side
fn jar_rect(i: usize) -> [f32; 4] {
    [PAD + (JAR_W + GAP) * i as f32, TOP, JAR_W, BODY_H]
}

// everything right of the jars
fn output_rect(width: f32) -> [f32; 4] {
    let x = PAD + (JAR_W + GAP) * 2.0;
    [x, TOP, width - PAD - x, OUT_H]
}

fn tile_rect(i: usize, width: f32) -> [f32; 4] {
    let [x, y, w, h] = output_rect(width);
    let tile = (w - GAP) / 2.0;
    [
        x + (tile + GAP) * (i % 2) as f32,
        y + h + GAP + (TILE_H + GAP) * (i / 2) as f32,
        tile,
        TILE_H,
    ]
}

// the other outputs, as round buttons at the right end of the row
fn other_outputs(width: f32) -> Vec<([f32; 4], Output)> {
    let shown: Vec<Output> = CURRENT.with_borrow(|current| {
        OUTPUTS.with_borrow(|all| {
            let total = all.iter().filter(|o| o.id != *current).count();
            let first = FIRST.get().min(total.saturating_sub(OTHERS));
            all.iter()
                .filter(|o| o.id != *current)
                .skip(first)
                .take(OTHERS)
                .cloned()
                .collect()
        })
    });
    let [x, y, w, _] = output_rect(width);
    let start = x + w + GAP - (OUT_H + GAP) * shown.len() as f32;
    shown
        .into_iter()
        .enumerate()
        .map(|(i, o)| ([start + (OUT_H + GAP) * i as f32, y, OUT_H, OUT_H], o))
        .collect()
}

fn contains([x, y, w, h]: [f32; 4], px: f32, py: f32) -> bool {
    (x..x + w).contains(&px) && (y..y + h).contains(&py)
}

// ---------- input ----------

fn set_level(i: usize, level: f32) {
    if i == 0 {
        set_volume(level);
    } else {
        set_brightness(level);
    }
}

// the top and bottom 10px count as 100% and 0%, so both are easy to reach
fn slide(i: usize, y: f32) {
    let [_, top, _, h] = jar_rect(i);
    set_level(i, ((top + h - 10.0 - y) / (h - 20.0)).clamp(0.0, 1.0));
}

pub fn press(x: f32, y: f32) -> bool {
    DRAGGING.set(None); // in case the last drag ended off the island
    TAP.set(None);
    let hit = (0..2).find(|&i| contains(jar_rect(i), x, y));
    let Some(i) = hit else { return false };
    DRAGGING.set(Some(i));
    // on the speaker icon, wait to see if this is a tap or a drag
    let [left, top, w, h] = jar_rect(i);
    if i == 0 && contains([left + w / 2.0 - 18.0, top + h - 40.0, 36.0, 32.0], x, y) {
        TAP.set(Some(y));
    } else {
        slide(i, y);
    }
    true
}

pub fn drag(y: f32) -> bool {
    let Some(i) = DRAGGING.get() else {
        return false;
    };
    if let Some(start) = TAP.get() {
        // a little hand shake still counts as a tap
        if (y - start).abs() < 4.0 {
            return false;
        }
        TAP.set(None);
    }
    slide(i, y);
    true
}

// True if a jar was being dragged, so the click doesn't count twice
pub fn release() -> bool {
    let held = DRAGGING.take().is_some();
    if TAP.take().is_some() && held {
        toggle_mute();
    }
    held
}

pub fn click(x: f32, y: f32, width: f32) {
    let picked = other_outputs(width)
        .into_iter()
        .find(|(rect, _)| contains(*rect, x, y));
    if let Some((_, output)) = picked {
        make_default(&output.id);
        eyes::wink();
        AUDIO.set(read_audio());
        sample_outputs();
        return;
    }
    match (0..TILES).find(|&i| contains(tile_rect(i, width), x, y)) {
        Some(0) => match toggles::toggle_night_light() {
            Some(on) => NIGHT.set(Some(on)),
            None => toggles::open_settings(w!("ms-settings:nightlight")),
        },
        Some(1) => {
            let on = !AWAKE.get();
            AWAKE.set(on);
            let keep = if on {
                ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
            } else {
                EXECUTION_STATE(0)
            };
            // Windows drops this by itself when Belovyn quits
            unsafe { SetThreadExecutionState(ES_CONTINUOUS | keep) };
            eyes::wink();
        }
        Some(2) => {
            let on = !DND.get().unwrap_or(false);
            if toggles::set_dnd(on) {
                DND.set(Some(on));
                note_dnd(Some(on));
            } else {
                toggles::open_settings(w!("ms-settings:notifications"));
            }
        }
        Some(3) => toggle_mic(),
        _ => {}
    }
}

// Mouse wheel: over a jar changes it, over the outputs shows more of them
pub fn scroll(width: f32, down: bool) {
    let (x, y) = fx::mouse_pos();
    if contains(output_rect(width), x, y) {
        let others = OUTPUTS.with_borrow(Vec::len).saturating_sub(1);
        let last = others.saturating_sub(OTHERS);
        let first = FIRST.get();
        FIRST.set(if down {
            (first + 1).min(last)
        } else {
            first.saturating_sub(1)
        });
        return;
    }
    let step = if down { -0.04 } else { 0.04 };
    if contains(jar_rect(0), x, y) {
        set_volume((AUDIO.get().volume + step).clamp(0.0, 1.0));
    } else if contains(jar_rect(1), x, y) {
        let now = BRIGHTNESS.load(Ordering::Acquire) as f32 / 100.0;
        set_brightness((now + step).clamp(0.0, 1.0));
    }
}

// ---------- drawing ----------

// The liquid inside a jar: one shape that follows the rounded corners, with a wavy top
fn liquid(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    [x, y, w, h]: [f32; 4],
    surface: f32,
    wave: f32,
) {
    const RADIUS: f32 = 22.0;
    const STEPS: usize = 56;
    static PROFILE: OnceLock<[(f32, f32); STEPS + 1]> = OnceLock::new();
    let profile = PROFILE.get_or_init(|| {
        std::array::from_fn(|i| {
            let across = JAR_W * i as f32 / STEPS as f32;
            let d = across.min(JAR_W - across).min(RADIUS);
            let inset = RADIUS - (RADIUS * RADIUS - (RADIUS - d).powi(2)).max(0.0).sqrt();
            (across, inset)
        })
    });
    let time = fx::seconds();
    let point = |i: usize, top: bool| {
        let (across, inset) = if (w - JAR_W).abs() < 0.01 {
            profile[i]
        } else {
            let across = w * i as f32 / STEPS as f32;
            let d = across.min(w - across).min(RADIUS);
            let inset = RADIUS - (RADIUS * RADIUS - (RADIUS - d).powi(2)).max(0.0).sqrt();
            (across, inset)
        };
        let low = y + h - inset;
        let py = if top {
            let ripple = (across * 0.09 + time * 3.0).sin() * wave;
            (surface + ripple).max(y + inset).min(low)
        } else {
            low
        };
        Vector2 {
            X: x + across,
            Y: py,
        }
    };
    unsafe {
        let Ok(shape) = target.GetFactory().and_then(|f| f.CreatePathGeometry()) else {
            return;
        };
        let Ok(sink) = shape.Open() else { return };
        sink.BeginFigure(point(0, true), D2D1_FIGURE_BEGIN_FILLED);
        for i in 1..=STEPS {
            sink.AddLine(point(i, true));
        }
        for i in (0..=STEPS).rev() {
            sink.AddLine(point(i, false));
        }
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        if sink.Close().is_ok() {
            target.FillGeometry(&shape, brush, None);
        }
    }
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    let fill = |[x, y, w, h]: [f32; 4], radius: f32, color: u32| unsafe {
        brush.SetColor(&rgba(color, alpha));
        target.FillRoundedRectangle(&rounded(x, y, w, h, radius), brush);
    };
    let text = |s: &str, format: &IDWriteTextFormat, color: u32, [x, y, w, h]: [f32; 4]| {
        UTF16_BUF.with_borrow_mut(|buf| {
            buf.clear();
            buf.extend(s.encode_utf16());
            unsafe {
                brush.SetColor(&rgba(color, alpha));
                let area = D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                };
                target.DrawText(
                    buf,
                    format,
                    &area,
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
        });
    };

    // volume and brightness
    let audio = AUDIO.get();
    let bright = BRIGHTNESS.load(Ordering::Acquire);
    let playing = crate::media::now().as_ref().is_some_and(|t| t.playing);
    let ripple = fx::energy(playing) * 3.0;
    let jars = [
        (
            "Volume",
            if audio.muted { "\u{E74F}" } else { "\u{E767}" },
            Some(audio.volume),
            if audio.muted { MUTED } else { LILAC },
            if audio.muted { 0.0 } else { ripple },
        ),
        (
            "Brightness",
            "\u{E706}",
            (bright >= 0).then(|| bright as f32 / 100.0),
            BUTTER,
            0.0,
        ),
    ];

    for (i, (label, icon, level, accent, wave)) in jars.into_iter().enumerate() {
        let rect @ [x, y, w, h] = jar_rect(i);
        let zone = fx::zone(rect);
        fill(rect, 22.0, SURFACE);

        let shown = level.map_or("--".into(), |v| format!("{:.0}%", v * 100.0));
        let words = |ink: u32| {
            text(&shown, &fonts.body, ink, [x, y + 10.0, w, 20.0]);
            text(label, &fonts.mini_label, ink, [x, y + 30.0, w, 13.0]);
            text(icon, &fonts.icon_centered, ink, [x, y + h - 38.0, w, 28.0]);
        };
        words(INK);
        if let Some(level) = level.filter(|&l| l > 0.0) {
            let surface = y + h * (1.0 - level);
            unsafe { brush.SetColor(&rgba(accent, alpha)) };
            liquid(target, brush, rect, surface, wave);
            // the same words again in dark ink, only where the liquid covers them
            unsafe {
                target.PushAxisAlignedClip(
                    &D2D_RECT_F {
                        left: x,
                        top: surface,
                        right: x + w,
                        bottom: y + h,
                    },
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
            }
            words(DARK);
            unsafe { target.PopAxisAlignedClip() };
        }
        zone.glow(target, brush, 22.0, alpha);
    }

    // outputs: the current one is a wide pill, the others are one tap away
    let others = other_outputs(width);
    let mut hint = None;
    for (rect, o) in &others {
        let zone = fx::zone(*rect);
        fill(zone.rect, OUT_H / 2.0, SURFACE);
        let icon = if o.headphones { "\u{E7F6}" } else { "\u{E7F5}" };
        text(icon, &fonts.icon_centered, MUTED, zone.rect);
        zone.glow(target, brush, OUT_H / 2.0, alpha);
        if zone.amount > 0.0 {
            hint = Some(o.name.clone());
        }
    }

    let current = current_output();
    let [x, y, w, h] = output_rect(width);
    let w = w - (OUT_H + GAP) * others.len() as f32;
    fill([x, y, w, h], h / 2.0, SURFACE);
    let (cx, cy) = (x + 26.0, y + h / 2.0);
    fill([cx - 22.0, cy - 22.0, 44.0, 44.0], 22.0, DARK);
    let headphones = current.as_ref().is_some_and(|o| o.headphones);
    text(
        if headphones { "\u{E7F6}" } else { "\u{E7F5}" },
        &fonts.icon_centered,
        LILAC,
        [cx - 16.0, cy - 16.0, 32.0, 32.0],
    );
    let battery = current.as_ref().and_then(|o| o.battery);
    if let Some(level) = battery {
        let color = if level <= 20 { CORAL } else { MINT };
        let part = f32::from(level) / 100.0;
        timers::ring_stroke(target, brush, (cx, cy), 18.0, part, alpha, color, 4.0);
    }
    // hovering a round button names it here
    let (name, note) = match (hint, &current) {
        (Some(other), _) => (other, "Tap to switch".to_string()),
        (None, Some(o)) => (
            o.name.clone(),
            battery.map_or(o.kind.clone(), |b| format!("{b}% battery")),
        ),
        (None, None) => ("No output".to_string(), String::new()),
    };
    let words = w - 108.0;
    text(
        &name,
        &fonts.tile_title,
        INK,
        [x + 56.0, y + 9.0, words, 18.0],
    );
    text(
        &note,
        &fonts.tile_sub,
        MUTED,
        [x + 56.0, y + 28.0, words, 14.0],
    );

    // equalizer, only while something is playing
    if playing {
        let beat = fx::energy(playing).min(1.0);
        let time = fx::seconds();
        for i in 0..4 {
            let n = i as f32;
            let swing = (time * (5.0 + n * 1.3) + n).sin().abs();
            let tall = 4.0 + 16.0 * swing * beat;
            let bar = [x + w - 42.0 + 7.0 * n, cy - tall / 2.0, 4.0, tall];
            fill(bar, 2.0, LILAC);
        }
    }

    // toggles
    let awake = AWAKE.get();
    let mic = audio.mic_muted;
    let (night, dnd) = (NIGHT.get(), DND.get());
    let switch = |state: Option<bool>| match state {
        Some(true) => "On",
        Some(false) => "Off",
        None => "Open settings",
    };
    let tiles = [
        (
            "Night light",
            switch(night),
            "\u{F08C}",
            (night == Some(true)).then_some(BUTTER),
        ),
        (
            "Stay awake",
            if awake { "Screen stays on" } else { "Off" },
            "\u{E7B3}",
            awake.then_some(MINT),
        ),
        (
            "Do not disturb",
            switch(dnd),
            "\u{E708}",
            (dnd == Some(true)).then_some(LILAC),
        ),
        (
            "Microphone",
            match mic {
                Some(true) => "Muted",
                Some(false) => "On",
                None => "Not found",
            },
            if mic == Some(false) {
                "\u{E720}"
            } else {
                "\u{F781}"
            },
            (mic == Some(true)).then_some(CORAL),
        ),
    ];

    for (i, (title, state, icon, active)) in tiles.into_iter().enumerate() {
        let zone = fx::zone(tile_rect(i, width));
        let [x, y, w, h] = zone.rect;
        fill(zone.rect, 16.0, SURFACE);
        if let Some(accent) = active {
            unsafe {
                brush.SetColor(&rgba(accent, 0.12 * alpha));
                target.FillRoundedRectangle(&rounded(x, y, w, h, 16.0), brush);
            }
        }
        let badge = [x + 8.0, y + (h - 30.0) / 2.0, 30.0, 30.0];
        fill(badge, 15.0, active.unwrap_or(DARK));
        text(
            icon,
            &fonts.icon_centered,
            if active.is_some() { DARK } else { INK },
            badge,
        );
        let words = w - 48.0;
        text(
            title,
            &fonts.tile_title,
            INK,
            [x + 44.0, y + 6.0, words, 18.0],
        );
        text(
            state,
            &fonts.tile_sub,
            active.unwrap_or(MUTED),
            [x + 44.0, y + 24.0, words, 14.0],
        );
        zone.glow(target, brush, 16.0, alpha);
    }
}
