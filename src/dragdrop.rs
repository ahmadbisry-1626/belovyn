// Lets files be dragged over the island: it opens as they arrive
use crate::shelf;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINTL, WPARAM},
        System::{
            Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL},
            Ole::*,
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::{
            Shell::{DragQueryFileW, HDROP},
            WindowsAndMessaging::{PostMessageW, WM_APP},
        },
    },
    core::{Ref, Result, implement},
};

pub const WM_DRAG: u32 = WM_APP + 25;
pub const ENTER: usize = 0;
pub const LEAVE: usize = 1;
pub const DROPPED: usize = 2;

const FILES: FORMATETC = FORMATETC {
    cfFormat: CF_HDROP.0,
    ptd: std::ptr::null_mut(),
    dwAspect: DVASPECT_CONTENT.0,
    lindex: -1,
    tymed: TYMED_HGLOBAL.0 as u32,
};

#[implement(IDropTarget)]
struct Target {
    hwnd: HWND,
}

impl Target {
    fn tell(&self, what: usize) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_DRAG, WPARAM(what), LPARAM(0));
        }
    }
}

fn has_files(data: &Ref<IDataObject>) -> bool {
    data.as_ref()
        .is_some_and(|d| unsafe { d.QueryGetData(&FILES) }.is_ok())
}

// We only remember the path, so never ask the source to move anything
unsafe fn answer(effect: *mut DROPEFFECT, accept: bool) {
    unsafe {
        let allowed = *effect;
        *effect = if !accept {
            DROPEFFECT_NONE
        } else if allowed.0 & DROPEFFECT_COPY.0 != 0 {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_LINK
        };
    }
}

fn paths(data: &IDataObject) -> Result<Vec<String>> {
    unsafe {
        let mut medium = data.GetData(&FILES)?;
        let drop = HDROP(medium.u.hGlobal.0);
        // index u32::MAX asks for the count
        let count = DragQueryFileW(drop, u32::MAX, None);
        let list = (0..count)
            .map(|i| {
                let mut buffer = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                let length = DragQueryFileW(drop, i, Some(&mut buffer)) as usize;
                String::from_utf16_lossy(&buffer[..length])
            })
            .collect();
        ReleaseStgMedium(&mut medium);
        Ok(list)
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        _point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let files = has_files(&data);
        unsafe { answer(effect, files) };
        if files {
            shelf::set_dragging(true);
            self.tell(ENTER);
        }
        Ok(())
    }

    fn DragOver(
        &self,
        _keys: MODIFIERKEYS_FLAGS,
        _point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        unsafe { answer(effect, shelf::dragging()) };
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        if shelf::dragging() {
            shelf::set_dragging(false);
            self.tell(LEAVE);
        }
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        _point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        let files = has_files(&data);
        unsafe { answer(effect, files) };
        shelf::set_dragging(false);
        if let Some(data) = data.as_ref().filter(|_| files) {
            shelf::add(paths(data)?);
            self.tell(DROPPED);
        }
        Ok(())
    }
}

// Call once, on the thread that owns the window
pub fn register(hwnd: HWND) -> Result<()> {
    unsafe {
        OleInitialize(None)?;
        let target: IDropTarget = Target { hwnd }.into();
        RegisterDragDrop(hwnd, &target)
    }
}
