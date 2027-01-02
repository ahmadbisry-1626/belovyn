// Night light and Do not disturb. Windows has no public API for either
use windows::{
    Win32::{
        System::Com::{
            CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        },
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::{GUID, PCWSTR, w},
};
use windows_core::HRESULT;
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE},
};

// ---------- night light ----------

const NIGHT: &str = r"Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.bluelightreductionstate\windows.data.bluelightreduction.bluelightreductionstate";

// Byte 18 is the length of the inner block: 0x15 when on, 0x13 when off.
// None if the layout isn't the one we know, so we never write over something unexpected
fn night_state(data: &[u8]) -> Option<bool> {
    if data.get(19..23)? != b"CB\x01\x00" {
        return None;
    }
    match data[18] {
        0x13 => Some(false),
        0x15 if data.get(23..25)? == [0x10, 0x00] => Some(true),
        _ => None,
    }
}

fn flip(data: &mut Vec<u8>) -> Option<()> {
    if night_state(data)? {
        data.drain(23..25);
        data[18] = 0x13;
    } else {
        data.splice(23..23, [0x10, 0x00]);
        data[18] = 0x15;
    }
    // bump the timestamp, or Windows ignores the change
    if let Some(byte) = data[10..15].iter_mut().find(|b| **b != 0xFF) {
        *byte += 1;
    }
    Some(())
}

pub fn night_light() -> Option<bool> {
    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey(NIGHT).ok()?;
    night_state(&key.get_raw_value("Data").ok()?.bytes)
}

pub fn toggle_night_light() -> Option<bool> {
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(NIGHT, KEY_QUERY_VALUE | KEY_SET_VALUE)
        .map_err(|e| eprintln!("night: open failed: {e}"))
        .ok()?;
    let mut value = key
        .get_raw_value("Data")
        .map_err(|e| eprintln!("night: read failed: {e}"))
        .ok()?;
    let mut data = value.bytes.to_vec();
    if flip(&mut data).is_none() {
        eprintln!("night: unknown data layout");
        return None;
    }
    let on = night_state(&data);
    value.bytes = data.into();
    key.set_raw_value("Data", &value)
        .map_err(|e| eprintln!("night: write failed: {e}"))
        .ok()?;
    on
}

// ---------- do not disturb ----------

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryWnfStateData(
        name: *const [u32; 2],
        type_id: *const GUID,
        scope: *const core::ffi::c_void,
        stamp: *mut u32,
        buffer: *mut core::ffi::c_void,
        size: *mut u32,
    ) -> i32;
}

// What Windows itself reports: 0 = off, 1 = priority only, 2 = alarms only.
// Cheap and safe from any thread
pub fn dnd() -> Option<bool> {
    const ACTIVE_PROFILE: [u32; 2] = [0xA3BF_1C75, 0x0D83_063E];
    let (mut stamp, mut value, mut size) = (0_u32, 0_u32, 4_u32);
    let status = unsafe {
        NtQueryWnfStateData(
            &ACTIVE_PROFILE,
            std::ptr::null(),
            std::ptr::null(),
            &mut stamp,
            (&raw mut value).cast(),
            &mut size,
        )
    };
    (status >= 0).then_some(value != 0)
}

#[windows_core::interface("6bff4732-81ec-4ffb-ae67-b6c1bc29631f")]
unsafe trait IQuietHoursSettings: windows_core::IUnknown {
    unsafe fn get_user_selected_profile(&self, id: *mut PCWSTR) -> HRESULT;
    unsafe fn set_user_selected_profile(&self, id: PCWSTR) -> HRESULT;
}

pub fn set_dnd(on: bool) -> bool {
    const SERVICE: GUID = GUID::from_u128(0xf53321fa_34f8_4b7f_b9a3_361877cb94cf);
    let profile = if on {
        w!("Microsoft.QuietHoursProfile.PriorityOnly")
    } else {
        w!("Microsoft.QuietHoursProfile.Unrestricted")
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let result =
            CoCreateInstance::<_, IQuietHoursSettings>(&SERVICE, None, CLSCTX_LOCAL_SERVER)
                .and_then(|s| s.set_user_selected_profile(profile).ok());
        result.is_ok()
    }
}

// The fallback when a Windows update breaks one of the above
pub fn open_settings(page: PCWSTR) {
    unsafe {
        ShellExecuteW(None, w!("open"), page, None, None, SW_SHOWNORMAL);
    }
}
