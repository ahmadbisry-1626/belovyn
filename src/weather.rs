use crate::{
    calendar::{to_days, weekday},
    fx,
    ui::{Fonts, rgba, rounded, utf16},
};
use std::{
    cell::{Cell, RefCell},
    sync::{
        Mutex, MutexGuard, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Data::Json::JsonObject,
    Foundation::Uri,
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
        },
        System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize},
        UI::{
            Input::KeyboardAndMouse::{
                GetKeyState, VK_CONTROL, VK_DELETE, VK_END, VK_HOME, VK_LEFT, VK_RIGHT, VK_SHIFT,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, HSTRING, Result, h},
};
use windows_numerics::{Matrix3x2, Vector2};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

pub const WM_WEATHER: u32 = WM_APP + 21;
const KEY: &str = r"Software\Belovyn\Native";
const STALE: Duration = Duration::from_secs(15 * 60);
const QUERY_MAX: usize = 64;

// Palette matching Tools / Calendar / Shelf
const INK: u32 = 0xFFF6FA;
const MUTED: u32 = 0x9A93A8;
const ACCENT: u32 = 0xD8BBFF;
const PINK: u32 = 0xFFB3D9;
const MINT: u32 = 0x9DF3C4;
const SKY: u32 = 0x9ED8FF;
const AMBER: u32 = 0xFFD98A;
const RED: u32 = 0xFF8A94;

// Layout constants (720px wide panel)
const PAD: f32 = 16.0;
const TOP: f32 = 88.0;
const CARD_H: f32 = 160.0;
const LEFT_W: f32 = 236.0;
const DAY_Y: f32 = 190.0;

fn city_rect() -> [f32; 4] {
    [PAD + 12.0, TOP + 10.0, LEFT_W - 66.0, 22.0]
}

fn unit_rect() -> [f32; 4] {
    [PAD + LEFT_W - 48.0, TOP + 10.0, 36.0, 22.0]
}
const RIGHT_X: f32 = PAD + LEFT_W + 12.0;

// Inline search layout
const BAR_Y: f32 = 90.0;
const BAR_H: f32 = 30.0;
const RESULT_TOP: f32 = 126.0;
const RESULT_STEP: f32 = 39.0;

// shared by draw and click so hover and hit area always match
fn result_rect(i: usize, width: f32) -> [f32; 4] {
    let w = (width - PAD * 2.0 - 8.0) / 2.0;
    [
        PAD + (i % 2) as f32 * (w + 8.0),
        RESULT_TOP + (i / 2) as f32 * RESULT_STEP,
        w,
        RESULT_STEP - 3.0,
    ]
}

// Pre-encoded static UTF-16 labels (zero allocations per frame)
const ICON_PIN: &[u16] = &[0xE707];
const ICON_SEARCH: &[u16] = &[0xE721];
const ICON_SUN: &[u16] = &[0xE706];
const ICON_MOON: &[u16] = &[0xE708];
const ICON_CLOUD: &[u16] = &[0xE753];
const ICON_SNOW: &[u16] = &[0xE9CA];
const CHEVRON: &[u16] = &[0x203A]; // ›
static SEARCH_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Default)]
struct Place {
    name: String,
    detail: String,
    area: String,
    kind: &'static str,
    lat: f64,
    lon: f64,
}

// temperatures in °C and wind in km/h, converted only when CachedView rebuilds
#[derive(Clone)]
struct Data {
    temp: f64,
    feels: f64,
    humidity: f64,
    wind: f64,
    rain: f64,
    code: u32,
    day: bool,
    hours: Vec<(String, f64, u32, bool)>,
    days: Vec<(String, f64, f64, u32)>,
}

struct State {
    loaded: bool,
    fahrenheit: bool,
    place: Option<Place>,
    data: Option<Data>,
    fetched: Option<Instant>,
    busy: bool,
    failed: bool,
    locating: bool,
    searching: bool,
    results: Option<Vec<Place>>,
}

struct CachedHour {
    time: Vec<u16>,
    temp: Vec<u16>,
    label: Vec<u16>,
    when: Vec<u16>,
    code: u32,
    day: bool,
    level: f32, // 0 = coolest of the strip, 1 = warmest
}

struct CachedDay {
    name: Vec<u16>,
    label: Vec<u16>,
    range: Vec<u16>,
    high: Vec<u16>,
    low: Vec<u16>,
    code: u32,
}

struct CachedResult {
    name: Vec<u16>,
    detail: Vec<u16>,
    kind: Vec<u16>,
}

struct CachedView {
    version: u64,
    fahrenheit: bool,
    has_place: bool,
    city: Vec<u16>,
    unit: Vec<u16>,
    has_data: bool,
    failed: bool,
    locating: bool,
    searching: bool,
    has_results: bool,
    results: Vec<CachedResult>,
    code: u32,
    day: bool,
    temp: Vec<u16>,
    label: Vec<u16>,
    feels: Vec<u16>,
    metrics: [(Vec<u16>, Vec<u16>, u32); 4],
    hours: Vec<CachedHour>,
    days: Vec<CachedDay>,
}

static VERSION: AtomicU64 = AtomicU64::new(1);

static STATE: Mutex<State> = Mutex::new(State {
    loaded: false,
    fahrenheit: false,
    place: None,
    data: None,
    fetched: None,
    busy: false,
    failed: false,
    locating: false,
    searching: false,
    results: None,
});

static AGENT: OnceLock<ureq::Agent> = OnceLock::new();

pub const CARET_TIMER: usize = 42;
const CARET_MS: u32 = 530;

thread_local! {
    static OWNER: Cell<isize> = const { Cell::new(0) };
    static EDITING: Cell<bool> = const { Cell::new(false) };
    static QUERY: RefCell<String> = const { RefCell::new(String::new()) };
    static QUERY_UTF16: RefCell<Vec<u16>> = const { RefCell::new(Vec::new()) };
    static CARET: Cell<usize> = const { Cell::new(0) };     // char index
    static ANCHOR: Cell<usize> = const { Cell::new(0) };    // selection anchor
    static CARET_ON: Cell<bool> = const { Cell::new(true) };
    static INPUT_LAYOUT: RefCell<Option<(String, f32, IDWriteTextLayout)>> =
        const { RefCell::new(None) };
    static BIG_ICON: RefCell<Option<IDWriteTextFormat>> = const { RefCell::new(None) };
    static CACHED: RefCell<Option<CachedView>> = const { RefCell::new(None) };
}

fn bump() {
    VERSION.fetch_add(1, Ordering::Release);
}

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn registry() -> Option<RegKey> {
    RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(KEY)
        .ok()
        .map(|k| k.0)
}

fn read_fahrenheit() -> bool {
    registry().and_then(|k| k.get_value::<u32, _>("Fahrenheit").ok()) == Some(1)
}

fn toggle_unit() {
    let next = {
        let mut s = state();
        s.fahrenheit = !s.fahrenheit;
        s.fahrenheit
    };
    bump();
    if let Some(key) = registry() {
        let _ = key.set_value("Fahrenheit", &u32::from(next));
    }
}

fn saved_place() -> Option<Place> {
    let key = registry()?;
    let text = |name| key.get_value::<String, _>(name).ok();
    Some(Place {
        name: text("City")?,
        lat: text("Lat")?.parse().ok()?,
        lon: text("Lon")?.parse().ok()?,
        ..Default::default()
    })
}

