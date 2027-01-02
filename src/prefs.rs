use std::sync::{
    Mutex, MutexGuard,
    atomic::{AtomicBool, AtomicU32, Ordering},
};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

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
    pub clipboard_on: bool,
    pub antics: bool,
    pub glass: bool,
}

static PREFS: Mutex<Option<Prefs>> = Mutex::new(None);
static LOADED: AtomicBool = AtomicBool::new(false);
static GLASS: AtomicBool = AtomicBool::new(true);
static PRIVACY: AtomicBool = AtomicBool::new(false);
static ANIMATIONS: AtomicBool = AtomicBool::new(true);
static TOP_OFFSET: AtomicU32 = AtomicU32::new(0);

fn sync_atomics(p: &Prefs) {
    GLASS.store(p.glass, Ordering::Relaxed);
    PRIVACY.store(p.privacy, Ordering::Relaxed);
    ANIMATIONS.store(p.animations, Ordering::Relaxed);
    TOP_OFFSET.store(p.top_offset, Ordering::Relaxed);
    LOADED.store(true, Ordering::Release);
}

fn ensure_loaded() {
    if !LOADED.load(Ordering::Acquire) {
        let _ = read(|_| ());
    }
}

pub fn glass() -> bool {
    ensure_loaded();
    GLASS.load(Ordering::Relaxed)
}

pub fn privacy() -> bool {
    ensure_loaded();
    PRIVACY.load(Ordering::Relaxed)
}

pub fn animations() -> bool {
    ensure_loaded();
    ANIMATIONS.load(Ordering::Relaxed)
}

pub fn top_offset() -> u32 {
    ensure_loaded();
    TOP_OFFSET.load(Ordering::Relaxed)
}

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
        hover_ms: match number("HoverMs", 150) {
            300 => 150,
            ms => ms,
        },
        top_offset: number("TopOffset", 0),
        screen: number("Screen", 0),
        eyes: number("Eyes", 0),
        glow: flag("Glow", true),
        animations: flag("Animations", true),
        lyrics: flag("Lyrics", true),
        fullscreen_hide: flag("FullscreenHide", true),
        clipboard_on: flag("ClipboardOn", true),
        antics: flag("Antics", true),
        glass: flag("Glass", true),
    }
}

fn lock() -> MutexGuard<'static, Option<Prefs>> {
    PREFS.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn read<T>(f: impl FnOnce(&Prefs) -> T) -> T {
    f(lock().get_or_insert_with(|| {
        let p = load();
        sync_atomics(&p);
        p
    }))
}

// Change a setting and save it right away
pub fn update(f: impl FnOnce(&mut Prefs)) {
    let mut guard = lock();
    let p = guard.get_or_insert_with(|| {
        let p = load();
        sync_atomics(&p);
        p
    });

    f(p);
    sync_atomics(p);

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
        ("ClipboardOn", u32::from(p.clipboard_on)),
        ("Antics", u32::from(p.antics)),
        ("Glass", u32::from(p.glass)),
    ];

    for (name, value) in numbers {
        let _ = key.set_value(name, &value);
    }
}
