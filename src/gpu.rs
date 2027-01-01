// GPU usage (PDH, like Task Manager) and temperature (graphics driver). No admin needed.
use std::{cell::RefCell, collections::HashMap, ffi::c_void};
use windows::{Wdk::Graphics::Direct3D::*, Win32::System::Performance::*, core::w};

pub struct Gpu {
    adapter: u32,
    luid: String,
    pub name: String,
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
    buffer: Vec<u64>, // reused between samples, u64 keeps it aligned
    engines: HashMap<String, f64>,
    pub usage: Option<f32>,
    pub temp: Option<f32>,
}

thread_local! {
    static SHARED: RefCell<Option<Option<Gpu>>> = const { RefCell::new(None) };
}

pub fn sample() -> Option<f32> {
    SHARED.with_borrow_mut(|slot| {
        let gpu = slot.get_or_insert_with(Gpu::new).as_mut()?;
        gpu.sample_inner();
        gpu.usage
    })
}

pub fn usage() -> Option<f32> {
    SHARED.with_borrow(|slot| slot.as_ref()?.as_ref()?.usage)
}

pub fn with<R>(f: impl FnOnce(&Gpu) -> R) -> Option<R> {
    SHARED.with_borrow(|slot| slot.as_ref()?.as_ref().map(f))
}

pub fn close() {
    SHARED.take();
}

fn query_info<T>(adapter: u32, kind: KMTQUERYADAPTERINFOTYPE, out: &mut T) -> bool {
    let mut info = D3DKMT_QUERYADAPTERINFO {
        hAdapter: adapter,
        Type: kind,
        pPrivateDriverData: out as *mut T as *mut c_void,
        PrivateDriverDataSize: size_of::<T>() as u32,
    };
    unsafe { D3DKMTQueryAdapterInfo(&mut info) }.is_ok()
}

fn close_adapter(adapter: u32) {
    let info = D3DKMT_CLOSEADAPTER { hAdapter: adapter };
    let _ = unsafe { D3DKMTCloseAdapter(&info) };
}

fn temperature(adapter: u32) -> Option<f32> {
    let mut data = D3DKMT_ADAPTER_PERFDATA::default();
    // reported in tenths of a degree, 0 when the driver has no sensor
    (query_info(adapter, KMTQAITYPE_ADAPTERPERFDATA, &mut data) && data.Temperature > 0)
        .then(|| data.Temperature as f32 / 10.0)
}

// Prefers the adapter with a temperature sensor (usually the dedicated GPU)
fn pick_adapter() -> Option<(u32, String, String)> {
    let mut list = [D3DKMT_ADAPTERINFO::default(); 16];
    let mut request = D3DKMT_ENUMADAPTERS2 {
        NumAdapters: list.len() as u32,
        pAdapters: list.as_mut_ptr(),
    };
    if unsafe { D3DKMTEnumAdapters2(&mut request) }.is_err() {
        return None;
    }
    let mut best: Option<(u32, String, String)> = None;
    let mut best_has_temp = false;
    for a in list.iter().take(request.NumAdapters as usize) {
        let mut info = D3DKMT_ADAPTERREGISTRYINFO::default();
        query_info(a.hAdapter, KMTQAITYPE_ADAPTERREGISTRYINFO, &mut info);
        let end = info.AdapterString.iter().position(|&c| c == 0).unwrap_or(0);
        let name = String::from_utf16_lossy(&info.AdapterString[..end]);
        let has_temp = temperature(a.hAdapter).is_some();
        let real = !name.is_empty() && !name.contains("Basic Render");
        if real && (best.is_none() || (has_temp && !best_has_temp)) {
            if let Some(old) = best.take() {
                close_adapter(old.0);
            }
            let luid = format!(
                "luid_0x{:08x}_0x{:08x}",
                a.AdapterLuid.HighPart, a.AdapterLuid.LowPart
            );
            best = Some((a.hAdapter, luid, name));
            best_has_temp = has_temp;
        } else {
            close_adapter(a.hAdapter);
        }
    }
    best
}

impl Gpu {
    pub fn new() -> Option<Self> {
        let (adapter, luid, name) = pick_adapter()?;
        let mut gpu = Gpu {
            adapter,
            luid,
            name,
            query: Default::default(),
            counter: Default::default(),
            buffer: Vec::new(),
            engines: HashMap::new(),
            usage: None,
            temp: None,
        };
        unsafe {
            if PdhOpenQueryW(None, 0, &mut gpu.query) == 0 {
                let path = w!(r"\GPU Engine(*)\Utilization Percentage");
                PdhAddEnglishCounterW(gpu.query, path, 0, &mut gpu.counter);
            }
        }
        Some(gpu)
    }

    fn sample_inner(&mut self) {
        self.temp = temperature(self.adapter);
        self.usage = self.read_usage();
    }

    // Sum every process per engine, then show the busiest engine
    fn read_usage(&mut self) -> Option<f32> {
        unsafe {
            if self.query.0.is_null() || PdhCollectQueryData(self.query) != 0 {
                return None;
            }
            let (mut bytes, mut count) = (0u32, 0u32);
            PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut bytes,
                &mut count,
                None,
            );
            if bytes == 0 {
                return None;
            }
            self.buffer.resize((bytes as usize).div_ceil(8), 0);
            let items = self.buffer.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(
                self.counter,
                PDH_FMT_DOUBLE,
                &mut bytes,
                &mut count,
                Some(items),
            ) != 0
            {
                return None;
            }
            self.engines.clear();
            for item in std::slice::from_raw_parts(items, count as usize) {
                let val = item.FmtValue.Anonymous.doubleValue;
                if val <= 0.0 {
                    continue;
                }
                let Ok(mut name) = item.szName.to_string() else {
                    continue;
                };
                name.make_ascii_lowercase();
                if let Some(at) = name.find(&self.luid) {
                    *self.engines.entry(name.split_off(at)).or_default() += val;
                }
            }
            Some(self.engines.values().copied().fold(0.0, f64::max).min(100.0) as f32)
        }
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        if !self.query.0.is_null() {
            unsafe { PdhCloseQuery(self.query) };
        }
        close_adapter(self.adapter);
    }
}