fn choose(mut place: Place) {
    if !place.area.is_empty() && place.area != place.name {
        place.name = format!("{}, {}", place.name, place.area);
    }
    if let Some(key) = registry() {
        let _ = key.set_value("City", &place.name);
        let _ = key.set_value("Lat", &place.lat.to_string());
        let _ = key.set_value("Lon", &place.lon.to_string());
    }
    let mut s = state();
    s.place = Some(place);
    (s.data, s.fetched, s.results, s.searching) = (None, None, None, false);
    drop(s);
    bump();
    close_search();
}

// ---- inline typing inside the Dynamic Island ----

pub fn editing() -> bool {
    EDITING.get()
}

pub fn caret_blink() -> bool {
    if !EDITING.get() {
        return false;
    }
    CARET_ON.set(!CARET_ON.get());
    true
}

fn reset_blink() {
    CARET_ON.set(true);
    let owner = OWNER.get();
    if owner != 0 {
        unsafe {
            SetTimer(Some(HWND(owner as *mut _)), CARET_TIMER, CARET_MS, None);
        }
    }
}

fn stop_blink() {
    let owner = OWNER.get();
    if owner != 0 {
        unsafe {
            let _ = KillTimer(Some(HWND(owner as *mut _)), CARET_TIMER);
        }
    }
}

fn byte_pos(s: &str, char_idx: usize) -> usize {
    s.char_indices().nth(char_idx).map_or(s.len(), |(i, _)| i)
}

fn utf16_pos(s: &str, char_idx: usize) -> u32 {
    s.chars().take(char_idx).map(char::len_utf16).sum::<usize>() as u32
}

fn selection(len: usize) -> (usize, usize) {
    let a = ANCHOR.get().min(len);
    let b = CARET.get().min(len);
    (a.min(b), a.max(b))
}

fn delete_selection(q: &mut String) -> bool {
    let len = q.chars().count();
    let (a, b) = selection(len);
    if a == b {
        return false;
    }
    q.replace_range(byte_pos(q, a)..byte_pos(q, b), "");
    CARET.set(a);
    ANCHOR.set(a);
    true
}

fn clear_results_if_any() {
    SEARCH_ID.fetch_add(1, Ordering::AcqRel);
    let mut s = state();
    let changed = s.results.take().is_some() | std::mem::take(&mut s.searching);
    if changed {
        drop(s);
        bump();
    }
}

fn sync_query_utf16() {
    QUERY.with_borrow(|q| {
        QUERY_UTF16.with_borrow_mut(|buf| {
            buf.clear();
            buf.extend(q.encode_utf16());
        });
    });
    INPUT_LAYOUT.set(None);
}

fn open_search() {
    QUERY.with_borrow_mut(String::clear);
    CARET.set(0);
    ANCHOR.set(0);
    sync_query_utf16();
    EDITING.set(true);
    state().searching = false;
    reset_blink();
    bump();
}

fn close_search() {
    SEARCH_ID.fetch_add(1, Ordering::AcqRel);
    EDITING.set(false);
    stop_blink();
    QUERY.with_borrow_mut(String::clear);
    CARET.set(0);
    ANCHOR.set(0);
    sync_query_utf16();
}

pub fn finish() {
    if EDITING.replace(false) {
        SEARCH_ID.fetch_add(1, Ordering::AcqRel);
        stop_blink();
        QUERY.with_borrow_mut(String::clear);
        CARET.set(0);
        ANCHOR.set(0);
        sync_query_utf16();
        let mut s = state();
        s.results = None;
        s.searching = false;
        drop(s);
        bump();
    }
}

fn word_left(q: &str, pos: usize) -> usize {
    let chars: Vec<char> = q.chars().collect();
    let mut i = pos.min(chars.len());
    while i > 0 && chars[i - 1].is_whitespace() {
        i -= 1;
    }
    while i > 0 && !chars[i - 1].is_whitespace() {
        i -= 1;
    }
    i
}

fn word_right(q: &str, pos: usize) -> usize {
    let chars: Vec<char> = q.chars().collect();
    let mut i = pos.min(chars.len());
    while i < chars.len() && !chars[i].is_whitespace() {
        i += 1;
    }
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    i
}

pub fn keydown(vk: u32) -> bool {
    if !EDITING.get() {
        return false;
    }
    let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 };
    let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 };

    let changed = QUERY.with_borrow_mut(|q| {
        let len = q.chars().count();
        let cur = CARET.get().min(len);
        let (sa, sb) = selection(len);
        match vk {
            k if k == VK_LEFT.0 as u32 => {
                let next = if !shift && sa != sb {
                    sa
                } else if ctrl {
                    word_left(q, cur)
                } else {
                    cur.saturating_sub(1)
                };
                CARET.set(next);
                if !shift {
                    ANCHOR.set(next);
                }
                true
            }
            k if k == VK_RIGHT.0 as u32 => {
                let next = if !shift && sa != sb {
                    sb
                } else if ctrl {
                    word_right(q, cur)
                } else {
                    (cur + 1).min(len)
                };
                CARET.set(next);
                if !shift {
                    ANCHOR.set(next);
                }
                true
            }
            k if k == VK_HOME.0 as u32 => {
                CARET.set(0);
                if !shift {
                    ANCHOR.set(0);
                }
                true
            }
            k if k == VK_END.0 as u32 => {
                CARET.set(len);
                if !shift {
                    ANCHOR.set(len);
                }
                true
            }
            k if k == VK_DELETE.0 as u32 => {
                if delete_selection(q) {
                    sync_query_utf16();
                    clear_results_if_any();
                    return true;
                }
                if cur < len {
                    q.replace_range(byte_pos(q, cur)..byte_pos(q, cur + 1), "");
                    sync_query_utf16();
                    clear_results_if_any();
                    return true;
                }
                false
            }
            _ => false,
        }
    });
    if changed {
        reset_blink();
    }
    changed
}

pub fn key(c: char) -> bool {
    if !EDITING.get() {
        return false;
    }
    match c {
        '\u{1}' => {
            // Ctrl+A: select all
            let len = QUERY.with_borrow(|q| q.chars().count());
            ANCHOR.set(0);
            CARET.set(len);
            reset_blink();
            return true;
        }
        '\r' => {
            let query = QUERY.with_borrow(|q| q.trim().to_string());
            if query.is_empty() {
                close_search();
                use_auto();
            } else {
                find(query);
            }
            return true;
        }
        '\u{1b}' => {
            finish();
            return true;
        }
        '\u{8}' => {
            let changed = QUERY.with_borrow_mut(|q| {
                if delete_selection(q) {
                    return true;
                }
                let cur = CARET.get().min(q.chars().count());
                if cur == 0 {
                    return false;
                }
                q.replace_range(byte_pos(q, cur - 1)..byte_pos(q, cur), "");
                CARET.set(cur - 1);
                ANCHOR.set(cur - 1);
                true
            });
            if !changed {
                return false;
            }
        }
        '\u{7f}' => {
            // Ctrl+Backspace
            let changed = QUERY.with_borrow_mut(|q| {
                if delete_selection(q) {
                    return true;
                }
                let cur = CARET.get().min(q.chars().count());
                if cur == 0 {
                    return false;
                }
                let start = word_left(q, cur);
                q.replace_range(byte_pos(q, start)..byte_pos(q, cur), "");
                CARET.set(start);
                ANCHOR.set(start);
                true
            });
            if !changed {
                return false;
            }
        }
        '\u{16}' => {
            // Ctrl+V paste at caret
            let Some(pasted) = crate::clipboard::read_text() else {
                return false;
            };
            let added = QUERY.with_borrow_mut(|q| {
                delete_selection(q);
                let room = QUERY_MAX.saturating_sub(q.chars().count());
                let insert: String = pasted
                    .chars()
                    .map(|ch| if ch.is_control() { ' ' } else { ch })
                    .take(room)
                    .collect();
                if insert.is_empty() {
                    return false;
                }
                let cur = CARET.get().min(q.chars().count());
                let at = byte_pos(q, cur);
                q.insert_str(at, &insert);
                let next = cur + insert.chars().count();
                CARET.set(next);
                ANCHOR.set(next);
                true
            });
            if !added {
                return false;
            }
        }
        ch if !ch.is_control() => {
            let added = QUERY.with_borrow_mut(|q| {
                delete_selection(q);
                if q.chars().count() >= QUERY_MAX {
                    return false;
                }
                let cur = CARET.get().min(q.chars().count());
                let at = byte_pos(q, cur);
                q.insert(at, ch);
                CARET.set(cur + 1);
                ANCHOR.set(cur + 1);
                true
            });
            if !added {
                return false;
            }
        }
        _ => return false,
    }
    sync_query_utf16();
    clear_results_if_any();
    reset_blink();
    true
}

