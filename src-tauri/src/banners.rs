use std::io;
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_ALL_ACCESS};

const SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";
const BACKUP: &str = r"Software\Belovyn\BannerBackup";
const VALUE: &str = "ShowBanner";

fn hkcu() -> RegKey {
    RegKey::predef(HKEY_CURRENT_USER)
}

// hide the popup for one app, remembering its original value once
fn silence(app_id: &str) -> io::Result<()> {
    let root = hkcu();
    let (backup, _) = root.create_subkey(BACKUP)?;
    let (app, _) = root.create_subkey(format!(r"{SETTINGS}\{app_id}"))?;

    if backup.get_value::<String, _>(app_id).is_err() {
        let prev = match app.get_value::<u32, _>(VALUE) {
            Ok(v) => v.to_string(),
            Err(_) => "absent".to_string(),
        };
        backup.set_value(app_id, &prev)?;
    }
    app.set_value(VALUE, &0u32)
}

fn silence_all() -> io::Result<()> {
    let settings = hkcu().open_subkey(SETTINGS)?;
    let names: Vec<String> = settings.enum_keys().filter_map(Result::ok).collect();
    for name in names {
        let _ = silence(&name);
    }
    Ok(())
}

// put every app back exactly as it was, then forget the backup
fn restore_all() -> io::Result<()> {
    let root = hkcu();
    let Ok(backup) = root.open_subkey_with_flags(BACKUP, KEY_ALL_ACCESS) else {
        return Ok(());
    };
    let names: Vec<String> = backup
        .enum_values()
        .filter_map(Result::ok)
        .map(|(name, _)| name)
        .collect();

    for name in names {
        let prev = backup.get_value::<String, _>(&name).unwrap_or_default();
        if let Ok(app) = root.open_subkey_with_flags(format!(r"{SETTINGS}\{name}"), KEY_ALL_ACCESS)
        {
            let _ = match prev.parse::<u32>() {
                Ok(v) => app.set_value(VALUE, &v),
                Err(_) => app.delete_value(VALUE),
            };
        }
        let _ = backup.delete_value(&name);
    }
    Ok(())
}

#[tauri::command]
pub fn banners_set(enabled: bool) {
    let _ = if enabled {
        silence_all()
    } else {
        restore_all()
    };
}

#[tauri::command]
pub fn banners_silence(app_id: String) {
    let _ = silence(&app_id);
}

pub fn restore_on_exit() {
    let _ = restore_all();
}
