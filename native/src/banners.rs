use std::io;
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_ALL_ACCESS},
};

const SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";
const BACKUP: &str = r"Software\Belovyn\BannerBackup";
const VALUE: &str = "ShowBanner";

fn hkcu() -> RegKey {
    RegKey::predef(HKEY_CURRENT_USER)
}

// Hide the popup for one app, remembering its original value once
pub fn silence(app_id: &str) -> io::Result<()> {
    let root = hkcu();
    let (backup, _) = root.create_subkey(BACKUP)?;
    let (app, _) = root.create_subkey(format!(r"{SETTINGS}\{app_id}"))?;

    if backup.get_value::<String, _>(app_id).is_err() {
        let previous = match app.get_value::<u32, _>(VALUE) {
            Ok(v) => v.to_string(),
            Err(_) => "absent".to_string(),
        };
        backup.set_value(app_id, &previous)?;
    }
    app.set_value(VALUE, &0u32)
}

pub fn silence_all() {
    let Ok(settings) = hkcu().open_subkey(SETTINGS) else { return };
    for name in settings.enum_keys().filter_map(Result::ok) {
        let _ = silence(&name);
    }
}

// Put every app back exactly as it was, then forget the backup
pub fn restore_all() {
    let root = hkcu();
    let Ok(backup) = root.open_subkey_with_flags(BACKUP, KEY_ALL_ACCESS) else {
        return;
    };
    let names: Vec<String> = backup.enum_values().filter_map(Result::ok).map(|v| v.0).collect();

    for name in names {
        let previous = backup.get_value::<String, _>(&name).unwrap_or_default();
        if let Ok(app) = root.open_subkey_with_flags(format!(r"{SETTINGS}\{name}"), KEY_ALL_ACCESS) {
            let _ = match previous.parse::<u32>() {
                Ok(v) => app.set_value(VALUE, &v),
                Err(_) => app.delete_value(VALUE),
            };
        }
        let _ = backup.delete_value(&name);
    }
}

// Match Windows to the saved setting
pub fn apply() {
    if crate::prefs::read(|p| p.hide_popups) {
        silence_all();
    } else {
        restore_all();
    }
}