// Rough city from the IP address, never saved so it stays up to date
fn locate() -> Result<Place> {
    let json = get("https://ipwho.is/")?;
    if !json.GetNamedBoolean(h!("success"))? {
        return Err(windows::core::Error::new(E_FAIL, "location lookup failed"));
    }
    Ok(Place {
        name: json.GetNamedString(h!("city"))?.to_string(),
        lat: json.GetNamedNumber(h!("latitude"))?,
        lon: json.GetNamedNumber(h!("longitude"))?,
        ..Default::default()
    })
}

fn detect() {
    {
        let mut s = state();
        if s.locating {
            return;
        }
        s.locating = true;
    }
    bump();
    background(|| {
        let result = locate();
        let mut s = state();
        s.locating = false;
        match result {
            Ok(place) if s.place.is_none() => s.place = Some(place),
            Ok(_) => {}
            Err(e) => eprintln!("auto detect failed: {e:?}"),
        }
        drop(s);
        bump();
    });
}

// Forgets the manual city and detects again
fn use_auto() {
    if let Some(key) = registry() {
        for name in ["City", "Lat", "Lon"] {
            let _ = key.delete_value(name);
        }
    }
    {
        let mut s = state();
        (s.place, s.data, s.fetched, s.results, s.searching) = (None, None, None, None, false);
    }
    bump();
    detect();
}

pub fn start(owner: HWND) {
    OWNER.set(owner.0 as isize);
}

fn http_agent() -> &'static ureq::Agent {
    AGENT.get_or_init(|| {
        use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
        let tls = TlsConfig::builder()
            .provider(TlsProvider::NativeTls)
            .root_certs(RootCerts::PlatformVerifier)
            .build();
        ureq::Agent::config_builder()
            .tls_config(tls)
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .into()
    })
}

fn get(url: &str) -> Result<JsonObject> {
    let body = http_agent()
        .get(url)
        .header("User-Agent", "Belovyn/0.2")
        .call()
        .and_then(|mut response| response.body_mut().read_to_string())
        .map_err(|e| windows::core::Error::new(E_FAIL, e.to_string()))?;

    JsonObject::Parse(&HSTRING::from(body))
}

fn background(work: impl FnOnce() + Send + 'static) {
    let window = OWNER.get();
    thread::spawn(move || unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
        work();
        let _ = PostMessageW(
            Some(HWND(window as *mut _)),
            WM_WEATHER,
            WPARAM(0),
            LPARAM(0),
        );
    });
}

fn forecast(place: &Place) -> Result<Data> {
    let json = get(&format!(
        "https://api.open-meteo.com/v1/forecast?latitude={}&longitude={}\
         &current=temperature_2m,apparent_temperature,relative_humidity_2m,weather_code,wind_speed_10m,is_day\
         &hourly=temperature_2m,weather_code,is_day\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max\
         &timezone=auto&forecast_days=6",
        place.lat, place.lon
    ))?;
    let current = json.GetNamedObject(h!("current"))?;
    let number = |name| current.GetNamedNumber(&HSTRING::from(name));
    let hourly = json.GetNamedObject(h!("hourly"))?;
    let daily = json.GetNamedObject(h!("daily"))?;

    let now = current.GetNamedString(h!("time"))?.to_string();
    let now = now.get(..13).unwrap_or_default();
    let times = hourly.GetNamedArray(h!("time"))?;
    let from = (0..times.Size()?)
        .find(|&i| {
            times
                .GetStringAt(i)
                .is_ok_and(|t| t.to_string().starts_with(now))
        })
        .unwrap_or(0);
    let (temps, codes) = (
        hourly.GetNamedArray(h!("temperature_2m"))?,
        hourly.GetNamedArray(h!("weather_code"))?,
    );
    let lights = hourly.GetNamedArray(h!("is_day"))?;
    let hours = (from + 1..from + 7)
        .map(|i| {
            let time = times.GetStringAt(i)?.to_string();
            Ok((
                time.get(11..16).unwrap_or_default().to_string(),
                temps.GetNumberAt(i)?,
                codes.GetNumberAt(i)? as u32,
                lights.GetNumberAt(i)? > 0.0,
            ))
        })
        .collect::<Result<Vec<_>>>()?;

    let dates = daily.GetNamedArray(h!("time"))?;
    let high = daily.GetNamedArray(h!("temperature_2m_max"))?;
    let low = daily.GetNamedArray(h!("temperature_2m_min"))?;
    let kinds = daily.GetNamedArray(h!("weather_code"))?;
    let days = (1..6)
        .map(|i| {
            Ok((
                dates.GetStringAt(i)?.to_string(),
                high.GetNumberAt(i)?,
                low.GetNumberAt(i)?,
                kinds.GetNumberAt(i)? as u32,
            ))
        })
        .collect::<Result<Vec<_>>>()?;

    Ok(Data {
        temp: number("temperature_2m")?,
        feels: number("apparent_temperature")?,
        humidity: number("relative_humidity_2m")?,
        wind: number("wind_speed_10m")?,
        rain: daily
            .GetNamedArray(h!("precipitation_probability_max"))?
            .GetNumberAt(0)
            .unwrap_or(0.0),
        code: number("weather_code")? as u32,
        day: number("is_day")? > 0.0,
        hours,
        days,
    })
}

// Only called while the tab is visible, so nothing updates in the background
fn refresh() {
    let (auto, place) = {
        let mut s = state();
        let mut changed = false;
        let first = !s.loaded;
        if first {
            s.loaded = true;
            s.fahrenheit = read_fahrenheit();
            s.place = saved_place();
            changed = true;
        }
        let auto = first && s.place.is_none();
        let fresh = s.fetched.is_some_and(|at| at.elapsed() < STALE);
        let place = if !s.busy && !fresh {
            s.place.clone().inspect(|_| s.busy = true)
        } else {
            None
        };
        if changed {
            drop(s);
            bump();
        }
        (auto, place)
    };
    if auto {
        detect();
    }
    let Some(place) = place else { return };
    background(move || {
        let result = forecast(&place);
        let mut s = state();
        s.busy = false;
        if !s
            .place
            .as_ref()
            .is_some_and(|p| p.lat == place.lat && p.lon == place.lon)
        {
            return;
        }
        s.fetched = Some(Instant::now());
        s.failed = result.is_err();
        match result {
            Ok(data) => s.data = Some(data),
            Err(e) => eprintln!("weather failed: {e:?}"),
        }
        drop(s);
        bump();
    });
}

