use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use windows::UI::Notifications::UserNotification;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Serialize;
use tauri::{AppHandle, Emitter};
use windows::ApplicationModel::AppDisplayInfo;
use windows::Foundation::Size;
use windows::Storage::Streams::DataReader;

static STARTED: AtomicBool = AtomicBool::new(false);
static RESYNC: AtomicBool = AtomicBool::new(false);

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Notif {
    id: u32,
    app: String,
    app_id: String,
    title: String,
    body: String,
    time: i64,
    icon: Option<String>, // only sent the first time an app is seen
}

#[derive(Serialize, Clone)]
struct Batch {
    items: Vec<Notif>,
    silent: bool,
}

fn logo(info: &AppDisplayInfo) -> Option<String> {
    let stream = info
        .GetLogo(Size {
            Width: 48.0,
            Height: 48.0,
        })
        .ok()?
        .OpenReadAsync()
        .ok()?
        .get()
        .ok()?;
    let size = stream.Size().ok()? as u32;
    if size == 0 || size > 300_000 {
        return None;
    }
    let mime = stream.ContentType().ok()?.to_string();
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    reader.LoadAsync(size).ok()?.get().ok()?;
    let mut buf = vec![0u8; size as usize];
    reader.ReadBytes(&mut buf).ok()?;
    Some(format!("data:{mime};base64,{}", STANDARD.encode(buf)))
}

fn allowed(l: &UserNotificationListener) -> bool {
    let mut s = l
        .GetAccessStatus()
        .unwrap_or(UserNotificationListenerAccessStatus::Unspecified);
    if s == UserNotificationListenerAccessStatus::Unspecified {
        if let Ok(op) = l.RequestAccessAsync() {
            if let Ok(r) = op.get() {
                s = r;
            }
        }
    }
    s == UserNotificationListenerAccessStatus::Allowed
}

fn read(
    n: &UserNotification,
    id: u32,
    icons: &mut HashSet<String>,
) -> windows::core::Result<Notif> {
    let info = n.AppInfo()?;
    let disp = info.DisplayInfo()?;
    let app_id = info.AppUserModelId()?.to_string();
    let icon = if icons.insert(app_id.clone()) {
        logo(&disp)
    } else {
        None
    };

    let mut texts = Vec::new();
    if let Ok(binding) = n
        .Notification()
        .and_then(|x| x.Visual())
        .and_then(|v| v.GetBinding(&KnownNotificationBindings::ToastGeneric()?))
    {
        if let Ok(els) = binding.GetTextElements() {
            for t in els {
                if let Ok(s) = t.Text() {
                    texts.push(s.to_string());
                }
            }
        }
    }
    let mut it = texts.into_iter();
    let title = it.next().unwrap_or_default();
    let body = it.collect::<Vec<_>>().join("\n");

    let time = n.CreationTime()?.UniversalTime / 10_000 - 11_644_473_600_000;

    Ok(Notif {
        id,
        app: disp.DisplayName()?.to_string(),
        app_id,
        title,
        body,
        time,
        icon,
    })
}

fn scan(
    app: &AppHandle,
    listener: &UserNotificationListener,
    seen: &mut HashSet<u32>,
    icons: &mut HashSet<String>,
    silent: bool,
) -> windows::core::Result<()> {
    let list = listener
        .GetNotificationsAsync(NotificationKinds::Toast)?
        .get()?;
    let mut now = HashSet::new();
    let mut fresh = Vec::new();

    for n in list {
        let id = n.Id()?;
        now.insert(id);
        if seen.contains(&id) {
            continue;
        }

        match read(&n, id, icons) {
            Ok(item) => fresh.push(item),
            Err(_) => {
                // forget it so the next scan retries instead of losing it
                now.remove(&id);
            }
        }
    }

    let gone: Vec<u32> = seen.difference(&now).copied().collect();
    *seen = now;

    fresh.sort_by_key(|n| n.time);
    if !fresh.is_empty() {
        let _ = app.emit(
            "notif-new",
            Batch {
                items: fresh,
                silent,
            },
        );
    }
    if !gone.is_empty() {
        let _ = app.emit("notif-gone", gone);
    }
    Ok(())
}

// called by the frontend once its listeners are attached
#[tauri::command]
pub fn notif_start(app: AppHandle) {
    if STARTED.swap(true, Ordering::SeqCst) {
        RESYNC.store(true, Ordering::SeqCst); // page reloaded, send a fresh snapshot
        return;
    }

    std::thread::spawn(move || {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let Ok(listener) = UserNotificationListener::Current() else {
            return;
        };
        let mut seen = HashSet::new();
        let mut icons = HashSet::new();
        let mut silent = true;

        loop {
            if RESYNC.swap(false, Ordering::SeqCst) {
                seen.clear();
                icons.clear();
                silent = true;
            }
            if allowed(&listener) {
                let _ = scan(&app, &listener, &mut seen, &mut icons, silent);
                silent = false;
                std::thread::sleep(Duration::from_secs(2));
            } else {
                std::thread::sleep(Duration::from_secs(30));
            }
        }
    });
}

use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};

fn with_listener(
    f: fn(&UserNotificationListener, u32) -> windows::core::Result<()>,
    id: u32,
) -> Result<(), String> {
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED);
    }
    let l = UserNotificationListener::Current().map_err(|e| e.to_string())?;
    f(&l, id).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn notif_dismiss(id: u32) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_listener(|l, id| l.RemoveNotification(id), id)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn notif_clear() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| with_listener(|l, _| l.ClearNotifications(), 0))
        .await
        .map_err(|e| e.to_string())?
}
