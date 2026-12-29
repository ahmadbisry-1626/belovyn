use crate::{
    calendar::{to_days, weekday},
    ui::{Fonts, rgba, rounded, utf16},
};
use std::{
    cell::Cell,
    sync::{Mutex, MutexGuard},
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
            Gdi::*,
        },
        System::{
            LibraryLoader::GetModuleHandleW,
            WinRT::{RO_INIT_MULTITHREADED, RoInitialize},
        },
        UI::{
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::{SetFocus, VK_ESCAPE, VK_RETURN},
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, PCWSTR, Result, h, w},
};
use windows_numerics::Matrix3x2;
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

pub const WM_WEATHER: u32 = WM_APP + 21;
const KEY: &str = r"Software\Belovyn\Native";
const STALE: Duration = Duration::from_secs(15 * 60);
const PAD: f32 = 16.0;
const RIGHT_COLUMN: f32 = 210.0;
const RESULT_TOP: f32 = 110.0;
const RESULT_ROW: f32 = 31.0;

#[derive(Clone)]
struct Place {
    name: String,
    region: String,
    lat: f64,
    lon: f64,
}

// temperatures in °C and wind in km/h, converted only when drawn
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
    place: Option<Place>,
    data: Option<Data>,
    fetched: Option<Instant>,
    busy: bool,
    failed: bool,
    locating: bool,
    results: Option<Vec<Place>>, // city search matches waiting for a click
}

static STATE: Mutex<State> = Mutex::new(State {
    loaded: false,
    place: None,
    data: None,
    fetched: None,
    busy: false,
    failed: false,
    locating: false,
    results: None,
});

thread_local! {
    static OWNER: Cell<isize> = const { Cell::new(0) };
    static SEARCH: Cell<isize> = const { Cell::new(0) };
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

fn fahrenheit() -> bool {
    registry().and_then(|k| k.get_value::<u32, _>("Fahrenheit").ok()) == Some(1)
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
    let mut state = state();
    state.place = Some(place);
    (state.data, state.fetched, state.results) = (None, None, None);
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
        let mut state = state();
        if state.locating {
            return;
        }
        state.locating = true;
    }
    background(|| {
        let result = locate();
        let mut state = state();
        state.locating = false;
        match result {
            // don't override a city picked while we were waiting
            Ok(place) if state.place.is_none() => state.place = Some(place),
            Ok(_) => {}
            Err(e) => eprintln!("auto detect failed: {e:?}"),
        }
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
        let mut state = state();
        (state.place, state.data, state.fetched, state.results) = (None, None, None, None);
    }
    detect();
}

pub fn start(owner: HWND) {
    OWNER.set(owner.0 as isize);
}

fn get(url: &str) -> Result<JsonObject> {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();

    let body = agent
        .get(url)
        .header("User-Agent", "Belovyn/0.2")
        .call()
        .and_then(|mut response| response.body_mut().read_to_string())
        .map_err(|e| windows::core::Error::new(E_FAIL, e.to_string()))?;

    JsonObject::Parse(&HSTRING::from(body))
}

// Network work runs on its own thread, then pokes the island to redraw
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

    // "2026-12-27T17" finds the current hour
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
    let auto = {
        let mut state = state();
        let first = !state.loaded;
        if first {
            state.loaded = true;
            state.place = saved_place();
        }
        first && state.place.is_none()
    };
    if auto {
        detect();
    }
    let place = {
        let mut state = state();
        let fresh = state.fetched.is_some_and(|at| at.elapsed() < STALE);
        match &state.place {
            Some(place) if !state.busy && !fresh => {
                let place = place.clone();
                state.busy = true;
                place
            }
            _ => return,
        }
    };
    background(move || {
        let result = forecast(&place);
        let mut state = state();
        state.busy = false;
        // the city may have changed while we were waiting
        if !state
            .place
            .as_ref()
            .is_some_and(|p| p.lat == place.lat && p.lon == place.lon)
        {
            return;
        }
        state.fetched = Some(Instant::now());
        state.failed = result.is_err();
        match result {
            Ok(data) => state.data = Some(data),
            Err(e) => eprintln!("weather failed: {e:?}"),
        }
    });
}