fn find(query: String) {
    let id = SEARCH_ID.fetch_add(1, Ordering::AcqRel) + 1;
    {
        let mut s = state();
        s.searching = true;
        s.results = None;
    }
    bump();
    background(move || {
        let found = search_places(&query).unwrap_or_else(|e| {
            eprintln!("city search failed: {e:?}");
            Vec::new()
        });
        let mut s = state();
        // a newer search, typing or Cancel makes this one stale
        if SEARCH_ID.load(Ordering::Acquire) != id {
            return;
        }
        s.searching = false;
        s.results = Some(found);
        drop(s);
        bump();
    });
}

// "Paseh, Sumedang" searches "Paseh" and keeps hits that mention Sumedang
fn search_places(query: &str) -> Result<Vec<Place>> {
    let mut parts = query.split(',').map(str::trim);
    let name = parts.next().unwrap_or_default();
    let filters: Vec<String> = parts.map(str::to_lowercase).collect();

    let json = get(&format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=20&language=en&format=json",
        Uri::EscapeComponent(&HSTRING::from(name))?
    ))?;
    let Ok(list) = json.GetNamedArray(h!("results")) else {
        return Ok(Vec::new());
    };

    let mut places = Vec::new();
    for i in 0..list.Size()? {
        let hit = list.GetObjectAt(i)?;
        let text = |key: &str| {
            hit.GetNamedString(&HSTRING::from(key))
                .ok()
                .map(|s| s.to_string())
        };
        let Some(name) = text("name") else { continue };

        let mut areas: Vec<String> = ["admin4", "admin3", "admin2", "admin1", "country"]
            .into_iter()
            .filter_map(text)
            .collect();
        areas.dedup();
        let detail = areas.join(", ");

        let haystack = format!("{name}, {detail}").to_lowercase();
        if !filters.iter().all(|f| haystack.contains(f.as_str())) {
            continue;
        }

        places.push(Place {
            area: text("admin2")
                .or_else(|| text("admin1"))
                .unwrap_or_default(),
            kind: match text("feature_code").as_deref() {
                Some("PPLC" | "PPLA") => "Capital",
                Some("PPLA2" | "ADM2") => "Regency",
                Some("PPLA3" | "ADM3") => "District",
                Some("PPLA4" | "ADM4") => "Village",
                _ => "Place",
            },
            lat: hit.GetNamedNumber(h!("latitude"))?,
            lon: hit.GetNamedNumber(h!("longitude"))?,
            name,
            detail,
        });
        if places.len() == 6 {
            break;
        }
    }

    // still identical? show coordinates so they can be told apart
    let keys: Vec<String> = places
        .iter()
        .map(|p| format!("{}|{}", p.name, p.detail))
        .collect();
    for (place, key) in places.iter_mut().zip(&keys) {
        if keys.iter().filter(|k| *k == key).count() > 1 {
            place.detail = format!("{:.3}, {:.3}  ·  {}", place.lat, place.lon, place.detail);
        }
    }
    Ok(places)
}

fn condition_label(code: u32, day: bool) -> &'static str {
    match code {
        0 if day => "Clear sky",
        0 => "Clear night",
        1 | 2 if day => "Partly cloudy",
        1..=3 => "Cloudy",
        4..=48 => "Foggy",
        49..=57 => "Drizzle",
        58..=67 => "Rain",
        68..=77 | 85 | 86 => "Snow",
        78..=84 => "Showers",
        _ => "Storm",
    }
}

fn degrees(celsius: f64, f: bool) -> String {
    let value = if f {
        celsius * 9.0 / 5.0 + 32.0
    } else {
        celsius
    };
    format!("{}°", value.round())
}

fn big_icon_format(fonts: &Fonts) -> Option<IDWriteTextFormat> {
    BIG_ICON.with_borrow_mut(|slot| {
        if let Some(f) = slot.as_ref() {
            return Some(f.clone());
        }
        let created = unsafe {
            let f = fonts
                .dwrite
                .CreateTextFormat(
                    windows::core::w!("Segoe MDL2 Assets"),
                    None,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    28.0,
                    windows::core::w!("en-us"),
                )
                .ok()?;
            let _ = f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            f
        };
        *slot = Some(created.clone());
        Some(created)
    })
}

