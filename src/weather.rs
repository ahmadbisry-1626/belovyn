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
        UI::WindowsAndMessaging::*,
    },
    core::{HSTRING, Result, h},
};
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
const LEFT_W: f32 = 258.0;
const RIGHT_X: f32 = PAD + LEFT_W + 12.0;

// Inline search layout
const BAR_Y: f32 = 90.0;
const BAR_H: f32 = 30.0;
const RESULT_TOP: f32 = 128.0;
const RESULT_ROW: f32 = 29.0;

// Pre-encoded static UTF-16 labels (zero allocations per frame)
const ICON_PIN: &[u16] = &[0xE707];
const ICON_SEARCH: &[u16] = &[0xE721];
const ICON_SUN: &[u16] = &[0xE706];
const ICON_MOON: &[u16] = &[0xE708];
const ICON_CLOUD: &[u16] = &[0xE753];
const ICON_SNOW: &[u16] = &[0xE9CA];
const ICON_BOLT: &[u16] = &[0xE945];
const CHEVRON: &[u16] = &[0x203A]; // ›

#[derive(Clone)]
struct Place {
    name: String,
    region: String,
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
    code: u32,
    day: bool,
}

struct CachedDay {
    name: Vec<u16>,
    label: Vec<u16>,
    range: Vec<u16>,
    code: u32,
    bar_start: f32,
    bar_frac: f32,
}

struct CachedResult {
    line: Vec<u16>,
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

thread_local! {
    static OWNER: Cell<isize> = const { Cell::new(0) };
    static EDITING: Cell<bool> = const { Cell::new(false) };
    static QUERY: RefCell<String> = const { RefCell::new(String::new()) };
    static QUERY_UTF16: RefCell<Vec<u16>> = const { RefCell::new(Vec::new()) };
    static QUERY_CARET: Cell<f32> = const { Cell::new(-1.0) }; // < 0 means stale
    static CACHED: RefCell<Option<CachedView>> = const { RefCell::new(None) };
    static BIG_ICON: RefCell<Option<IDWriteTextFormat>> = const { RefCell::new(None) };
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
        region: String::new(),
        lat: text("Lat")?.parse().ok()?,
        lon: text("Lon")?.parse().ok()?,
    })
}

