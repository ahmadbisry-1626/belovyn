// Checks GitHub Releases for a newer version and installs its .msi
use std::{
    fs::File,
    os::windows::process::CommandExt,
    process::Command,
    sync::{Mutex, MutexGuard},
    thread,
    time::Duration,
};
use windows::{
    Data::Json::JsonObject,
    Win32::{
        Foundation::{LPARAM, WPARAM},
        System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize},
        UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_APP, WM_CLOSE},
    },
    core::{HSTRING, PCWSTR, h, w},
};

pub const WM_UPDATE: u32 = WM_APP + 30; // tells Settings to redraw
const LATEST: &str = "https://api.github.com/repos/ahmadbisry-1626/belovyn/releases/latest";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone)]
pub enum Status {
    Idle,
    Checking,
    Current,
    Available { version: String, url: String },
    Downloading,
    Failed,
}

static STATUS: Mutex<Status> = Mutex::new(Status::Idle);

fn lock() -> MutexGuard<'static, Status> {
    STATUS.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn status() -> Status {
    lock().clone()
}

fn set(status: Status) {
    *lock() = status;
    unsafe {
        if let Ok(window) = FindWindowW(w!("BelovynSettings"), PCWSTR::null()) {
            let _ = PostMessageW(Some(window), WM_UPDATE, WPARAM(0), LPARAM(0));
        }
    }
}

fn agent() -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(Duration::from_secs(300))) // room for a slow download
        .build()
        .into()
}

// "v0.2.10" -> [0, 2, 10], so versions compare as numbers
fn numbers(version: &str) -> Vec<u32> {
    let version = version.trim_start_matches('v');
    version.split('.').map(|n| n.parse().unwrap_or(0)).collect()
}

fn latest() -> Option<Status> {
    let body = agent()
        .get(LATEST)
        .header("User-Agent", "Belovyn")
        .call()
        .ok()?
        .body_mut()
        .read_to_string()
        .ok()?;
    let release = JsonObject::Parse(&HSTRING::from(body)).ok()?;
    let tag = release.GetNamedString(h!("tag_name")).ok()?.to_string();
    if numbers(&tag) <= numbers(env!("CARGO_PKG_VERSION")) {
        return Some(Status::Current);
    }
    let assets = release.GetNamedArray(h!("assets")).ok()?;
    let url = (0..assets.Size().ok()?)
        .filter_map(|i| assets.GetObjectAt(i).ok())
        .filter_map(|a| a.GetNamedString(h!("browser_download_url")).ok())
        .map(|url| url.to_string())
        .find(|url| url.ends_with(".msi"))?;
    let version = tag.trim_start_matches('v').to_string();
    Some(Status::Available { version, url })
}

pub fn check() {
    if matches!(status(), Status::Checking | Status::Downloading) {
        return;
    }
    set(Status::Checking);
    thread::spawn(|| {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        set(latest().unwrap_or(Status::Failed));
    });
}

fn download_and_run(url: &str) -> Option<()> {
    let msi = std::env::temp_dir().join("Belovyn-update.msi");
    let mut response = agent()
        .get(url)
        .header("User-Agent", "Belovyn")
        .call()
        .ok()?;
    let mut file = File::create(&msi).ok()?;
    std::io::copy(&mut response.body_mut().as_reader(), &mut file).ok()?;
    drop(file);

    // install, then open Belovyn again (the old one if the install was cancelled)
    let exe = std::env::current_exe().ok()?;
    Command::new("cmd")
        .raw_arg(format!(
            r#"/d /s /c "start /wait "" msiexec /i "{}" /passive & start "" "{}"""#,
            msi.display(),
            exe.display()
        ))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;

    // quit, so the installer can replace the exe
    unsafe {
        let island = FindWindowW(w!("Belovyn"), PCWSTR::null()).ok()?;
        PostMessageW(Some(island), WM_CLOSE, WPARAM(0), LPARAM(0)).ok()
    }
}

pub fn install() {
    let Status::Available { url, .. } = status() else {
        return;
    };
    set(Status::Downloading);
    thread::spawn(move || {
        if download_and_run(&url).is_none() {
            set(Status::Failed);
        }
    });
}