// Fast monochrome MDL2 + tiny vector shapes (no slow CPU color emoji fallback)
fn weather_icon(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    code: u32,
    day: bool,
    cx: f32,
    cy: f32,
    alpha: f32,
    big: bool,
) {
    let big_fmt = big.then(|| big_icon_format(fonts)).flatten();
    let format = big_fmt.as_ref().unwrap_or(&fonts.icon_centered);
    let draw_g = |g: &[u16], color: u32, dx: f32, dy: f32| unsafe {
        let half = if big { 18.0 } else { 9.0 };
        brush.SetColor(&rgba(color, alpha));
        target.DrawText(
            g,
            format,
            &D2D_RECT_F {
                left: cx - half + dx,
                top: cy - half + dy,
                right: cx + half + dx,
                bottom: cy + half + dy,
            },
            brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    };
    let bar = |x: f32, y: f32, w: f32, h: f32, color: u32| unsafe {
        brush.SetColor(&rgba(color, alpha));
        target.FillRoundedRectangle(&rounded(x, y, w, h, h / 2.0), brush);
    };
    let s = if big { 1.55 } else { 1.0 };

    match code {
        0 if day => draw_g(ICON_SUN, AMBER, 0.0, 0.0),
        0 => draw_g(ICON_MOON, ACCENT, 0.0, 0.0),
        1 | 2 if day => {
            draw_g(ICON_SUN, AMBER, 3.0 * s, -3.0 * s);
            draw_g(ICON_CLOUD, INK, -2.0 * s, 2.0 * s);
        }
        1..=3 => draw_g(ICON_CLOUD, if day { INK } else { MUTED }, 0.0, 0.0),
        4..=48 => {
            bar(cx - 7.0 * s, cy - 4.0 * s, 14.0 * s, 2.0 * s, MUTED);
            bar(cx - 5.0 * s, cy, 12.0 * s, 2.0 * s, ACCENT);
            bar(cx - 7.0 * s, cy + 4.0 * s, 10.0 * s, 2.0 * s, MUTED);
        }
        49..=67 | 78..=84 => {
            draw_g(ICON_CLOUD, SKY, 0.0, -2.0 * s);
            for dx in [-4.0, 0.0, 4.0] {
                bar(cx + dx * s - 1.0, cy + 5.0 * s, 2.0, 3.8 * s, SKY);
            }
        }
        68..=77 | 85 | 86 => draw_g(ICON_SNOW, SKY, 0.0, 0.0),
        _ => {
            draw_g(ICON_CLOUD, MUTED, 0.0, -2.0 * s);
            bar(cx - 1.0, cy + 4.0 * s, 2.2 * s, 5.0 * s, AMBER);
        }
    }
}

fn ensure_cache() {
    let ver = VERSION.load(Ordering::Acquire);
    let up_to_date = CACHED.with_borrow(|c| c.as_ref().is_some_and(|v| v.version == ver));
    if up_to_date {
        return;
    }

    let built = {
        let s = state();
        let f = s.fahrenheit;
        let results = s
            .results
            .as_ref()
            .map(|list| {
                list.iter()
                    .map(|p| CachedResult {
                        name: utf16(&p.name),
                        detail: utf16(&p.detail),
                        kind: utf16(p.kind),
                    })
                    .collect()
            })
            .unwrap_or_default();

        let (code, day, temp, label, feels, metrics, hours, days) = if let Some(d) = &s.data {
            let wind = if f {
                format!("{} mph", (d.wind * 0.621371).round())
            } else {
                format!("{} km/h", d.wind.round())
            };
            let range_str = d
                .days
                .first()
                .map(|(_, hi, lo, _)| format!("{} / {}", degrees(*lo, f), degrees(*hi, f)))
                .unwrap_or_else(|| "-".into());
            let metrics = [
                (
                    utf16("HUMIDITY"),
                    utf16(&format!("{}%", d.humidity.round())),
                    SKY,
                ),
                (utf16("WIND"), utf16(&wind), MINT),
                (
                    utf16("RAIN"),
                    utf16(&format!("{}%", d.rain.round())),
                    ACCENT,
                ),
                (utf16("RANGE"), utf16(&range_str), AMBER),
            ];
            let (cold, warm) = d
                .hours
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| {
                    (lo.min(h.1), hi.max(h.1))
                });
            let hours = d
                .hours
                .iter()
                .map(|(t, temp, code, day)| CachedHour {
                    time: utf16(t),
                    temp: utf16(&degrees(*temp, f)),
                    label: utf16(condition_label(*code, *day)),
                    when: utf16(&format!("At {t}")),
                    code: *code,
                    day: *day,
                    level: ((*temp - cold) / (warm - cold).max(1.0)) as f32,
                })
                .collect();
            let days = d
                .days
                .iter()
                .map(|(date, high, low, code)| {
                    let part = |range: std::ops::Range<usize>| {
                        date.get(range).and_then(|s| s.parse().ok()).unwrap_or(1)
                    };
                    let number = to_days(part(0..4), part(5..7), part(8..10));
                    let day_name =
                        ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][weekday(number) as usize];
                    CachedDay {
                        name: utf16(day_name),
                        label: utf16(condition_label(*code, true)),
                        range: utf16(&format!("{} / {}", degrees(*low, f), degrees(*high, f))),
                        high: utf16(&degrees(*high, f)),
                        low: utf16(&format!("{day_name}  ·  Low {}", degrees(*low, f))),
                        code: *code,
                    }
                })
                .collect();
            (
                d.code,
                d.day,
                utf16(&degrees(d.temp, f)),
                utf16(condition_label(d.code, d.day)),
                utf16(&format!(
                    "Feels {}  ·  {}",
                    degrees(d.feels, f),
                    advice(d.code, d.rain, d.feels)
                )),
                metrics,
                hours,
                days,
            )
        } else {
            (
                0,
                true,
                Vec::new(),
                Vec::new(),
                Vec::new(),
                [
                    (Vec::new(), Vec::new(), SKY),
                    (Vec::new(), Vec::new(), MINT),
                    (Vec::new(), Vec::new(), ACCENT),
                    (Vec::new(), Vec::new(), AMBER),
                ],
                Vec::new(),
                Vec::new(),
            )
        };

        CachedView {
            version: ver,
            fahrenheit: f,
            has_place: s.place.is_some(),
            city: s.place.as_ref().map(|p| utf16(&p.name)).unwrap_or_default(),
            unit: utf16(if f { "°F" } else { "°C" }),
            has_data: s.data.is_some(),
            failed: s.failed,
            locating: s.locating,
            searching: s.searching,
            has_results: s.results.is_some(),
            results,
            code,
            day,
            temp,
            label,
            feels,
            metrics,
            hours,
            days,
        }
    };
    CACHED.set(Some(built));
}

