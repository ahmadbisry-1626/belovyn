use std::sync::{Mutex, MutexGuard};
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_SET_VALUE},
};

const KEY: &str = r"Software\Belovyn\Native";

pub struct Prefs {
    pub hide_popups: bool,
    pub privacy: bool,
    pub muted: Vec<String>,

    pub hour12: bool,
    pub sunday_first: bool,
    pub alert_secs: u32,
    pub hover_ms: u32,
    pub top_offset: u32,
    pub screen: u32,
    pub eyes: u32,
    pub glow: bool,
    pub animations: bool,
    pub lyrics: bool,
    pub fullscreen_hide: bool,
}

static PREFS: Mutex<Option<Prefs>> = Mutex::new(None);

fn load() -> Prefs {
    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey(KEY).ok();

    let flag = |name, default| {
        key.as_ref()
            .and_then(|k| k.get_value::<u32, _>(name).ok())
            .map(|v| v == 1)
            .unwrap_or(default)
    };

    let number = |name, default| {
        key.as_ref()
            .and_then(|k| k.get_value::<u32, _>(name).ok())
            .unwrap_or(default)
    };

    let muted: String = key
        .as_ref()
        .and_then(|k| k.get_value("Muted").ok())
        .unwrap_or_default();

    Prefs {
        hide_popups: flag("HidePopups", false),
        privacy: flag("Privacy", false),
        muted: muted.lines().map(String::from).collect(),

        hour12: flag("Hour12", false),
        sunday_first: flag("SundayFirst", false),
        alert_secs: number("AlertSecs", 5),
        hover_ms: number("HoverMs", 300),
        top_offset: number("TopOffset", 0),
        screen: number("Screen", 0),
        eyes: number("Eyes", 0),
        glow: flag("Glow", true),
        animations: flag("Animations", true),
        lyrics: flag("Lyrics", true),
        fullscreen_hide: flag("FullscreenHide", true),
    }
}

fn lock() -> MutexGuard<'static, Option<Prefs>> {
    PREFS.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn read<T>(f: impl FnOnce(&Prefs) -> T) -> T {
    f(lock().get_or_insert_with(load))
}

// Change a setting and save it right away
pub fn update(f: impl FnOnce(&mut Prefs)) {
    let mut guard = lock();
    let p = guard.get_or_insert_with(load);

    f(p);

    let Ok((key, _)) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(KEY) else {
        return;
    };

    let _ = key.set_value("Muted", &p.muted.join("\n"));

    let numbers = [
        ("HidePopups", u32::from(p.hide_popups)),
        ("Privacy", u32::from(p.privacy)),
        ("Hour12", u32::from(p.hour12)),
        ("SundayFirst", u32::from(p.sunday_first)),
        ("AlertSecs", p.alert_secs),
        ("HoverMs", p.hover_ms),
        ("TopOffset", p.top_offset),
        ("Screen", p.screen),
        ("Eyes", p.eyes),
        ("Glow", u32::from(p.glow)),
        ("Animations", u32::from(p.animations)),
        ("Lyrics", u32::from(p.lyrics)),
        ("FullscreenHide", u32::from(p.fullscreen_hide)),
    ];

    for (name, value) in numbers {
        let _ = key.set_value(name, &value);
    }
}

// Back to defaults on the next start
pub fn reset() {
    let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(KEY, KEY_SET_VALUE)
    else {
        return;
    };
    for name in [
        "HidePopups",
        "Privacy",
        "Hour12",
        "SundayFirst",
        "AlertSecs",
        "HoverMs",
        "TopOffset",
        "Screen",
        "Eyes",
        "Glow",
        "Animations",
        "Lyrics",
        "FullscreenHide",
    ] {
        let _ = key.delete_value(name);
    }
}