fn find(query: String) {
    background(move || {
        let search = || -> Result<Vec<Place>> {
            let url = format!(
                "https://geocoding-api.open-meteo.com/v1/search?name={}&count=4&language=en&format=json",
                Uri::EscapeComponent(&HSTRING::from(&query))?
            );
            let json = get(&url)?;
            // "results" is left out when nothing matches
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
        state().results = Some(found);
    });
}

// Enter searches, Esc cancels
unsafe extern "system" fn input_proc(
    edit: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    unsafe {
        let key = wp.0 as u16;
        let ours = key == VK_RETURN.0 || key == VK_ESCAPE.0;
        if msg == WM_KEYDOWN && ours {
            if key == VK_RETURN.0 {
                let mut buffer = [0u16; 100];
                let length = GetWindowTextW(edit, &mut buffer) as usize;
                let query = String::from_utf16_lossy(&buffer[..length]);
                if query.trim().is_empty() {
                    use_auto();
                } else {
                    find(query.trim().to_string());
                }
            }
            if let Ok(window) = GetParent(edit) {
                let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            return LRESULT(0);
        }
        if msg == WM_CHAR && ours {
            return LRESULT(0); // no beep
        }
        DefSubclassProc(edit, msg, wp, lp)
    }
}

unsafe extern "system" fn search_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_DESTROY {
        SEARCH.set(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

// A tiny window with a Windows text box, the island can't take focus itself
fn open_search() -> Result<()> {
    unsafe {
        if SEARCH.get() != 0 {
            let _ = SetForegroundWindow(HWND(SEARCH.get() as *mut _));
            return Ok(());
        }
        let owner = HWND(OWNER.get() as *mut _);
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(search_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: w!("BelovynCity"),
            ..Default::default()
        };
        RegisterClassW(&class); // fails harmlessly the second time

        let scale = GetDpiForWindow(owner) as f32 / 96.0;
        let px = |v: f32| (v * scale).round() as i32;
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class.lpszClassName,
            w!("Type a city, then press Enter"),
            WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            (GetSystemMetrics(SM_CXSCREEN) - px(320.0)) / 2,
            px(270.0),
            px(320.0),
            px(72.0),
            Some(owner),
            None,
            Some(instance),
            None,
        )?;
        SEARCH.set(window.0 as isize);

        let mut area = RECT::default();
        GetClientRect(window, &mut area)?;
        let edit = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("EDIT"),
            PCWSTR::null(),
            WINDOW_STYLE(ES_AUTOHSCROLL as u32) | WS_CHILD | WS_VISIBLE | WS_BORDER,
            px(8.0),
            px(6.0),
            area.right - px(16.0),
            area.bottom - px(12.0),
            Some(window),
            None,
            Some(instance),
            None,
        )?;
        let font = GetStockObject(DEFAULT_GUI_FONT);
        SendMessageW(
            edit,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
        let _ = SetWindowSubclass(edit, Some(input_proc), 1, 0);
        let _ = SetForegroundWindow(window);
        let _ = SetFocus(Some(edit));
    }
    Ok(())
}

// WMO weather codes used by Open-Meteo
fn condition(code: u32, day: bool) -> (&'static str, &'static str) {
    match code {
        0 if day => ("☀️", "Clear sky"),
        0 => ("🌙", "Clear night"),
        1 | 2 if day => ("🌤️", "Partly cloudy"),
        1..=3 => ("☁️", "Cloudy"),
        4..=48 => ("🌫️", "Foggy"),
        49..=57 => ("🌦️", "Drizzle"),
        58..=67 => ("🌧️", "Rain"),
        68..=77 | 85 | 86 => ("🌨️", "Snow"),
        78..=84 => ("🌧️", "Rain showers"),
        _ => ("⛈️", "Thunderstorm"),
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

pub fn draw(
    target: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    width: f32,
    alpha: f32,
) {
    refresh();
    let text = |s: &str, format: &IDWriteTextFormat, color: u32, rect: [f32; 4]| unsafe {
        let [left, top, right, bottom] = rect;
        brush.SetColor(&rgba(color, alpha));
        target.DrawText(
            &utf16(s),
            format,
            &D2D_RECT_F {
                left,
                top,
                right,
                bottom,
            },
            brush,
            D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    };
    let right = width - PAD;
    let state = state();

    if let Some(results) = &state.results {
        text(
            "Cancel",
            &fonts.date,
            0x8bdfff,
            [right - 40.0, 90.0, right, 106.0],
        );
        let title = if results.is_empty() {
            "No city found"
        } else {
            "Pick your city"
        };
        text(title, &fonts.date, 0x888888, [PAD, 90.0, 200.0, 106.0]);
        for (i, place) in results.iter().enumerate() {
            let y = RESULT_TOP + RESULT_ROW * i as f32;
            unsafe {
                brush.SetColor(&rgba(0xffffff, 0.05 * alpha));
                target.FillRoundedRectangle(
                    &rounded(PAD, y, right - PAD, RESULT_ROW - 3.0, 8.0),
                    brush,
                );
            }
            let line = format!("{}  ·  {}", place.name, place.region);
            text(
                &line,
                &fonts.date,
                0xdddddd,
                [PAD + 10.0, y + 6.0, right, y + 22.0],
            );
        }
        return;
    }

    let Some(place) = &state.place else {
        let message = if state.locating {
            "Finding your city..."
        } else {
            "Click to set your city"
        };
        text(message, &fonts.body, 0x8bdfff, [PAD, 140.0, right, 170.0]);
        return;
    };
    let side = RIGHT_COLUMN - 10.0;
    text(
        &format!("{}  ›", place.name),
        &fonts.date,
        0x8bdfff,
        [PAD, 90.0, side, 106.0],
    );
    let Some(data) = &state.data else {
        let message = if state.failed {
            "Couldn't load. Click to retry"
        } else {
            "Loading..."
        };
        text(message, &fonts.body, 0x888888, [PAD, 140.0, right, 170.0]);
        return;
    };

    let f = fahrenheit();
    let (icon, label) = condition(data.code, data.day);
    // big temperature: scaled around its left edge
    let (x, y, scale) = (PAD, 126.0, 2.4);
    unsafe {
        target.SetTransform(&Matrix3x2 {
            M11: scale,
            M12: 0.0,
            M21: 0.0,
            M22: scale,
            M31: x * (1.0 - scale),
            M32: y * (1.0 - scale),
        });
    }
    text(
        &degrees(data.temp, f),
        &fonts.time,
        0xffffff,
        [x, y - 10.0, x + 60.0, y + 10.0],
    );
    unsafe {
        target.SetTransform(&Matrix3x2 {
            M11: 1.0,
            M12: 0.0,
            M21: 0.0,
            M22: 1.0,
            M31: 0.0,
            M32: 0.0,
        });
    }
    let wind = if f {
        format!("{} mph", (data.wind * 0.621371).round())
    } else {
        format!("{} km/h", data.wind.round())
    };
    let lines = [
        (format!("{icon}  {label}"), 0xdddddd, 144.0),
        (
            format!(
                "Feels {}  ·  Hum {}%",
                degrees(data.feels, f),
                data.humidity
            ),
            0x888888,
            164.0,
        ),
        (
            format!("Wind {wind}  ·  Rain {}%", data.rain),
            0x888888,
            182.0,
        ),
        (
            if f {
                "°F  (tap for °C)"
            } else {
                "°C  (tap for °F)"
            }
            .to_string(),
            0x8bdfff,
            210.0,
        ),
    ];
    for (line, color, top) in lines {
        text(&line, &fonts.date, color, [PAD, top, side, top + 16.0]);
    }

    let column = (right - RIGHT_COLUMN) / 6.0;
    for (i, (time, temp, code, day)) in data.hours.iter().enumerate() {
        let x = RIGHT_COLUMN + column * i as f32;
        let cell = |top: f32| [x, top, x + column, top + 16.0];
        text(time, &fonts.body, 0x888888, cell(90.0));
        text(condition(*code, *day).0, &fonts.body, 0xffffff, cell(108.0));
        text(&degrees(*temp, f), &fonts.body, 0xffffff, cell(126.0));
    }
    for (i, (date, high, low, code)) in data.days.iter().enumerate() {
        let top = 148.0 + 17.0 * i as f32;
        let part = |range: std::ops::Range<usize>| {
            date.get(range).and_then(|s| s.parse().ok()).unwrap_or(1)
        };
        let number = to_days(part(0..4), part(5..7), part(8..10));
        let name = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][weekday(number) as usize];
        text(
            name,
            &fonts.date,
            0x888888,
            [RIGHT_COLUMN + 10.0, top, RIGHT_COLUMN + 60.0, top + 16.0],
        );
        text(
            condition(*code, true).0,
            &fonts.body,
            0xffffff,
            [RIGHT_COLUMN + 80.0, top, RIGHT_COLUMN + 120.0, top + 16.0],
        );
        let range = format!("{} / {}", degrees(*high, f), degrees(*low, f));
        text(
            &range,
            &fonts.body,
            0xdddddd,
            [right - 110.0, top, right, top + 16.0],
        );
    }
}

pub fn click(lp: LPARAM, scale: f32, width: f32) {
    let x = f32::from(lp.0 as i16) / scale;
    let y = f32::from((lp.0 >> 16) as i16) / scale;
    if y < 86.0 {
        return;
    }
    let right = width - PAD;
    let mut state = state();

    if let Some(results) = &state.results {
        let picked = (y >= RESULT_TOP)
            .then(|| {
                results
                    .get(((y - RESULT_TOP) / RESULT_ROW) as usize)
                    .cloned()
            })
            .flatten();
        let cancel = y < RESULT_TOP && x > right - 52.0;
        if cancel {
            state.results = None;
        }
        drop(state);
        if let Some(place) = picked {
            choose(place);
        }
        return;
    }

    let city = y < 108.0 && x < RIGHT_COLUMN;
    let unit = state.data.is_some() && y >= 206.0 && x < RIGHT_COLUMN;
    if state.place.is_none() || city {
        drop(state);
        if let Err(e) = open_search() {
            eprintln!("city search failed: {e}");
        }
    } else if unit {
        drop(state);
        if let Some(key) = registry() {
            let _ = key.set_value("Fahrenheit", &u32::from(!fahrenheit()));
        }
    } else if state.failed {
        state.fetched = None;
    }
}