fn search_buttons(width: f32) -> ([f32; 4], [f32; 4]) {
    let right = width - PAD;
    let cancel = [right - 64.0, BAR_Y, 64.0, BAR_H];
    let auto = [right - 64.0 - 6.0 - 58.0, BAR_Y, 58.0, BAR_H];
    (auto, cancel)
}

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    refresh();
    ensure_cache();

    let right = width - PAD;
    let draw_u16 = |s: &[u16], format: &IDWriteTextFormat, color: u32, rect: [f32; 4]| unsafe {
        let [left, top, right, bottom] = rect;
        brush.SetColor(&rgba(color, alpha));
        target.DrawText(
            s,
            format,
            &D2D_RECT_F {
                left,
                top,
                right,
                bottom,
            },
            brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    };
    let clipped = |s: &[u16], format: &IDWriteTextFormat, color: u32, rect: [f32; 4]| unsafe {
        let [left, top, right, bottom] = rect;
        brush.SetColor(&rgba(color, alpha));
        target.DrawText(
            s,
            format,
            &D2D_RECT_F {
                left,
                top,
                right,
                bottom,
            },
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    };
    let text = |s: &str, format: &IDWriteTextFormat, color: u32, rect: [f32; 4]| {
        draw_u16(&utf16(s), format, color, rect);
    };
    let panel = |x: f32, y: f32, w: f32, h: f32, r: f32, color: u32, a: f32| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
        target.FillRoundedRectangle(&rounded(x, y, w, h, r), brush);
    };
    let button = |rect: [f32; 4], color: u32, a: f32, r: f32| {
        let hot = fx::zone(rect);
        let [x, y, w, h] = hot.rect;
        panel(x, y, w, h, r, color, a + 0.06 * hot.amount);
        hot.glow(target, brush, r, alpha);
    };

    CACHED.with_borrow(|cache| {
        let Some(v) = cache.as_ref() else { return };

        // ---- Inline city search view ----
        if EDITING.get() || v.has_results {
            let (auto_rect, cancel_rect) = search_buttons(width);
            let input_w = auto_rect[0] - PAD - 6.0;

            panel(PAD, BAR_Y, input_w, BAR_H, 12.0, PINK, 0.10);
            unsafe {
                brush.SetColor(&rgba(PINK, 0.35 * alpha));
                target.DrawRoundedRectangle(
                    &rounded(PAD, BAR_Y, input_w, BAR_H, 12.0),
                    brush,
                    1.0,
                    None,
                );
            }
            draw_u16(
                ICON_SEARCH,
                &fonts.icon_centered,
                PINK,
                [PAD + 8.0, BAR_Y, PAD + 26.0, BAR_Y + BAR_H],
            );

            let empty = QUERY_UTF16.with_borrow(Vec::is_empty);
            if empty {
                text(
                    "City or village, add \", regency\" to narrow",
                    &fonts.date,
                    MUTED,
                    [PAD + 30.0, BAR_Y, PAD + input_w - 10.0, BAR_Y + BAR_H],
                );
                if CARET_ON.get() {
                    panel(PAD + 30.0, BAR_Y + 7.0, 2.0, BAR_H - 14.0, 1.0, PINK, 1.0);
                }
            } else {
                let text_left = PAD + 30.0;
                let text_w = (input_w - 44.0).max(20.0);
                let (sel_rect, caret_x) = QUERY.with_borrow(|q_str| {
                    let layout = INPUT_LAYOUT.with_borrow_mut(|cache| {
                        if let Some((cs, cw, l)) = cache.as_ref()
                            && cs == q_str
                            && (*cw - text_w).abs() < 0.5
                        {
                            return Some(l.clone());
                        }
                        let l = QUERY_UTF16.with_borrow(|q16| unsafe {
                            fonts
                                .dwrite
                                .CreateTextLayout(q16, &fonts.label, text_w, BAR_H)
                                .ok()
                        })?;
                        *cache = Some((q_str.clone(), text_w, l.clone()));
                        Some(l)
                    });
                    let Some(layout) = layout else {
                        return (None, text_left);
                    };
                    let hit_x = |char_idx: usize| -> f32 {
                        let (mut px, mut py) = (0.0, 0.0);
                        let mut m = DWRITE_HIT_TEST_METRICS::default();
                        unsafe {
                            let _ = layout.HitTestTextPosition(
                                utf16_pos(q_str, char_idx),
                                false,
                                &mut px,
                                &mut py,
                                &mut m,
                            );
                        }
                        text_left + px
                    };
                    let len = q_str.chars().count();
                    let (sa, sb) = selection(len);
                    let sel = (sa != sb).then(|| (hit_x(sa), hit_x(sb)));
                    (sel, hit_x(CARET.get().min(len)))
                });

                if let Some((x1, x2)) = sel_rect {
                    let sx = x1.min(x2);
                    let sw = (x2 - x1).abs().max(4.0).min(PAD + input_w - 8.0 - sx);
                    panel(sx, BAR_Y + 6.0, sw, BAR_H - 12.0, 5.0, ACCENT, 0.35);
                }
                QUERY_UTF16.with_borrow(|q| {
                    draw_u16(
                        q,
                        &fonts.label,
                        INK,
                        [text_left, BAR_Y, PAD + input_w - 14.0, BAR_Y + BAR_H],
                    );
                });
                if CARET_ON.get() {
                    panel(
                        caret_x.min(PAD + input_w - 8.0),
                        BAR_Y + 7.0,
                        2.0,
                        BAR_H - 14.0,
                        1.0,
                        PINK,
                        1.0,
                    );
                }
            }

            button(auto_rect, MINT, 0.14, 12.0);
            text(
                "Auto",
                &fonts.mini_label,
                MINT,
                [
                    auto_rect[0],
                    auto_rect[1],
                    auto_rect[0] + auto_rect[2],
                    auto_rect[1] + auto_rect[3],
                ],
            );

            button(cancel_rect, 0xFFFFFF, 0.06, 12.0);
            text(
                "Cancel",
                &fonts.mini_label,
                INK,
                [
                    cancel_rect[0],
                    cancel_rect[1],
                    cancel_rect[0] + cancel_rect[2],
                    cancel_rect[1] + cancel_rect[3],
                ],
            );

            if v.searching {
                text(
                    "Searching cities...",
                    &fonts.body,
                    MUTED,
                    [PAD, RESULT_TOP + 24.0, right, RESULT_TOP + 52.0],
                );
                return;
            }
            if v.has_results {
                if v.results.is_empty() {
                    text(
                        "No city found. Try another name.",
                        &fonts.body,
                        MUTED,
                        [PAD, RESULT_TOP + 24.0, right, RESULT_TOP + 52.0],
                    );
                    return;
                }
                for (i, place) in v.results.iter().enumerate() {
                    let hot = fx::zone(result_rect(i, width));
                    let [x, y, w, h] = hot.rect;
                    panel(x, y, w, h, 10.0, 0xFFFFFF, 0.05 + 0.05 * hot.amount);
                    hot.glow(target, brush, 10.0, alpha);
                    draw_u16(ICON_PIN, &fonts.icon, ACCENT, [x + 8.0, y, x + 24.0, y + h]);
                    clipped(
                        &place.name,
                        &fonts.label,
                        INK,
                        [x + 30.0, y + 2.0, x + w - 66.0, y + 20.0],
                    );
                    draw_u16(
                        &place.kind,
                        &fonts.mini_label,
                        MINT,
                        [x + w - 62.0, y + 4.0, x + w - 6.0, y + 18.0],
                    );
                    clipped(
                        &place.detail,
                        &fonts.date,
                        MUTED,
                        [x + 30.0, y + 18.0, x + w - 8.0, y + h - 2.0],
                    );
                }
            } else {
                text(
                    "Press Enter to search  ·  Esc to close",
                    &fonts.mini_label,
                    MUTED,
                    [PAD, RESULT_TOP + 34.0, right, RESULT_TOP + 58.0],
                );
            }
            return;
        }

        // ---- Empty / locating state ----
        if !v.has_place {
            panel(PAD, TOP, right - PAD, CARD_H, 18.0, 0xFFFFFF, 0.045);
            if v.locating {
                text(
                    "Detecting your city...",
                    &fonts.body,
                    ACCENT,
                    [PAD, TOP + 56.0, right, TOP + 94.0],
                );
            } else {
                button(
                    [width / 2.0 - 95.0, TOP + 62.0, 190.0, 34.0],
                    ACCENT,
                    0.16,
                    17.0,
                );
                text(
                    "Click to choose your city",
                    &fonts.date,
                    ACCENT,
                    [
                        width / 2.0 - 95.0,
                        TOP + 62.0,
                        width / 2.0 + 95.0,
                        TOP + 96.0,
                    ],
                );
            }
            return;
        }

        dashboard(target, brush, fonts, v, width, alpha);
    });
}

fn advice(code: u32, rain: f64, feels: f64) -> &'static str {
    match code {
        95.. => "Stay inside if you can",
        49..=67 | 78..=84 => "Bring an umbrella",
        _ if rain >= 60.0 => "Rain likely later",
        _ if feels >= 32.0 => "Drink some water",
        _ if feels <= 18.0 => "Grab a jacket",
        _ => "Nice day ahead",
    }
}

fn fill(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    [x, y, w, h]: [f32; 4],
    radius: f32,
    color: u32,
    a: f32,
) {
    unsafe {
        brush.SetColor(&rgba(color, a));
        target.FillRoundedRectangle(&rounded(x, y, w, h, radius), brush);
    }
}

// Gradient behind the big card, rebuilt only when the weather kind changes
fn sky(target: &ID2D1RenderTarget, code: u32, day: bool, alpha: f32) {
    thread_local! {
        static CACHE: RefCell<Option<(u32, ID2D1LinearGradientBrush)>> = const { RefCell::new(None) };
    }
    let (top, bottom) = match code {
        0..=2 if day => (0x3D6FC4, 0x6A4FA8),
        0..=2 => (0x1F2552, 0x3B2A63),
        3..=48 => (0x4A5578, 0x393552),
        68..=77 | 85 | 86 => (0x52709A, 0x4A4470),
        49..=84 => (0x2F4A72, 0x33305A),
        _ => (0x34285E, 0x1F1B38),
    };
    let gradient = CACHE.with_borrow_mut(|cache| {
        if let Some((key, b)) = cache.as_ref()
            && *key == top
        {
            return Some(b.clone());
        }
        let stop = |position, color| D2D1_GRADIENT_STOP {
            position,
            color: rgba(color, 1.0),
        };
        let ends = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 { X: 0.0, Y: TOP },
            endPoint: Vector2 {
                X: 0.0,
                Y: TOP + CARD_H,
            },
        };
        let created = unsafe {
            target
                .CreateGradientStopCollection(
                    &[stop(0.0, top), stop(1.0, bottom)],
                    D2D1_GAMMA_2_2,
                    D2D1_EXTEND_MODE_CLAMP,
                )
                .and_then(|stops| target.CreateLinearGradientBrush(&ends, None, &stops))
                .ok()?
        };
        *cache = Some((top, created.clone()));
        Some(created)
    });
    if let Some(gradient) = gradient {
        unsafe {
            gradient.SetOpacity(alpha);
            target.FillRoundedRectangle(&rounded(PAD, TOP, LEFT_W, CARD_H, 20.0), &gradient);
        }
    }
}

