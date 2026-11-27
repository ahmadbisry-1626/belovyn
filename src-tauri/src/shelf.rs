use std::{ffi::c_void, mem::size_of};

use windows::{
    Win32::{
        Foundation::SIZE,
        Graphics::Gdi::{
            BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC,
            GetDIBits, GetObjectW, HGDIOBJ, ReleaseDC,
        },
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
        UI::Shell::{
            IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY,
            SIIGBF_THUMBNAILONLY,
        },
    },
    core::HSTRING,
};

use std::path::Path;

use serde::Serialize;
use tauri::async_runtime::spawn_blocking;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathInfo {
    path: String,
    exists: bool,
    is_dir: bool,
}

/// Checks many paths at once. Runs off the main thread so a dead network
/// drive can never freeze the island.
#[tauri::command]
pub async fn shelf_stat(paths: Vec<String>) -> Result<Vec<PathInfo>, String> {
    spawn_blocking(move || {
        paths
            .into_iter()
            .map(|path| {
                let meta = std::fs::metadata(&path).ok();
                PathInfo {
                    exists: meta.is_some(),
                    is_dir: meta.is_some_and(|m| m.is_dir()),
                    path,
                }
            })
            .collect()
    })
    .await
    .map_err(|e| e.to_string())
}

/// Opens a file with its default app, or a folder in Explorer.
#[tauri::command]
pub async fn shelf_open(path: String) -> Result<(), String> {
    spawn_blocking(move || {
        if !Path::new(&path).exists() {
            return Err("File or folder no longer exists".to_string());
        }
        tauri_plugin_opener::open_path(&path, None::<&str>).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Opens Explorer with the item selected.
#[tauri::command]
pub async fn shelf_reveal(path: String) -> Result<(), String> {
    spawn_blocking(move || {
        tauri_plugin_opener::reveal_item_in_dir(&path).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

thread_local! {
    // shell calls need COM initialized once on each worker thread
    static COM_READY: () = unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    };
}

/// Returns [kind, ...png bytes]. kind: 1 = real preview, 0 = file-type icon.
fn icon_png(path: &str, size: u32) -> Result<Vec<u8>, String> {
    COM_READY.with(|_| {});

    let (rgba, w, h, kind) = unsafe {
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(&HSTRING::from(path), None).map_err(|e| e.to_string())?;

        let dim = SIZE {
            cx: size as i32,
            cy: size as i32,
        };

        // a real preview if Windows has one, otherwise the file-type icon
        let (hbm, kind) = match factory.GetImage(dim, SIIGBF_THUMBNAILONLY) {
            Ok(bitmap) => (bitmap, 1u8),
            Err(_) => (
                factory
                    .GetImage(dim, SIIGBF_ICONONLY)
                    .map_err(|e| e.to_string())?,
                0u8,
            ),
        };

        let mut bm = BITMAP::default();
        if GetObjectW(
            HGDIOBJ(hbm.0),
            size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut _ as *mut c_void),
        ) == 0
        {
            let _ = DeleteObject(HGDIOBJ(hbm.0));
            return Err("could not read bitmap".into());
        }

        let (w, h) = (bm.bmWidth, bm.bmHeight);

        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };

        let mut px = vec![0u8; (w * h * 4) as usize];
        let hdc = GetDC(None);
        let rows = GetDIBits(
            hdc,
            hbm,
            0,
            h as u32,
            Some(px.as_mut_ptr() as *mut c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, hdc);
        let _ = DeleteObject(HGDIOBJ(hbm.0));

        if rows == 0 {
            return Err("could not read pixels".into());
        }

        // BGRA -> RGBA. Some previews come with alpha 0 everywhere, so treat that as opaque.
        let has_alpha = px.chunks_exact(4).any(|p| p[3] != 0);
        for p in px.chunks_exact_mut(4) {
            let (b, g, r) = (p[0], p[1], p[2]);
            let a = if has_alpha { p[3] } else { 255 };

            // icons arrive premultiplied, PNG wants straight alpha
            let un = |c: u8| -> u8 {
                if a == 0 || a == 255 {
                    c
                } else {
                    ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8
                }
            };

            p[0] = un(r);
            p[1] = un(g);
            p[2] = un(b);
            p[3] = a;
        }

        (px, w as u32, h as u32, kind)
    };

    let mut png_bytes = Vec::with_capacity(rgba.len() / 4);
    {
        let mut enc = png::Encoder::new(&mut png_bytes, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut writer = enc.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&rgba).map_err(|e| e.to_string())?;
    }

    let mut out = Vec::with_capacity(png_bytes.len() + 1);
    out.push(kind);
    out.extend_from_slice(&png_bytes);
    Ok(out)
}

/// Raw bytes straight to the frontend (no base64, no JSON number arrays).
#[tauri::command]
pub async fn shelf_icon(path: String, size: u32) -> Result<tauri::ipc::Response, String> {
    let bytes = spawn_blocking(move || icon_png(&path, size.clamp(32, 256)))
        .await
        .map_err(|e| e.to_string())??;

    Ok(tauri::ipc::Response::new(bytes))
}
