#![allow(dead_code)]

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Once;

use crate::injector;
use crate::win32::{
    enable_dark_titlebar_and_rounding, physical_core_count, system_memory_status, wide,
    CreateFontW, CreatePen, CreateSolidBrush, CreateWindowExW, DefWindowProcW, DeleteObject,
    DestroyWindow, DrawTextW, EnumDisplayDevicesW, FillRect, FreeLibrary, GetClientRect,
    GetDpiForWindow, GetModuleHandleW, GetProcAddress, IsWindow, KillTimer, LoadCursorW,
    LoadLibraryW, RegCloseKey, RegOpenKeyExW, RegQueryValueExW, RegisterClassExW, RoundRect,
    SelectObject, SendMessageW, SetBkColor, SetBkMode, SetForegroundWindow, SetTextColor, SetTimer,
    SetWindowTextW, ShowWindow, BS_OWNERDRAW, CRABB_CLR_ACCENT, CRABB_CLR_BG, CRABB_CLR_BORDER,
    CRABB_CLR_CARD, CRABB_CLR_CARD_HOVER, CRABB_CLR_GREEN, CRABB_CLR_TEXT,
    DISPLAY_DEVICEW, DRAWITEMSTRUCT, DT_CENTER, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
    DWORD, ES_AUTOVSCROLL, ES_LEFT, ES_MULTILINE, ES_READONLY, HKEY_LOCAL_MACHINE, HMODULE, HWND,
    KEY_READ, LPARAM, LRESULT, PAINTSTRUCT, PS_SOLID, RECT, REG_DWORD, REG_SZ, SW_RESTORE, UINT,
    WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLOREDIT, WM_CTLCOLORSTATIC, WM_DESTROY,
    WM_DRAWITEM, WM_KEYDOWN_MSG, WM_PAINT, WM_SETFONT, WM_TIMER, WNDCLASSEXW, WPARAM, WS_CAPTION,
    WS_CHILD, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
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
            "Loading Moonshine...".to_string()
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

// ---------------------------------------------------------------------------
// Native Win32 PC Specs Dialog
// ---------------------------------------------------------------------------

const IDC_SPECS_EDIT: usize = 2001;
const IDC_COPY_BTN: usize = 2002;
const IDC_CLOSE_BTN: usize = 2003;
const TIMER_COPY_RESET: usize = 1;
const VK_ESCAPE_I32: usize = 0x1B;

static SPECS_HWND: AtomicIsize = AtomicIsize::new(0);
static REGISTER_SPECS_CLASS: Once = Once::new();

struct SpecsDialogState {
    report: String,
    edit_hwnd: HWND,
    copy_btn_hwnd: HWND,
    copied: bool,
    font_mono: isize,
    font_ui: isize,
    font_title: isize,
    bg_brush: isize,
    edit_brush: isize,
    accent_brush: isize,
    hover_brush: isize,
    green_brush: isize,
    border_pen: isize,
    accent_pen: isize,
    card_rect: RECT,
}

pub fn show_specs_dialog(parent_hwnd: HWND, model_name: &str, model_ready: bool, vad_active: bool) {
    let existing = SPECS_HWND.load(Ordering::Acquire);
    if existing != 0 && unsafe { IsWindow(existing) } != 0 {
        unsafe {
            ShowWindow(existing, SW_RESTORE);
            SetForegroundWindow(existing);
        }
        return;
    }

    let specs = PcSpecs::collect();
    let report = specs.format_report(model_name, model_ready, vad_active);

    unsafe {
        let h_instance = GetModuleHandleW(null());
        let class_name = wide("CrabbPcSpecsClass");

        REGISTER_SPECS_CLASS.call_once(|| {
            let arrow_cursor = LoadCursorW(0, 32512 as *const u16);
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: Some(specs_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: std::mem::size_of::<isize>() as i32,
                hInstance: h_instance,
                hIcon: 0,
                hCursor: arrow_cursor,
                hbrBackground: 0,
                lpszMenuName: null(),
                lpszClassName: class_name.as_ptr(),
                hIconSm: 0,
            };
            RegisterClassExW(&wc);
        });

        let dpi = if parent_hwnd != 0 {
            GetDpiForWindow(parent_hwnd).max(96) as f32
        } else {
            96.0
        };
        let scale = dpi / 96.0;
        let win_w = (580.0 * scale).round() as i32;
        let win_h = (368.0 * scale).round() as i32;

        let screen_w = crate::win32::GetSystemMetrics(0);
        let screen_h = crate::win32::GetSystemMetrics(1);
        let x = ((screen_w - win_w) / 2).max(0);
        let y = ((screen_h - win_h) / 2).max(0);

        let state = Box::new(SpecsDialogState {
            report,
            edit_hwnd: 0,
            copy_btn_hwnd: 0,
            copied: false,
            font_mono: 0,
            font_ui: 0,
            font_title: 0,
            bg_brush: 0,
            edit_brush: 0,
            accent_brush: 0,
            hover_brush: 0,
            green_brush: 0,
            border_pen: 0,
            accent_pen: 0,
            card_rect: RECT::default(),
        });
        let state_ptr = Box::into_raw(state);

        let title = wide("Crabb — PC Specs");
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            x,
            y,
            win_w,
            win_h,
            parent_hwnd,
            0,
            h_instance,
            state_ptr as *mut c_void,
        );

        if hwnd != 0 {
            SPECS_HWND.store(hwnd, Ordering::Release);
            enable_dark_titlebar_and_rounding(hwnd, CRABB_CLR_BORDER);
            SetForegroundWindow(hwnd);
        } else {
            drop(Box::from_raw(state_ptr));
        }
    }
}