fn scene(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    code: u32,
    day: bool,
    alpha: f32,
) {
    let (cx, cy) = (PAD + LEFT_W - 46.0, TOP + 62.0);
    let dot = |x: f32, y: f32, r: f32, color: u32, a: f32| {
        fill(
            target,
            brush,
            [x - r, y - r, r * 2.0, r * 2.0],
            r,
            color,
            a * alpha,
        );
    };
    let orb = |x: f32, y: f32| {
        let color = if day { AMBER } else { 0xEDE6FF };
        dot(x, y, 28.0, color, 0.10);
        dot(x, y, 21.0, color, 0.18);
        dot(x, y, 15.0, color, 1.0);
        if !day {
            dot(x - 5.0, y - 3.0, 3.5, 0xCFC4F0, 1.0);
            dot(x + 4.0, y + 5.0, 2.5, 0xCFC4F0, 1.0);
            dot(x - 32.0, y - 14.0, 1.4, INK, 0.9);
            dot(x - 22.0, y + 16.0, 1.0, INK, 0.6);
            dot(x + 24.0, y - 20.0, 1.2, INK, 0.7);
        }
    };
    let cloud = |x: f32, y: f32, color: u32| {
        dot(x - 10.0, y + 4.0, 11.0, color, 1.0);
        dot(x + 3.0, y - 3.0, 15.0, color, 1.0);
        dot(x + 16.0, y + 6.0, 9.0, color, 1.0);
        fill(
            target,
            brush,
            [x - 21.0, y + 3.0, 46.0, 12.0],
            6.0,
            color,
            alpha,
        );
    };
    let white = 0xE9E6F5;

    match code {
        0 => orb(cx, cy),
        1 | 2 => {
            orb(cx + 8.0, cy - 9.0);
            cloud(cx - 4.0, cy + 7.0, white);
        }
        3 => {
            cloud(cx + 9.0, cy - 9.0, 0xA9A3C2);
            cloud(cx - 4.0, cy + 6.0, white);
        }
        4..=48 => {
            for (i, (dx, w)) in [(-22.0, 40.0), (-14.0, 40.0), (-24.0, 44.0), (-10.0, 30.0)]
                .into_iter()
                .enumerate()
            {
                let y = cy - 16.0 + i as f32 * 10.0;
                fill(target, brush, [cx + dx, y, w, 4.0], 2.0, white, 0.7 * alpha);
            }
        }
        68..=77 | 85 | 86 => {
            cloud(cx, cy - 8.0, white);
            for (dx, dy) in [(-12.0, 16.0), (0.0, 22.0), (12.0, 16.0)] {
                dot(cx + dx, cy + dy, 2.5, INK, 1.0);
            }
        }
        49..=84 => {
            cloud(cx, cy - 8.0, white);
            for (dx, dy) in [(-13.0, 12.0), (-1.0, 17.0), (11.0, 12.0)] {
                fill(target, brush, [cx + dx, cy + dy, 3.0, 9.0], 1.5, SKY, alpha);
            }
        }
        _ => {
            cloud(cx, cy - 8.0, 0xA9A3C2);
            unsafe {
                brush.SetColor(&rgba(AMBER, alpha));
                let bolt = [(4.0, 8.0), (-4.0, 19.0), (3.0, 19.0), (-3.0, 30.0)];
                for pair in bolt.windows(2) {
                    let point = |(x, y): (f32, f32)| Vector2 {
                        X: cx + x,
                        Y: cy + y,
                    };
                    target.DrawLine(point(pair[0]), point(pair[1]), brush, 3.0, None);
                }
            }
        }
    }
}

