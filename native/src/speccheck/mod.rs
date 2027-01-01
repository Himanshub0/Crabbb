#![allow(dead_code)]

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use crate::win32::{
    physical_core_count, system_memory_status, wide, EnumDisplayDevicesW, FreeLibrary,
    GetProcAddress, LoadLibraryW, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
    DISPLAY_DEVICEW, DWORD, HKEY_LOCAL_MACHINE, HMODULE, KEY_READ, REG_DWORD, REG_SZ,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpuInfo {
    pub name: String,
    pub dedicated_vram_bytes: u64,
    pub is_software: bool,
}

#[derive(Clone, Debug)]
pub struct PcSpecs {
    pub os_name: String,
    pub os_display_version: String,
    pub os_build: String,
    pub arch: String,
    pub cpu_name: String,
    pub physical_cores: usize,
    pub logical_threads: usize,
    pub total_ram_bytes: u64,
    pub avail_ram_bytes: u64,
    pub ram_load_pct: u32,
    pub gpus: Vec<GpuInfo>,
}

impl PcSpecs {
    /// Collects current PC hardware and OS specifications via native Win32 APIs.
    pub fn collect() -> Self {
        let (os_name, os_display_version, os_build) = read_windows_version();
        let cpu_name = read_cpu_name();
        let physical_cores = physical_core_count();
        let logical_threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(physical_cores.max(1));
        let (total_ram_bytes, avail_ram_bytes, ram_load_pct) = system_memory_status();
        let gpus = detect_gpus();

        Self {
            os_name,
            os_display_version,
            os_build,
            arch: std::env::consts::ARCH.to_string(),
            cpu_name,
            physical_cores,
            logical_threads,
            total_ram_bytes,
            avail_ram_bytes,
            ram_load_pct,
            gpus,
        }
    }

    /// Formats a human-readable multi-line report suitable for the dialog and clipboard.
    pub fn format_report(&self, model_name: &str, model_ready: bool, vad_active: bool) -> String {
        let mut lines = Vec::new();

        let ver_part = if self.os_display_version.is_empty() {
            String::new()
        } else {
            format!(" {}", self.os_display_version)
        };
        let build_part = if self.os_build.is_empty() {
            String::new()
        } else {
            format!(" (Build {})", self.os_build)
        };
        lines.push(format!(
            "OS:        {}{}{} · {}",
            self.os_name, ver_part, build_part, self.arch
        ));
        lines.push(format!(
            "CPU:       {} ({} cores / {} threads)",
            self.cpu_name, self.physical_cores, self.logical_threads
        ));

        if self.total_ram_bytes > 0 {
            lines.push(format!(
                "Memory:    {} total · {} available ({}% used)",
                format_bytes(self.total_ram_bytes),
                format_bytes(self.avail_ram_bytes),
                self.ram_load_pct
            ));
        } else {
            lines.push("Memory:    Unavailable".to_string());
        }

        if self.gpus.is_empty() {
            lines.push("GPU:       Unavailable".to_string());
        } else {
            for (idx, gpu) in self.gpus.iter().enumerate() {
                let prefix = if idx == 0 { "GPU:       " } else { "           " };
                let vram = if gpu.dedicated_vram_bytes > 0 {
                    format!(" ({} VRAM)", format_bytes(gpu.dedicated_vram_bytes))
                } else {
                    String::new()
                };
                lines.push(format!("{prefix}{}{vram}", gpu.name));
            }
        }

        let asr_status = if model_ready {
            let vad = if vad_active { " + Silero VAD" } else { "" };
            format!("{model_name}{vad} (Ready)")
        } else if model_name.is_empty() {
            "Loading TinyASR...".to_string()
        } else {
            format!("{model_name} (Loading)")
        };
        lines.push(format!("Crabb ASR: {asr_status}"));

        lines.join("\r\n")
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    if bytes as f64 >= GB {
        format!("{:.1} GB", bytes as f64 / GB)
    } else {
        format!("{} MB", ((bytes as f64) / MB).round() as u64)
    }
}

fn read_reg_sz(hkey_root: isize, subkey: &str, value_name: &str) -> Option<String> {
    let subkey_w = wide(subkey);
    let val_w = wide(value_name);
    let mut hkey: isize = 0;
    let rc = unsafe { RegOpenKeyExW(hkey_root, subkey_w.as_ptr(), 0, KEY_READ, &mut hkey) };
    if rc != 0 || hkey == 0 {
        return None;
    }

    let mut ty: DWORD = 0;
    let mut cb: DWORD = 0;
    let rc_size = unsafe {
        RegQueryValueExW(
            hkey,
            val_w.as_ptr(),
            null_mut(),
            &mut ty,
            null_mut(),
            &mut cb,
        )
    };
    if rc_size != 0 || ty != REG_SZ || cb < 2 {
        unsafe { RegCloseKey(hkey) };
        return None;
    }

    let mut buf = vec![0u16; (cb as usize + 1) / 2];
    let rc_read = unsafe {
        RegQueryValueExW(
            hkey,
            val_w.as_ptr(),
            null_mut(),
            &mut ty,
            buf.as_mut_ptr() as *mut u8,
            &mut cb,
        )
    };
    unsafe { RegCloseKey(hkey) };
    if rc_read != 0 {
        return None;
    }

    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let s = String::from_utf16_lossy(&buf[..len]).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn read_reg_dword(hkey_root: isize, subkey: &str, value_name: &str) -> Option<u32> {
    let subkey_w = wide(subkey);
    let val_w = wide(value_name);
    let mut hkey: isize = 0;
    let rc = unsafe { RegOpenKeyExW(hkey_root, subkey_w.as_ptr(), 0, KEY_READ, &mut hkey) };
    if rc != 0 || hkey == 0 {
        return None;
    }

    let mut ty: DWORD = 0;
    let mut val: u32 = 0;
    let mut cb: DWORD = std::mem::size_of::<u32>() as DWORD;
    let rc_read = unsafe {
        RegQueryValueExW(
            hkey,
            val_w.as_ptr(),
            null_mut(),
            &mut ty,
            &mut val as *mut u32 as *mut u8,
            &mut cb,
        )
    };
    unsafe { RegCloseKey(hkey) };
    if rc_read == 0 && ty == REG_DWORD {
        Some(val)
    } else {
        None
    }
}

fn normalize_windows_product_name(product_name: &str, build_num: Option<u32>) -> String {
    let trimmed = product_name.trim();
    // Windows 11 keeps "Windows 10 ..." in HKLM ProductName; build >= 22000 is Windows 11.
    if let Some(build) = build_num {
        if build >= 22000 && trimmed.starts_with("Windows 10") {
            return trimmed.replacen("Windows 10", "Windows 11", 1);
        }
    }
    if trimmed.is_empty() {
        "Windows".to_string()
    } else {
        trimmed.to_string()
    }
}

fn read_windows_version() -> (String, String, String) {
    const NT_CV: &str = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";
    let raw_product = read_reg_sz(HKEY_LOCAL_MACHINE, NT_CV, "ProductName")
        .unwrap_or_else(|| "Windows".to_string());
    let display_ver = read_reg_sz(HKEY_LOCAL_MACHINE, NT_CV, "DisplayVersion")
        .or_else(|| read_reg_sz(HKEY_LOCAL_MACHINE, NT_CV, "ReleaseId"))
        .unwrap_or_default();
    let build_str = read_reg_sz(HKEY_LOCAL_MACHINE, NT_CV, "CurrentBuildNumber")
        .or_else(|| read_reg_sz(HKEY_LOCAL_MACHINE, NT_CV, "CurrentBuild"))
        .unwrap_or_default();
    let build_num = build_str.parse::<u32>().ok();
    let ubr = read_reg_dword(HKEY_LOCAL_MACHINE, NT_CV, "UBR");

    let os_name = normalize_windows_product_name(&raw_product, build_num);
    let full_build = match (build_str.is_empty(), ubr) {
        (false, Some(u)) => format!("{build_str}.{u}"),
        (false, None) => build_str,
        (true, _) => String::new(),
    };
    (os_name, display_ver, full_build)
}

fn read_cpu_name() -> String {
    let raw = read_reg_sz(
        HKEY_LOCAL_MACHINE,
        "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0",
        "ProcessorNameString",
    )
    .unwrap_or_else(|| "Unknown Processor".to_string());
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[repr(C)]
#[allow(non_snake_case)]
struct GUID {
    Data1: u32,
    Data2: u16,
    Data3: u16,
    Data4: [u8; 8],
}

#[repr(C)]
#[allow(non_snake_case)]
struct LUID {
    LowPart: u32,
    HighPart: i32,
}

#[repr(C)]
#[allow(non_snake_case)]
struct DXGI_ADAPTER_DESC1 {
    Description: [u16; 128],
    VendorId: u32,
    DeviceId: u32,
    SubSysId: u32,
    Revision: u32,
    DedicatedVideoMemory: usize,
    DedicatedSystemMemory: usize,
    SharedSystemMemory: usize,
    AdapterLuid: LUID,
    Flags: u32,
}

const IID_IDXGIFACTORY1: GUID = GUID {
    Data1: 0x770a_ae78,
    Data2: 0xf26f,
    Data3: 0x4dba,
    Data4: [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
};

const DXGI_ERROR_NOT_FOUND: i32 = 0x887A_0002u32 as i32;
const DXGI_ADAPTER_FLAG_SOFTWARE: u32 = 2;

unsafe fn com_vtable(obj: *mut c_void) -> *const *const c_void {
    *(obj as *const *const *const c_void)
}

unsafe fn com_release(obj: *mut c_void) {
    if !obj.is_null() {
        let vt = com_vtable(obj);
        let release: unsafe extern "system" fn(*mut c_void) -> u32 =
            std::mem::transmute(*vt.add(2));
        let _ = release(obj);
    }
}

fn detect_gpus_dxgi() -> Vec<GpuInfo> {
    let mut out = Vec::new();
    let dxgi_w = wide("dxgi.dll");
    let h_dxgi: HMODULE = unsafe { LoadLibraryW(dxgi_w.as_ptr()) };
    if h_dxgi == 0 {
        return out;
    }

    type FnCreateDXGIFactory1 = unsafe extern "system" fn(*const GUID, *mut *mut c_void) -> i32;
    let proc = unsafe { GetProcAddress(h_dxgi, b"CreateDXGIFactory1\0".as_ptr()) };
    if proc.is_null() {
        unsafe { FreeLibrary(h_dxgi) };
        return out;
    }

    let create_factory: FnCreateDXGIFactory1 = unsafe { std::mem::transmute(proc) };
    let mut factory: *mut c_void = null_mut();
    let hr = unsafe { create_factory(&IID_IDXGIFACTORY1, &mut factory) };
    if hr < 0 || factory.is_null() {
        unsafe { FreeLibrary(h_dxgi) };
        return out;
    }

    unsafe {
        let vt = com_vtable(factory);
        let enum_adapters1: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
            std::mem::transmute(*vt.add(12));

        let mut idx = 0u32;
        loop {
            let mut adapter: *mut c_void = null_mut();
            let hr_enum = enum_adapters1(factory, idx, &mut adapter);
            if hr_enum == DXGI_ERROR_NOT_FOUND || hr_enum < 0 || adapter.is_null() {
                break;
            }
            let avt = com_vtable(adapter);
            let get_desc1: unsafe extern "system" fn(*mut c_void, *mut DXGI_ADAPTER_DESC1) -> i32 =
                std::mem::transmute(*avt.add(10));
            let mut desc: DXGI_ADAPTER_DESC1 = std::mem::zeroed();
            if get_desc1(adapter, &mut desc) >= 0 {
                let len = desc
                    .Description
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(desc.Description.len());
                let name = String::from_utf16_lossy(&desc.Description[..len])
                    .trim()
                    .to_string();
                let is_software = (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE) != 0;
                if !name.is_empty() {
                    out.push(GpuInfo {
                        name,
                        dedicated_vram_bytes: desc.DedicatedVideoMemory as u64,
                        is_software,
                    });
                }
            }
            com_release(adapter);
            idx += 1;
        }
        com_release(factory);
        FreeLibrary(h_dxgi);
    }

    // Prefer hardware GPUs when at least one is present.
    if out.iter().any(|g| !g.is_software) {
        out.retain(|g| !g.is_software);
    }
    out
}

fn detect_gpus_fallback() -> Vec<GpuInfo> {
    let mut out = Vec::new();
    let mut idx = 0u32;
    loop {
        let mut dd = DISPLAY_DEVICEW {
            cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
            ..Default::default()
        };
        if unsafe { EnumDisplayDevicesW(null(), idx, &mut dd, 0) } == 0 {
            break;
        }
        let len = dd
            .DeviceString
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(dd.DeviceString.len());
        let name = String::from_utf16_lossy(&dd.DeviceString[..len])
            .trim()
            .to_string();
        if !name.is_empty() && !out.iter().any(|g: &GpuInfo| g.name == name) {
            out.push(GpuInfo {
                name,
                dedicated_vram_bytes: 0,
                is_software: false,
            });
        }
        idx += 1;
    }
    out
}

fn detect_gpus() -> Vec<GpuInfo> {
    let dxgi = detect_gpus_dxgi();
    if !dxgi.is_empty() {
        dxgi
    } else {
        detect_gpus_fallback()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_bytes_formats_mb_and_gb() {
        assert_eq!(format_bytes(512 * 1024 * 1024), "512 MB");
        assert_eq!(format_bytes(16 * 1024 * 1024 * 1024), "16.0 GB");
    }

    #[test]
    fn normalize_windows_product_name_upgrades_win10_label_on_build_22000_plus() {
        assert_eq!(
            normalize_windows_product_name("Windows 10 Pro", Some(22631)),
            "Windows 11 Pro"
        );
        assert_eq!(
            normalize_windows_product_name("Windows 10 Home", Some(19045)),
            "Windows 10 Home"
        );
        assert_eq!(normalize_windows_product_name("", None), "Windows");
    }

    #[test]
    fn collect_returns_populated_specs() {
        let specs = PcSpecs::collect();
        assert!(!specs.os_name.is_empty());
        assert!(!specs.cpu_name.is_empty());
        assert!(specs.physical_cores >= 1);
        assert!(specs.logical_threads >= specs.physical_cores);
        assert!(specs.total_ram_bytes > 0);
        let report = specs.format_report("Telegram TinyASR", true, true);
        assert!(report.contains("OS:"));
        assert!(report.contains("CPU:"));
        assert!(report.contains("Memory:"));
        assert!(report.contains("GPU:"));
        assert!(report.contains("Telegram TinyASR + Silero VAD (Ready)"));
    }
}