#[repr(C)]
#[allow(non_snake_case)]
struct CREATESTRUCTW_MIN {
    lpCreateParams: *mut c_void,
}

#[link(name = "user32")]
extern "system" {
    fn GetWindowLongPtrW(hWnd: HWND, nIndex: i32) -> isize;
    fn SetWindowLongPtrW(hWnd: HWND, nIndex: i32, dwNewLong: isize) -> isize;
}

const GWLP_USERDATA_IDX: i32 = -21;

unsafe fn get_state<'a>(hwnd: HWND) -> Option<&'a mut SpecsDialogState> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA_IDX) as *mut SpecsDialogState;
    if ptr.is_null() {
        None
    } else {
        Some(&mut *ptr)
    }
}

unsafe extern "system" fn specs_wnd_proc(
    hwnd: HWND,
    msg: UINT,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = &*(lparam as *const CREATESTRUCTW_MIN);
            let state_ptr = cs.lpCreateParams as *mut SpecsDialogState;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA_IDX, state_ptr as isize);

            let state = &mut *state_ptr;
            let dpi = GetDpiForWindow(hwnd).max(96) as f32;
            let scale = dpi / 96.0;
            let pad = (16.0 * scale).round() as i32;
            let hdr_h = (38.0 * scale).round() as i32;
            let card_pad = (10.0 * scale).round() as i32;
            let btn_w = (114.0 * scale).round() as i32;
            let btn_h = (32.0 * scale).round() as i32;

            let mut rc = RECT::default();
            GetClientRect(hwnd, &mut rc);
            let cw = rc.right - rc.left;
            let ch = rc.bottom - rc.top;

            let card_top = pad + hdr_h;
            let card_bottom = (ch - pad * 2 - btn_h).max(card_top + 96);
            state.card_rect = RECT {
                left: pad,
                top: card_top,
                right: cw - pad,
                bottom: card_bottom,
            };

            let edit_h = (card_bottom - card_top - card_pad * 2).max(60);
            let edit_class = wide("EDIT");
            let edit_text = wide(&state.report);
            state.edit_hwnd = CreateWindowExW(
                0,
                edit_class.as_ptr(),
                edit_text.as_ptr(),
                WS_CHILD
                    | WS_VISIBLE
                    | WS_VSCROLL
                    | ES_LEFT
                    | ES_MULTILINE
                    | ES_AUTOVSCROLL
                    | ES_READONLY,
                pad + card_pad,
                card_top + card_pad,
                cw - pad * 2 - card_pad * 2,
                edit_h,
                hwnd,
                IDC_SPECS_EDIT as isize,
                0,
                null_mut(),
            );

            let btn_class = wide("BUTTON");
            let copy_lbl = wide("Copy Specs");
            let close_lbl = wide("Close");
            let btn_y = card_bottom + pad / 2 + (4.0 * scale).round() as i32;

            state.copy_btn_hwnd = CreateWindowExW(
                0,
                btn_class.as_ptr(),
                copy_lbl.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW,
                cw - pad * 2 - btn_w * 2,
                btn_y,
                btn_w,
                btn_h,
                hwnd,
                IDC_COPY_BTN as isize,
                0,
                null_mut(),
            );

            let close_btn = CreateWindowExW(
                0,
                btn_class.as_ptr(),
                close_lbl.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW,
                cw - pad - btn_w,
                btn_y,
                btn_w,
                btn_h,
                hwnd,
                IDC_CLOSE_BTN as isize,
                0,
                null_mut(),
            );

            let mono_face = wide("Consolas");
            state.font_mono = CreateFontW(
                -(12.5 * scale).round() as i32,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                mono_face.as_ptr(),
            );
            let ui_face = wide("Segoe UI Variable");
            state.font_ui = CreateFontW(
                -(12.5 * scale).round() as i32,
                0,
                0,
                0,
                500,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                ui_face.as_ptr(),
            );
            state.font_title = CreateFontW(
                -(15.0 * scale).round() as i32,
                0,
                0,
                0,
                600,
                0,
                0,
                0,
                1,
                0,
                0,
                5,
                0,
                ui_face.as_ptr(),
            );

            if state.font_mono != 0 {
                SendMessageW(state.edit_hwnd, WM_SETFONT, state.font_mono as usize, 1);
            }
            if state.font_ui != 0 {
                SendMessageW(state.copy_btn_hwnd, WM_SETFONT, state.font_ui as usize, 1);
                SendMessageW(close_btn, WM_SETFONT, state.font_ui as usize, 1);
            }

            state.bg_brush = CreateSolidBrush(CRABB_CLR_BG);
            state.edit_brush = CreateSolidBrush(CRABB_CLR_CARD);
            state.accent_brush = CreateSolidBrush(CRABB_CLR_ACCENT);
            state.hover_brush = CreateSolidBrush(CRABB_CLR_CARD_HOVER);
            state.green_brush = CreateSolidBrush(CRABB_CLR_GREEN);
            state.border_pen = CreatePen(PS_SOLID, 1, CRABB_CLR_BORDER);
            state.accent_pen = CreatePen(PS_SOLID, 1, CRABB_CLR_ACCENT);
            0
        }
        WM_PAINT => {
            let mut ps = std::mem::zeroed::<PAINTSTRUCT>();
            let hdc = crate::win32::BeginPaint(hwnd, &mut ps);
            if let Some(state) = get_state(hwnd) {
                if state.bg_brush != 0 {
                    FillRect(hdc, &ps.rcPaint, state.bg_brush);
                }
                let dpi = GetDpiForWindow(hwnd).max(96) as f32;
                let s = dpi / 96.0;
                let pad = (16.0 * s).round() as i32;

                // Header accent pip + title
                let pip = RECT {
                    left: pad,
                    top: pad + (3.0 * s).round() as i32,
                    right: pad + (4.0 * s).round() as i32,
                    bottom: pad + (22.0 * s).round() as i32,
                };
                FillRect(hdc, &pip, state.accent_brush);
                SetBkMode(hdc, 1);
                if state.font_title != 0 {
                    SelectObject(hdc, state.font_title);
                }
                SetTextColor(hdc, CRABB_CLR_TEXT);
                let mut hdr = wide("PC & Runtime Specs");
                let mut hdr_rc = RECT {
                    left: pad + (12.0 * s).round() as i32,
                    top: pad,
                    right: state.card_rect.right,
                    bottom: pad + (28.0 * s).round() as i32,
                };
                DrawTextW(
                    hdc,
                    hdr.as_mut_ptr(),
                    hdr.len() as i32 - 1,
                    &mut hdr_rc,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );

                // Card around EDIT report
                SelectObject(hdc, state.edit_brush);
                SelectObject(hdc, state.border_pen);
                let rad = (8.0 * s).round() as i32;
                RoundRect(
                    hdc,
                    state.card_rect.left,
                    state.card_rect.top,
                    state.card_rect.right,
                    state.card_rect.bottom,
                    rad,
                    rad,
                );
            }
            crate::win32::EndPaint(hwnd, &ps);
            0
        }
        WM_DRAWITEM => {
            let dis = &*(lparam as *const DRAWITEMSTRUCT);
            if let Some(state) = get_state(hwnd) {
                let hdc = dis.hDC;
                let rc = dis.rcItem;
                let is_close = dis.CtlID as usize == IDC_CLOSE_BTN;
                let is_pressed = (dis.itemState & 0x0001) != 0; // ODS_SELECTED
                let (fill_br, border_pen, txt_clr, label) = if is_close {
                    (state.accent_brush, state.accent_pen, CRABB_CLR_TEXT, "Close")
                } else if state.copied {
                    (state.green_brush, state.border_pen, CRABB_CLR_BG, "Copied!")
                } else if is_pressed {
                    (state.hover_brush, state.accent_pen, CRABB_CLR_TEXT, "Copy Specs")
                } else {
                    (state.edit_brush, state.border_pen, CRABB_CLR_TEXT, "Copy Specs")
                };

                FillRect(hdc, &rc, state.bg_brush);
                SelectObject(hdc, fill_br);
                SelectObject(hdc, border_pen);
                RoundRect(hdc, rc.left, rc.top, rc.right, rc.bottom, 10, 10);

                SetBkMode(hdc, 1);
                if state.font_ui != 0 {
                    SelectObject(hdc, state.font_ui);
                }
                SetTextColor(hdc, txt_clr);
                let mut wlbl = wide(label);
                let mut trc = rc;
                DrawTextW(
                    hdc,
                    wlbl.as_mut_ptr(),
                    wlbl.len() as i32 - 1,
                    &mut trc,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
            }
            1
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            if let Some(state) = get_state(hwnd) {
                let hdc = wparam as isize;
                SetTextColor(hdc, CRABB_CLR_TEXT);
                SetBkColor(hdc, CRABB_CLR_CARD);
                SetBkMode(hdc, 2); // OPAQUE
                return state.edit_brush;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_COMMAND => {
            let cmd = wparam & 0xFFFF;
            if cmd == IDC_COPY_BTN {
                if let Some(state) = get_state(hwnd) {
                    let _ = injector::copy_text(&state.report);
                    state.copied = true;
                    let copied = wide("Copied!");
                    SetWindowTextW(state.copy_btn_hwnd, copied.as_ptr());
                    crate::win32::InvalidateRect(state.copy_btn_hwnd, null(), 0);
                    SetTimer(hwnd, TIMER_COPY_RESET, 1500, null());
                }
            } else if cmd == IDC_CLOSE_BTN || cmd == 2 {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_KEYDOWN_MSG => {
            if wparam == VK_ESCAPE_I32 {
                DestroyWindow(hwnd);
                return 0;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_TIMER => {
            if wparam == TIMER_COPY_RESET {
                KillTimer(hwnd, TIMER_COPY_RESET);
                if let Some(state) = get_state(hwnd) {
                    state.copied = false;
                    let copy_lbl = wide("Copy Specs");
                    SetWindowTextW(state.copy_btn_hwnd, copy_lbl.as_ptr());
                    crate::win32::InvalidateRect(state.copy_btn_hwnd, null(), 0);
                }
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            SPECS_HWND.store(0, Ordering::Release);
            KillTimer(hwnd, TIMER_COPY_RESET);
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA_IDX) as *mut SpecsDialogState;
            if !ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA_IDX, 0);
                let state = Box::from_raw(ptr);
                for h in [
                    state.font_mono,
                    state.font_ui,
                    state.font_title,
                    state.bg_brush,
                    state.edit_brush,
                    state.accent_brush,
                    state.hover_brush,
                    state.green_brush,
                    state.border_pen,
                    state.accent_pen,
                ] {
                    if h != 0 {
                        DeleteObject(h);
                    }
                }
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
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
        let report = specs.format_report("Moonshine v2 Small", true, true);
        assert!(report.contains("OS:"));
        assert!(report.contains("CPU:"));
        assert!(report.contains("Memory:"));
        assert!(report.contains("GPU:"));
        assert!(report.contains("Moonshine v2 Small + Silero VAD (Ready)"));
    }
}