fn dashboard(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    v: &CachedView,
    width: f32,
    alpha: f32,
) {
    let right = width - PAD;
    let put = |s: &[u16],
               format: &IDWriteTextFormat,
               color: u32,
               a: f32,
               [left, top, r, b]: [f32; 4]| unsafe {
        brush.SetColor(&rgba(color, a * alpha));
        target.DrawText(
            s,
            format,
            &D2D_RECT_F {
                left,
                top,
                right: r,
                bottom: b,
            },
            brush,
            D2D1_DRAW_TEXT_OPTIONS_NONE,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    };

    // zones first, so the sky card knows what is being peeked at
    let col = (right - RIGHT_X - 8.0) / 6.0;
    let hour_hot: [fx::Hot; 6] =
        std::array::from_fn(|i| fx::zone([RIGHT_X + 4.0 + col * i as f32, TOP + 4.0, col, 88.0]));
    let day_w = (right - RIGHT_X - 24.0) / 5.0;
    let day_hot: [fx::Hot; 5] =
        std::array::from_fn(|i| fx::zone([RIGHT_X + (day_w + 6.0) * i as f32, DAY_Y, day_w, 58.0]));
    let hour = hour_hot
        .iter()
        .position(|h| h.amount > 0.0)
        .and_then(|i| v.hours.get(i));
    let day = day_hot
        .iter()
        .position(|h| h.amount > 0.0)
        .and_then(|i| v.days.get(i));

    let (code, light, temp, label, sub) = if let Some(h) = hour {
        (h.code, h.day, &h.temp, &h.label, &h.when)
    } else if let Some(d) = day {
        (d.code, true, &d.high, &d.label, &d.low)
    } else {
        (v.code, v.day, &v.temp, &v.label, &v.feels)
    };

    // ---- sky card ----
    let x = PAD + 12.0;
    if v.has_data {
        sky(target, code, light, alpha);
        scene(target, brush, code, light, alpha);
    } else {
        fill(
            target,
            brush,
            [PAD, TOP, LEFT_W, CARD_H],
            20.0,
            0xFFFFFF,
            0.045 * alpha,
        );
    }

    for (rect, radius) in [(city_rect(), 11.0), (unit_rect(), 11.0)] {
        let hot = fx::zone(rect);
        fill(
            target,
            brush,
            hot.rect,
            radius,
            0xFFFFFF,
            (0.14 + 0.08 * hot.amount) * alpha,
        );
        hot.glow(target, brush, radius, alpha);
    }
    let [cx, cy, cw, ch] = city_rect();
    put(
        ICON_PIN,
        &fonts.icon,
        INK,
        1.0,
        [cx + 7.0, cy, cx + 20.0, cy + ch],
    );
    unsafe {
        let clip = D2D_RECT_F {
            left: cx + 22.0,
            top: cy,
            right: cx + cw - 16.0,
            bottom: cy + ch,
        };
        target.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
        put(
            &v.city,
            &fonts.date,
            INK,
            1.0,
            [cx + 22.0, cy, cx + 400.0, cy + ch],
        );
        target.PopAxisAlignedClip();
    }
    put(
        CHEVRON,
        &fonts.date,
        INK,
        0.6,
        [cx + cw - 13.0, cy - 1.0, cx + cw - 4.0, cy + ch - 1.0],
    );
    let [ux, uy, uw, uh] = unit_rect();
    put(
        &v.unit,
        &fonts.mini_label,
        INK,
        1.0,
        [ux, uy, ux + uw, uy + uh],
    );

    if !v.has_data {
        let (msg, color) = if v.failed {
            ("Couldn't load  ·  Click to retry", RED)
        } else {
            ("Loading forecast...", MUTED)
        };
        put(
            &utf16(msg),
            &fonts.date,
            color,
            1.0,
            [x, TOP + 74.0, PAD + LEFT_W, TOP + 98.0],
        );
        return;
    }

    // hero number, scaled up from the normal hero font
    let (tx, ty, k) = (x, TOP + 34.0, 1.6);
    unsafe {
        target.SetTransform(&Matrix3x2 {
            M11: k,
            M12: 0.0,
            M21: 0.0,
            M22: k,
            M31: tx * (1.0 - k),
            M32: ty * (1.0 - k),
        });
        put(temp, &fonts.hero, INK, 1.0, [tx, ty, tx + 90.0, ty + 34.0]);
        target.SetTransform(&Matrix3x2::identity());
    }
    put(
        label,
        &fonts.time,
        INK,
        1.0,
        [x, TOP + 88.0, x + 212.0, TOP + 106.0],
    );
    put(
        sub,
        &fonts.date,
        INK,
        0.75,
        [x, TOP + 105.0, x + 212.0, TOP + 120.0],
    );

    let stat_w = (LEFT_W - 24.0) / 3.0;
    for (i, (name, value, color)) in v.metrics.iter().take(3).enumerate() {
        let sx = x + stat_w * i as f32;
        fill(
            target,
            brush,
            [sx + 2.0, TOP + 124.0, stat_w - 4.0, 30.0],
            10.0,
            0x000000,
            0.20 * alpha,
        );
        put(
            name,
            &fonts.mini_label,
            *color,
            1.0,
            [sx, TOP + 126.0, sx + stat_w, TOP + 138.0],
        );
        put(
            value,
            &fonts.mini_label,
            INK,
            1.0,
            [sx, TOP + 139.0, sx + stat_w, TOP + 152.0],
        );
    }

    // ---- hourly curve ----
    fill(
        target,
        brush,
        [RIGHT_X, TOP, right - RIGHT_X, 96.0],
        18.0,
        0xFFFFFF,
        0.045 * alpha,
    );
    let n = v.hours.len().min(6);
    let point = |i: usize| {
        (
            RIGHT_X + 4.0 + col * (i as f32 + 0.5),
            TOP + 84.0 - v.hours[i].level * 22.0,
        )
    };
    for hot in hour_hot.iter().take(n) {
        hot.glow(target, brush, 12.0, alpha);
    }
    for i in 0..n.saturating_sub(1) {
        // Catmull-Rom spline, so the line bends smoothly through every hour
        let (p0, p1) = (point(i.saturating_sub(1)), point(i));
        let (p2, p3) = (point(i + 1), point((i + 2).min(n - 1)));
        let curve = |t: f32| {
            let axis = |a: f32, b: f32, c: f32, d: f32| {
                0.5 * (2.0 * b
                    + (c - a) * t
                    + (2.0 * a - 5.0 * b + 4.0 * c - d) * t * t
                    + (3.0 * b - a - 3.0 * c + d) * t * t * t)
            };
            Vector2 {
                X: axis(p0.0, p1.0, p2.0, p3.0),
                Y: axis(p0.1, p1.1, p2.1, p3.1),
            }
        };
        unsafe {
            brush.SetColor(&rgba(ACCENT, alpha));
            for step in 0..8 {
                let (from, to) = (step as f32 / 8.0, (step + 1) as f32 / 8.0);
                target.DrawLine(curve(from), curve(to), brush, 2.0, None);
            }
        }
    }
    for (i, h) in v.hours.iter().take(n).enumerate() {
        let (px, py) = point(i);
        let r = 3.0 + 2.0 * hour_hot[i].amount;
        fill(
            target,
            brush,
            [px - r, py - r, r * 2.0, r * 2.0],
            r,
            INK,
            alpha,
        );
        let span = [px - col / 2.0, px + col / 2.0];
        put(
            &h.time,
            &fonts.mini_label,
            MUTED,
            1.0,
            [span[0], TOP + 5.0, span[1], TOP + 19.0],
        );
        weather_icon(
            target,
            brush,
            fonts,
            h.code,
            h.day,
            px,
            TOP + 30.0,
            alpha,
            false,
        );
        put(
            &h.temp,
            &fonts.mini_label,
            INK,
            1.0,
            [span[0], py - 18.0, span[1], py - 4.0],
        );
    }

    // ---- next 5 days ----
    for (i, d) in v.days.iter().take(5).enumerate() {
        let dx = RIGHT_X + (day_w + 6.0) * i as f32;
        fill(
            target,
            brush,
            [dx, DAY_Y, day_w, 58.0],
            14.0,
            0xFFFFFF,
            0.045 * alpha,
        );
        day_hot[i].glow(target, brush, 14.0, alpha);
        put(
            &d.name,
            &fonts.mini_label,
            MUTED,
            1.0,
            [dx, DAY_Y + 4.0, dx + day_w, DAY_Y + 18.0],
        );
        weather_icon(
            target,
            brush,
            fonts,
            d.code,
            true,
            dx + day_w / 2.0,
            DAY_Y + 28.0,
            alpha,
            false,
        );
        put(
            &d.range,
            &fonts.mini_label,
            INK,
            1.0,
            [dx, DAY_Y + 41.0, dx + day_w, DAY_Y + 55.0],
        );
    }
}

pub fn click(lp: LPARAM, scale: f32, width: f32) {
    let x = f32::from(lp.0 as i16) / scale;
    let y = f32::from((lp.0 >> 16) as i16) / scale;
    if y < 86.0 {
        return;
    }
    let inside = |r: [f32; 4]| (r[0]..r[0] + r[2]).contains(&x) && (r[1]..r[1] + r[3]).contains(&y);

    if EDITING.get() || state().results.is_some() {
        let (auto_rect, cancel_rect) = search_buttons(width);
        if inside(cancel_rect) {
            finish();
            return;
        }
        if inside(auto_rect) {
            close_search();
            use_auto();
            return;
        }
        let input_w = auto_rect[0] - PAD - 6.0;
        if inside([PAD, BAR_Y, input_w, BAR_H]) {
            let local_x = (x - (PAD + 30.0)).max(0.0);
            INPUT_LAYOUT.with_borrow(|cache| {
                if let Some((q_str, _, layout)) = cache.as_ref() {
                    let (mut trailing, mut inside_text) = (BOOL::default(), BOOL::default());
                    let mut m = DWRITE_HIT_TEST_METRICS::default();
                    if unsafe {
                        layout.HitTestPoint(
                            local_x,
                            BAR_H / 2.0,
                            &mut trailing,
                            &mut inside_text,
                            &mut m,
                        )
                    }
                    .is_ok()
                    {
                        let u16_idx = m.textPosition + u32::from(trailing.as_bool());
                        let char_idx = q_str
                            .chars()
                            .scan(0u32, |acc, ch| {
                                let cur = *acc;
                                *acc += ch.len_utf16() as u32;
                                Some(cur)
                            })
                            .take_while(|&pos| pos < u16_idx)
                            .count();
                        CARET.set(char_idx);
                        ANCHOR.set(char_idx);
                    }
                }
            });
            EDITING.set(true);
            reset_blink();
            return;
        }
        let picked = {
            let s = state();
            s.results.as_ref().and_then(|list| {
                list.iter()
                    .enumerate()
                    .find(|(i, _)| inside(result_rect(*i, width)))
                    .map(|(_, place)| place.clone())
            })
        };
        if let Some(place) = picked {
            choose(place);
        }
        return;
    }

    let (has_place, has_data, failed) = {
        let s = state();
        (s.place.is_some(), s.data.is_some(), s.failed)
    };
    if !has_place {
        open_search();
        return;
    }

    if inside(city_rect()) {
        open_search();
    } else if has_data && inside(unit_rect()) {
        toggle_unit();
    } else if failed {
        state().fetched = None;
        bump();
    }
}