fn choose(place: Place) {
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

fn sync_query_utf16() {
    QUERY.with_borrow(|q| {
        QUERY_UTF16.with_borrow_mut(|buf| {
            buf.clear();
            buf.extend(q.encode_utf16());
        });
    });
    QUERY_CARET.set(-1.0);
}

fn open_search() {
    QUERY.with_borrow_mut(String::clear);
    sync_query_utf16();
    EDITING.set(true);
    state().searching = false;
    bump();
}

fn close_search() {
    EDITING.set(false);
    QUERY.with_borrow_mut(String::clear);
    sync_query_utf16();
}

pub fn finish() {
    if EDITING.replace(false) {
        QUERY.with_borrow_mut(String::clear);
        sync_query_utf16();
        let mut s = state();
        s.results = None;
        s.searching = false;
        drop(s);
        bump();
    }
}

pub fn key(c: char) -> bool {
    if !EDITING.get() {
        return false;
    }
    match c {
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
            QUERY.with_borrow_mut(|q| {
                q.pop();
            });
        }
        '\u{7f}' => {
            QUERY.with_borrow_mut(|q| {
                let cut = q.trim_end().rfind(' ').map_or(0, |i| i + 1);
                q.truncate(cut);
            });
        }
        '\u{16}' => {
            if let Some(pasted) = crate::clipboard::read_text() {
                QUERY.with_borrow_mut(|q| {
                    let room = QUERY_MAX.saturating_sub(q.chars().count());
                    q.extend(
                        pasted
                            .chars()
                            .map(|ch| if ch.is_control() { ' ' } else { ch })
                            .take(room),
                    );
                });
            }
        }
        ch if !ch.is_control() => {
            let added = QUERY.with_borrow_mut(|q| {
                if q.chars().count() < QUERY_MAX {
                    q.push(ch);
                    true
                } else {
                    false
                }
            });
            if !added {
                return false;
            }
        }
        _ => return false,
    }
    sync_query_utf16();
    let mut s = state();
    if s.results.take().is_some() {
        drop(s);
        bump();
    }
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
        region: String::new(),
        lat: json.GetNamedNumber(h!("latitude"))?,
        lon: json.GetNamedNumber(h!("longitude"))?,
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
    {
        let mut s = state();
        s.searching = true;
        s.results = None;
    }
    bump();
    background(move || {
        let search = || -> Result<Vec<Place>> {
            let url = format!(
                "https://geocoding-api.open-meteo.com/v1/search?name={}&count=4&language=en&format=json",
                Uri::EscapeComponent(&HSTRING::from(&query))?
            );
            let json = get(&url)?;
            let Ok(list) = json.GetNamedArray(h!("results")) else {
                return Ok(Vec::new());
            };
            (0..list.Size()?)
                .map(|i| {
                    let hit = list.GetObjectAt(i)?;
                    let text = |name| {
                        hit.GetNamedString(&HSTRING::from(name))
                            .map(|s| s.to_string())
                    };
                    let region: Vec<String> = [text("admin1"), text("country")]
                        .into_iter()
                        .flatten()
                        .collect();
                    Ok(Place {
                        name: text("name")?,
                        region: region.join(", "),
                        lat: hit.GetNamedNumber(h!("latitude"))?,
                        lon: hit.GetNamedNumber(h!("longitude"))?,
                    })
                })
                .collect()
        };
        let found = search().unwrap_or_default();
        let mut s = state();
        s.searching = false;
        if s.results.is_none() {
            s.results = Some(found);
        }
        drop(s);
        bump();
    });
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
                    .map(|p| {
                        let line = if p.region.is_empty() {
                            p.name.clone()
                        } else {
                            format!("{}  ·  {}", p.name, p.region)
                        };
                        CachedResult { line: utf16(&line) }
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
            let hours = d
                .hours
                .iter()
                .map(|(t, temp, code, day)| CachedHour {
                    time: utf16(t),
                    temp: utf16(&degrees(*temp, f)),
                    code: *code,
                    day: *day,
                })
                .collect();
            let (week_lo, week_hi) = d.days.iter().fold(
                (f64::INFINITY, f64::NEG_INFINITY),
                |(lo, hi), (_, dhi, dlo, _)| (lo.min(*dlo), hi.max(*dhi)),
            );
            let span = (week_hi - week_lo).max(1.0);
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
                        code: *code,
                        bar_start: ((*low - week_lo) / span) as f32,
                        bar_frac: ((*high - *low) / span) as f32,
                    }
                })
                .collect();
            (
                d.code,
                d.day,
                utf16(&degrees(d.temp, f)),
                utf16(condition_label(d.code, d.day)),
                utf16(&format!("Feels {}", degrees(d.feels, f))),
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
                    "Type a city, Enter to search (empty = auto)",
                    &fonts.date,
                    MUTED,
                    [PAD + 30.0, BAR_Y, PAD + input_w - 10.0, BAR_Y + BAR_H],
                );
            } else {
                QUERY_UTF16.with_borrow(|q| {
                    draw_u16(
                        q,
                        &fonts.label,
                        INK,
                        [PAD + 30.0, BAR_Y, PAD + input_w - 14.0, BAR_Y + BAR_H],
                    );
                    let mut cx = QUERY_CARET.get();
                    if cx < 0.0 {
                        cx = unsafe {
                            fonts
                                .dwrite
                                .CreateTextLayout(q, &fonts.label, input_w - 44.0, BAR_H)
                                .ok()
                                .and_then(|layout| {
                                    let mut metrics = DWRITE_TEXT_METRICS::default();
                                    layout.GetMetrics(&mut metrics).ok()?;
                                    Some(
                                        PAD + 30.0 + metrics.widthIncludingTrailingWhitespace + 2.0,
                                    )
                                })
                                .unwrap_or(PAD + 32.0)
                        };
                        QUERY_CARET.set(cx);
                    }
                    panel(
                        cx.min(PAD + input_w - 8.0),
                        BAR_Y + 7.0,
                        2.0,
                        BAR_H - 14.0,
                        1.0,
                        PINK,
                        1.0,
                    );
                });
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
                    let y = RESULT_TOP + RESULT_ROW * i as f32;
                    let row = [PAD, y, right - PAD, RESULT_ROW - 4.0];
                    let hot = fx::zone(row);
                    let [rx, ry, rw, rh] = hot.rect;
                    panel(rx, ry, rw, rh, 10.0, 0xFFFFFF, 0.05 + 0.05 * hot.amount);
                    hot.glow(target, brush, 10.0, alpha);
                    draw_u16(
                        ICON_PIN,
                        &fonts.icon,
                        ACCENT,
                        [PAD + 10.0, y, PAD + 26.0, y + RESULT_ROW - 4.0],
                    );
                    draw_u16(
                        &place.line,
                        &fonts.date,
                        INK,
                        [PAD + 28.0, y, right - 12.0, y + RESULT_ROW - 4.0],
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

        // ---- Left Hero Card ----
        panel(PAD, TOP, LEFT_W, CARD_H, 18.0, 0xFFFFFF, 0.045);
        let inner_l = PAD + 12.0;
        let inner_r = PAD + LEFT_W - 12.0;

        let unit_rect = [inner_r - 36.0, TOP + 10.0, 36.0, 22.0];
        let city_w = unit_rect[0] - inner_l - 6.0;
        let city_rect = [inner_l, TOP + 10.0, city_w, 22.0];
        button(city_rect, 0xFFFFFF, 0.06, 11.0);
        draw_u16(
            ICON_PIN,
            &fonts.icon,
            ACCENT,
            [inner_l + 7.0, TOP + 10.0, inner_l + 20.0, TOP + 32.0],
        );
        draw_u16(
            &v.city,
            &fonts.date,
            INK,
            [
                inner_l + 22.0,
                TOP + 10.0,
                inner_l + city_w - 16.0,
                TOP + 32.0,
            ],
        );
        draw_u16(
            CHEVRON,
            &fonts.date,
            MUTED,
            [
                inner_l + city_w - 13.0,
                TOP + 9.0,
                inner_l + city_w - 4.0,
                TOP + 31.0,
            ],
        );

        button(unit_rect, ACCENT, 0.16, 11.0);
        draw_u16(
            &v.unit,
            &fonts.mini_label,
            ACCENT,
            [
                unit_rect[0],
                unit_rect[1],
                unit_rect[0] + unit_rect[2],
                unit_rect[1] + unit_rect[3],
            ],
        );

        if !v.has_data {
            let msg = if v.failed {
                "Couldn't load  ·  Click to retry"
            } else {
                "Loading forecast..."
            };
            text(
                msg,
                &fonts.date,
                if v.failed { RED } else { MUTED },
                [inner_l, TOP + 74.0, inner_r, TOP + 98.0],
            );
            return;
        }

        weather_icon(
            target,
            brush,
            fonts,
            v.code,
            v.day,
            inner_l + 20.0,
            TOP + 60.0,
            alpha,
            true,
        );
        draw_u16(
            &v.temp,
            &fonts.hero,
            INK,
            [inner_l + 44.0, TOP + 38.0, inner_l + 132.0, TOP + 80.0],
        );
        draw_u16(
            &v.label,
            &fonts.time,
            INK,
            [inner_l + 128.0, TOP + 46.0, inner_r, TOP + 66.0],
        );
        draw_u16(
            &v.feels,
            &fonts.date,
            MUTED,
            [inner_l + 128.0, TOP + 63.0, inner_r, TOP + 79.0],
        );

        // 2x2 metric pills
        let pill_w = (inner_r - inner_l - 8.0) / 2.0;
        let pill_h = 28.0;
        for (idx, (name, value, color)) in v.metrics.iter().enumerate() {
            let col = idx % 2;
            let row = idx / 2;
            let px = inner_l + (pill_w + 8.0) * col as f32;
            let py = TOP + 88.0 + (pill_h + 6.0) * row as f32;
            panel(px, py, pill_w, pill_h, 10.0, *color, 0.10);
            draw_u16(
                name,
                &fonts.mini_label,
                *color,
                [px + 6.0, py + 3.0, px + pill_w - 6.0, py + 14.0],
            );
            draw_u16(
                value,
                &fonts.date,
                INK,
                [px + 6.0, py + 13.0, px + pill_w - 6.0, py + 26.0],
            );
        }

        // ---- Right Top: Hourly strip (6 cards) ----
        let right_w = right - RIGHT_X;
        let gap = 6.0;
        let hour_w = (right_w - gap * 5.0) / 6.0;
        let hour_h = 62.0;
        for (i, h) in v.hours.iter().enumerate() {
            let hx = RIGHT_X + (hour_w + gap) * i as f32;
            panel(hx, TOP, hour_w, hour_h, 12.0, 0xFFFFFF, 0.045);
            draw_u16(
                &h.time,
                &fonts.mini_label,
                MUTED,
                [hx, TOP + 5.0, hx + hour_w, TOP + 19.0],
            );
            weather_icon(
                target,
                brush,
                fonts,
                h.code,
                h.day,
                hx + hour_w / 2.0,
                TOP + 30.0,
                alpha,
                false,
            );
            draw_u16(
                &h.temp,
                &fonts.date,
                INK,
                [hx + 2.0, TOP + 40.0, hx + hour_w - 2.0, TOP + 56.0],
            );
        }

        // ---- Right Bottom: 5-day forecast card ----
        let days_y = TOP + hour_h + 8.0;
        let days_h = CARD_H - hour_h - 8.0;
        panel(RIGHT_X, days_y, right_w, days_h, 16.0, 0xFFFFFF, 0.045);

        let row_h = (days_h - 10.0) / v.days.len().max(1) as f32;
        let bar_x = RIGHT_X + 150.0;
        let bar_w = (right - bar_x - 78.0).max(56.0);

        for (i, d) in v.days.iter().enumerate() {
            let ry = days_y + 5.0 + row_h * i as f32;
            draw_u16(
                &d.name,
                &fonts.date,
                INK,
                [RIGHT_X + 12.0, ry, RIGHT_X + 46.0, ry + row_h],
            );
            weather_icon(
                target,
                brush,
                fonts,
                d.code,
                true,
                RIGHT_X + 56.0,
                ry + row_h / 2.0,
                alpha,
                false,
            );
            draw_u16(
                &d.label,
                &fonts.date,
                MUTED,
                [RIGHT_X + 72.0, ry, bar_x - 6.0, ry + row_h],
            );

            let track_y = ry + row_h / 2.0 - 2.0;
            panel(bar_x, track_y, bar_w, 4.0, 2.0, 0xFFFFFF, 0.08);
            let fill_x = bar_x + d.bar_start * bar_w;
            let fill_w = (d.bar_frac * bar_w).max(6.0);
            panel(fill_x, track_y, fill_w, 4.0, 2.0, ACCENT, 0.85);

            draw_u16(
                &d.range,
                &fonts.mini_label,
                INK,
                [right - 72.0, ry, right - 10.0, ry + row_h],
            );
        }
    });
}

pub fn click(lp: LPARAM, scale: f32, width: f32) {
    let x = f32::from(lp.0 as i16) / scale;
    let y = f32::from((lp.0 >> 16) as i16) / scale;
    if y < 86.0 {
        return;
    }
    let right = width - PAD;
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
        let picked = {
            let s = state();
            s.results.as_ref().and_then(|results| {
                (y >= RESULT_TOP && x >= PAD && x <= right)
                    .then(|| {
                        results
                            .get(((y - RESULT_TOP) / RESULT_ROW) as usize)
                            .cloned()
                    })
                    .flatten()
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

    let inner_l = PAD + 12.0;
    let inner_r = PAD + LEFT_W - 12.0;
    let unit_rect = [inner_r - 36.0, TOP + 10.0, 36.0, 22.0];
    let city_rect = [inner_l, TOP + 10.0, unit_rect[0] - inner_l - 6.0, 22.0];

    if inside(city_rect) {
        open_search();
    } else if has_data && inside(unit_rect) {
        toggle_unit();
    } else if failed {
        state().fetched = None;
        bump();
    }
}
