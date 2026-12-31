#![allow(non_snake_case, non_camel_case_types, dead_code)]

use std::ffi::c_void;
use std::ptr::{null, null_mut};

pub type HWND = isize;
pub type HINSTANCE = isize;
pub type HICON = isize;
pub type HMENU = isize;
pub type HDC = isize;
pub type HBITMAP = isize;
pub type HHOOK = isize;
pub type HANDLE = isize;
pub type HMODULE = isize;
pub type WPARAM = usize;
pub type LPARAM = isize;
pub type LRESULT = isize;
pub type BOOL = i32;
pub type UINT = u32;
pub type DWORD = u32;

pub const WS_POPUP: u32 = 0x8000_0000;
pub const WS_EX_TOPMOST: u32 = 0x0000_0008;
pub const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
pub const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
pub const WS_EX_LAYERED: u32 = 0x0008_0000;
pub const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
pub const ULW_ALPHA: u32 = 0x0000_0002;
pub const AC_SRC_OVER: u8 = 0x00;
pub const AC_SRC_ALPHA: u8 = 0x01;

pub const SW_HIDE: i32 = 0;
pub const SW_SHOW: i32 = 5;
pub const SW_RESTORE: i32 = 9;
pub const SW_SHOWNOACTIVATE: i32 = 4;

pub const WS_OVERLAPPED: u32 = 0x0000_0000;
pub const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
pub const WS_CAPTION: u32 = 0x00C0_0000;
pub const WS_SYSMENU: u32 = 0x0008_0000;
pub const WS_MINIMIZEBOX: u32 = 0x0002_0000;
pub const WS_CLIPCHILDREN: u32 = 0x0200_0000;
pub const WS_CHILD: u32 = 0x4000_0000;
pub const WS_VISIBLE: u32 = 0x1000_0000;
pub const WS_VSCROLL: u32 = 0x0020_0000;
pub const WS_TABSTOP: u32 = 0x0001_0000;
pub const ES_LEFT: u32 = 0x0000;
pub const ES_MULTILINE: u32 = 0x0004;
pub const ES_AUTOVSCROLL: u32 = 0x0040;
pub const ES_AUTOHSCROLL: u32 = 0x0080;
pub const ES_READONLY: u32 = 0x0800;
pub const ES_WANTRETURN: u32 = 0x1000;
pub const BS_PUSHBUTTON: u32 = 0x0000;
pub const BS_DEFPUSHBUTTON: u32 = 0x0001;
pub const BS_OWNERDRAW: u32 = 0x000B;

pub const SWP_NOACTIVATE: u32 = 0x0010;
pub const SWP_NOMOVE: u32 = 0x0002;
pub const SWP_NOSIZE: u32 = 0x0001;
pub const SWP_NOZORDER: u32 = 0x0004;
pub const HWND_TOPMOST: HWND = -1;

pub const WM_CREATE: u32 = 0x0001;
pub const WM_DESTROY: u32 = 0x0002;
pub const WM_SIZE: u32 = 0x0005;
pub const WM_SETFOCUS: u32 = 0x0007;
pub const WM_PAINT: u32 = 0x000F;
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_ERASEBKGND: u32 = 0x0014;
pub const WM_DRAWITEM: u32 = 0x002B;
pub const WM_SETFONT: u32 = 0x0030;
pub const WM_SETICON: u32 = 0x0080;
pub const WM_NULL: u32 = 0x0000;
pub const ICON_SMALL: usize = 0;
pub const ICON_BIG: usize = 1;
pub const IMAGE_ICON: u32 = 1;
pub const LR_LOADFROMFILE: u32 = 0x0010;

// Shared Crabb Control Deck & Dialog Palette (Win32 COLORREF = 0x00BBGGRR)
pub const CRABB_CLR_BG: u32 = 0x00_0D_0B_0B; // #0B0B0D
pub const CRABB_CLR_RAIL: u32 = 0x00_11_0F_0F; // #0F0F11
pub const CRABB_CLR_CARD: u32 = 0x00_17_13_13; // #131317
pub const CRABB_CLR_CARD_HOVER: u32 = 0x00_22_1B_1B; // #1B1B22
pub const CRABB_CLR_BORDER: u32 = 0x00_2B_24_24; // #24242B
pub const CRABB_CLR_ACCENT: u32 = 0x00_00_4D_FF; // #FF4D00
pub const CRABB_CLR_ACCENT_DIM: u32 = 0x00_14_25_4A;
pub const CRABB_CLR_TEXT: u32 = 0x00_F6_F4_F4; // #F4F4F6
pub const CRABB_CLR_TEXT_SEC: u32 = 0x00_AF_A3_9C; // #9CA3AF
pub const CRABB_CLR_TEXT_MUTED: u32 = 0x00_80_72_6B; // #6B7280
pub const CRABB_CLR_GREEN: u32 = 0x00_81_B9_10; // #10B981
pub const CRABB_CLR_AMBER: u32 = 0x00_0B_9E_F5; // #F59E0B
pub const CRABB_CLR_ERROR: u32 = 0x00_44_44_EF; // #EF4444

#[repr(C)]
pub struct DRAWITEMSTRUCT {
    pub CtlType: UINT,
    pub CtlID: UINT,
    pub itemID: UINT,
    pub itemAction: UINT,
    pub itemState: UINT,
    pub hwndItem: HWND,
    pub hDC: HDC,
    pub rcItem: RECT,
    pub itemData: usize,
}
pub const WM_KEYDOWN_MSG: u32 = 0x0100;
pub const WM_COMMAND: u32 = 0x0111;
pub const WM_TIMER: u32 = 0x0113;
pub const WM_CTLCOLOREDIT: u32 = 0x0133;
pub const WM_CTLCOLORSTATIC: u32 = 0x0138;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_MOUSEWHEEL: u32 = 0x020A;
pub const WM_APP: u32 = 0x8000;

pub const WH_KEYBOARD_LL: i32 = 13;
pub const WM_KEYDOWN: usize = 0x0100;
pub const WM_KEYUP: usize = 0x0101;
pub const WM_SYSKEYDOWN: usize = 0x0104;
pub const WM_SYSKEYUP: usize = 0x0105;
pub const VK_RMENU: u32 = 0xA5;
pub const VK_RCONTROL: u32 = 0xA3;
pub const VK_F8: u32 = 0x77;
pub const VK_F9: u32 = 0x78;
pub const VK_F10: u32 = 0x79;
pub const VK_OEM_COMMA: u32 = 0xBC;
pub const VK_LWIN: u32 = 0x5B;
pub const VK_RWIN: u32 = 0x5C;
pub const VK_ESCAPE: u32 = 0x1B;

pub const SRCCOPY: u32 = 0x00CC_0020;
pub const HALFTONE: i32 = 4;
pub const BI_RGB: u32 = 0;
pub const DIB_RGB_COLORS: u32 = 0;

pub const SPI_GETWORKAREA: u32 = 0x0030;
pub const ERROR_ALREADY_EXISTS: u32 = 183;
pub const SM_XVIRTUALSCREEN: i32 = 76;
pub const SM_YVIRTUALSCREEN: i32 = 77;
pub const SM_CXVIRTUALSCREEN: i32 = 78;
pub const SM_CYVIRTUALSCREEN: i32 = 79;
pub const BLACK_BRUSH: i32 = 4;

pub const NIM_ADD: u32 = 0x0000_0000;
pub const NIM_DELETE: u32 = 0x0000_0002;
pub const NIF_MESSAGE: u32 = 0x0000_0001;
pub const NIF_ICON: u32 = 0x0000_0002;
pub const NIF_TIP: u32 = 0x0000_0004;

pub const MF_STRING: u32 = 0x0000_0000;
pub const MF_SEPARATOR: u32 = 0x0000_0800;
pub const MF_GRAYED: u32 = 0x0000_0001;
pub const MF_CHECKED: u32 = 0x0000_0008;
pub const TPM_LEFTALIGN: u32 = 0x0000;
pub const TPM_RIGHTALIGN: u32 = 0x0008;
pub const TPM_TOPALIGN: u32 = 0x0000;
pub const TPM_BOTTOMALIGN: u32 = 0x0020;
pub const TPM_RETURNCMD: u32 = 0x0100;

pub const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
pub const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
pub const DWMWA_BORDER_COLOR: u32 = 34;
pub const DWMWCP_ROUND: u32 = 2;

pub const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
pub const MOVEFILE_WRITE_THROUGH: u32 = 0x8;

pub const DT_LEFT: u32 = 0x0000_0000;
pub const DT_CENTER: u32 = 0x0000_0001;
pub const DT_RIGHT: u32 = 0x0000_0002;
pub const DT_VCENTER: u32 = 0x0000_0004;
pub const DT_WORDBREAK: u32 = 0x0000_0010;
pub const DT_SINGLELINE: u32 = 0x0000_0020;
pub const DT_NOPREFIX: u32 = 0x0000_0800;
pub const DT_END_ELLIPSIS: u32 = 0x0000_8000;

pub const TRANSPARENT_BK: i32 = 1;
pub const OPAQUE_BK: i32 = 2;
pub const PS_SOLID: i32 = 0;
pub const PS_DOT: i32 = 2;

pub const MB_YESNOCANCEL: u32 = 0x0000_0003;
pub const MB_ICONQUESTION: u32 = 0x0000_0020;
pub const IDYES: i32 = 6;
pub const IDNO: i32 = 7;
pub const IDCANCEL: i32 = 2;

pub const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
pub const HKEY_LOCAL_MACHINE: isize = 0x8000_0002u32 as i32 as isize;
pub const KEY_READ: u32 = 0x0002_0019;
pub const KEY_WRITE: u32 = 0x0002_0006;
pub const REG_SZ: u32 = 1;
pub const REG_DWORD: u32 = 4;

pub const DEVICE_STATE_ACTIVE: u32 = 0x0000_0001;
pub const STGM_READ: u32 = 0x0000_0000;
pub const VT_LPWSTR: u16 = 31;

pub const PIXEL_FORMAT_32BPP_PARGB: i32 = 0x000E_200B;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DISPLAY_DEVICEW {
    pub cb: DWORD,
    pub DeviceName: [u16; 32],
    pub DeviceString: [u16; 128],
    pub StateFlags: DWORD,
    pub DeviceID: [u16; 128],
    pub DeviceKey: [u16; 128],
}

impl Default for DISPLAY_DEVICEW {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct SIZE {
    pub cx: i32,
    pub cy: i32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct BLENDFUNCTION {
    pub BlendOp: u8,
    pub BlendFlags: u8,
    pub SourceConstantAlpha: u8,
    pub AlphaFormat: u8,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: UINT,
    pub wParam: WPARAM,
    pub lParam: LPARAM,
    pub time: DWORD,
    pub pt: POINT,
}

#[repr(C)]
pub struct WNDCLASSEXW {
    pub cbSize: UINT,
    pub style: UINT,
    pub lpfnWndProc: Option<unsafe extern "system" fn(HWND, UINT, WPARAM, LPARAM) -> LRESULT>,
    pub cbClsExtra: i32,
    pub cbWndExtra: i32,
    pub hInstance: HINSTANCE,
    pub hIcon: HICON,
    pub hCursor: HICON,
    pub hbrBackground: isize,
    pub lpszMenuName: *const u16,
    pub lpszClassName: *const u16,
    pub hIconSm: HICON,
}

#[repr(C)]
pub struct PAINTSTRUCT {
    pub hdc: HDC,
    pub fErase: BOOL,
    pub rcPaint: RECT,
    pub fRestore: BOOL,
    pub fIncUpdate: BOOL,
    pub rgbReserved: [u8; 32],
}

#[repr(C)]
pub struct KBDLLHOOKSTRUCT {
    pub vkCode: DWORD,
    pub scanCode: DWORD,
    pub flags: DWORD,
    pub time: DWORD,
    pub dwExtraInfo: usize,
}

#[repr(C)]
pub struct BITMAPINFOHEADER {
    pub biSize: DWORD,
    pub biWidth: i32,
    pub biHeight: i32,
    pub biPlanes: u16,
    pub biBitCount: u16,
    pub biCompression: DWORD,
    pub biSizeImage: DWORD,
    pub biXPelsPerMeter: i32,
    pub biYPelsPerMeter: i32,
    pub biClrUsed: DWORD,
    pub biClrImportant: DWORD,
}

#[repr(C)]
pub struct BITMAPINFO {
    pub bmiHeader: BITMAPINFOHEADER,
    pub bmiColors: [u32; 1],
}

#[repr(C)]
pub struct MARGINS {
    pub cxLeftWidth: i32,
    pub cxRightWidth: i32,
    pub cyTopHeight: i32,
    pub cyBottomHeight: i32,
}

#[repr(C)]
pub struct ACCENT_POLICY {
    pub AccentState: i32,
    pub AccentFlags: i32,
    pub GradientColor: u32,
    pub AnimationId: i32,
}

#[repr(C)]
pub struct WINDOWCOMPOSITIONATTRIBDATA {
    pub Attrib: u32,
    pub pvData: *mut c_void,
    pub cbData: usize,
}

#[repr(C)]
pub struct NOTIFYICONDATAW {
    pub cbSize: DWORD,
    pub hWnd: HWND,
    pub uID: UINT,
    pub uFlags: UINT,
    pub uCallbackMessage: UINT,
    pub hIcon: HICON,
    pub szTip: [u16; 128],
    pub dwState: DWORD,
    pub dwStateMask: DWORD,
    pub szInfo: [u16; 256],
    pub uVersion: UINT,
    pub szInfoTitle: [u16; 64],
    pub dwInfoFlags: DWORD,
    pub guidItem: [u8; 16],
    pub hBalloonIcon: HICON,
}

#[repr(C)]
pub struct ICONINFO {
    pub fIcon: BOOL,
    pub xHotspot: DWORD,
    pub yHotspot: DWORD,
    pub hbmMask: HBITMAP,
    pub hbmColor: HBITMAP,
}

#[repr(C)]
pub struct GdiplusStartupInput {
    pub GdiplusVersion: u32,
    pub DebugEventCallback: usize,
    pub SuppressBackgroundThread: BOOL,
    pub SuppressExternalCodecs: BOOL,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RectF {
    pub X: f32,
    pub Y: f32,
    pub Width: f32,
    pub Height: f32,
}

pub const CF_UNICODETEXT: u32 = 13;
pub const GMEM_MOVEABLE: u32 = 0x0002;
pub const INPUT_KEYBOARD: u32 = 1;
pub const KEYEVENTF_KEYUP: u32 = 0x0002;
pub const KEYEVENTF_UNICODE: u32 = 0x0004;
pub const VK_SHIFT: u16 = 0x10;
pub const VK_CONTROL: u16 = 0x11;
pub const VK_MENU: u16 = 0x12;
pub const VK_SPACE: u32 = 0x20;
pub const VK_C: u16 = 0x43;
pub const VK_E: u32 = 0x45;
pub const VK_V: u16 = 0x56;
pub const GWL_STYLE: i32 = -16;
pub const ES_PASSWORD: i32 = 0x0020;

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct GUITHREADINFO {
    pub cbSize: DWORD,
    pub flags: DWORD,
    pub hwndActive: HWND,
    pub hwndFocus: HWND,
    pub hwndCapture: HWND,
    pub hwndMenuOwner: HWND,
    pub hwndMoveSize: HWND,
    pub hwndCaret: HWND,
    pub rcCaret: RECT,
}

pub const CLSID_CUI_AUTOMATION: GUID = GUID {
    data1: 0xFF48_DBA4,
    data2: 0x60EF,
    data3: 0x4201,
    data4: [0xAA, 0x87, 0x54, 0x10, 0x3E, 0xEF, 0x59, 0x4E],
};

pub const IID_IUI_AUTOMATION: GUID = GUID {
    data1: 0x30CB_E57D,
    data2: 0xD9D0,
    data3: 0x452A,
    data4: [0xAB, 0x13, 0x7A, 0xC5, 0xAC, 0x48, 0x25, 0xEE],
};

pub const COINIT_MULTITHREADED: DWORD = 0x0;
pub const CLSCTX_ALL: DWORD = 0x17;
pub const WAIT_OBJECT_0_WIN: DWORD = 0;

pub const ATTACH_PARENT_PROCESS: DWORD = u32::MAX;
pub const STD_OUTPUT_HANDLE: DWORD = (-11i32) as u32;
pub const STD_ERROR_HANDLE: DWORD = (-12i32) as u32;
pub const GENERIC_WRITE: DWORD = 0x4000_0000;
pub const FILE_SHARE_READ: DWORD = 0x0000_0001;
pub const FILE_SHARE_WRITE: DWORD = 0x0000_0002;
pub const OPEN_EXISTING: DWORD = 3;
pub const INVALID_HANDLE_VAL: HANDLE = -1;

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct PROCESS_MEMORY_COUNTERS {
    pub cb: DWORD,
    pub PageFaultCount: DWORD,
    pub PeakWorkingSetSize: usize,
    pub WorkingSetSize: usize,
    pub QuotaPeakPagedPoolUsage: usize,
    pub QuotaPagedPoolUsage: usize,
    pub QuotaPeakNonPagedPoolUsage: usize,
    pub QuotaNonPagedPoolUsage: usize,
    pub PagefileUsage: usize,
    pub PeakPagefileUsage: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AUDIO_CLIENT_PROPERTIES {
    pub cbSize: u32,
    pub bIsOffload: BOOL,
    pub eCategory: i32,
    pub Options: u32,
}

pub const AUDIO_CATEGORY_SPEECH: i32 = 9;
pub const AUDIO_CATEGORY_VOICE_TYPING: i32 = 14;
pub const AUDCLNT_STREAMOPTIONS_NONE: u32 = 0;
pub const AUDCLNT_STREAMOPTIONS_RAW: u32 = 0x1;

pub const E_CAPTURE: i32 = 1;
pub const E_CONSOLE: i32 = 0;
pub const E_COMMUNICATIONS: i32 = 2;
pub const AUDCLNT_SHAREMODE_SHARED: i32 = 0;
pub const AUDCLNT_STREAMFLAGS_EVENTCALLBACK: u32 = 0x0004_0000;
pub const AUDCLNT_BUFFERFLAGS_SILENT: u32 = 0x2;
pub const WAVE_FORMAT_PCM_TAG: u16 = 1;
pub const WAVE_FORMAT_IEEE_FLOAT_TAG: u16 = 3;
pub const WAVE_FORMAT_EXTENSIBLE_TAG: u16 = 0xFFFE;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

pub const CLSID_MMDEVICE_ENUMERATOR: GUID = GUID {
    data1: 0xBCDE_0395,
    data2: 0xE52F,
    data3: 0x467C,
    data4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
};

pub const IID_IMMDEVICE_ENUMERATOR: GUID = GUID {
    data1: 0xA956_64D2,
    data2: 0x9614,
    data3: 0x4F35,
    data4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
};

pub const IID_IAUDIO_CLIENT: GUID = GUID {
    data1: 0x1CB9_AD4C,
    data2: 0xDBFA,
    data3: 0x4C32,
    data4: [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2],
};

pub const IID_IAUDIO_CLIENT2: GUID = GUID {
    data1: 0x7267_78CD,
    data2: 0xF60A,
    data3: 0x4EDA,
    data4: [0x82, 0xDE, 0xE4, 0x76, 0x10, 0xCD, 0x78, 0xAA],
};

pub const IID_IAUDIO_CAPTURE_CLIENT: GUID = GUID {
    data1: 0xC8AD_BD64,
    data2: 0xE71E,
    data3: 0x48A0,
    data4: [0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17],
};

pub const KSDATAFORMAT_SUBTYPE_PCM: GUID = GUID {
    data1: 0x0000_0001,
    data2: 0x0000,
    data3: 0x0010,
    data4: [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
};

pub const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID = GUID {
    data1: 0x0000_0003,
    data2: 0x0000,
    data3: 0x0010,
    data4: [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
};

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct WAVEFORMATEX_PACKED {
    pub wFormatTag: u16,
    pub nChannels: u16,
    pub nSamplesPerSec: u32,
    pub nAvgBytesPerSec: u32,
    pub nBlockAlign: u16,
    pub wBitsPerSample: u16,
    pub cbSize: u16,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct WAVEFORMATEXTENSIBLE_PACKED {
    pub Format: WAVEFORMATEX_PACKED,
    pub wValidBitsPerSample: u16,
    pub dwChannelMask: u32,
    pub SubFormat: GUID,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct MEMORYSTATUSEX {
    pub dwLength: DWORD,
    pub dwMemoryLoad: DWORD,
    pub ullTotalPhys: u64,
    pub ullAvailPhys: u64,
    pub ullTotalPageFile: u64,
    pub ullAvailPageFile: u64,
    pub ullTotalVirtual: u64,
    pub ullAvailVirtual: u64,
    pub ullAvailExtendedVirtual: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PROPERTYKEY {
    pub fmtid: GUID,
    pub pid: DWORD,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PROPVARIANT {
    pub vt: u16,
    pub wReserved1: u16,
    pub wReserved2: u16,
    pub wReserved3: u16,
    pub val1: usize,
    pub val2: usize,
}

pub const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID {
        data1: 0xA45C_254E,
        data2: 0xDF1C,
        data3: 0x4EFD,
        data4: [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0],
    },
    pid: 14,
};

#[link(name = "ole32")]
extern "system" {
    pub fn CoInitializeEx(pvReserved: *mut c_void, dwCoInit: DWORD) -> i32;
    pub fn CoUninitialize();
    pub fn CoCreateInstance(
        rclsid: *const GUID,
        pUnkOuter: *mut c_void,
        dwClsContext: DWORD,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> i32;
    pub fn CoTaskMemFree(pv: *mut c_void);
    pub fn PropVariantClear(pvar: *mut PROPVARIANT) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct KEYBDINPUT {
    pub wVk: u16,
    pub wScan: u16,
    pub dwFlags: DWORD,
    pub time: DWORD,
    pub dwExtraInfo: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union INPUT_UNION {
    pub ki: KEYBDINPUT,
    pub _pad: [u64; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct INPUT {
    pub r#type: DWORD,
    pub u: INPUT_UNION,
}

#[link(name = "kernel32")]
extern "system" {
    pub fn GetModuleHandleW(lpModuleName: *const u16) -> HMODULE;
    pub fn GetModuleFileNameW(hModule: HMODULE, lpFilename: *mut u16, nSize: DWORD) -> DWORD;
    pub fn LoadLibraryW(lpLibFileName: *const u16) -> HMODULE;
    pub fn FreeLibrary(hLibModule: HMODULE) -> BOOL;
    pub fn SetDllDirectoryW(lpPathName: *const u16) -> BOOL;
    pub fn GetProcAddress(hModule: HMODULE, lpProcName: *const u8) -> *const c_void;
    pub fn CreateMutexW(lpMutexAttributes: *mut c_void, bInitialOwner: BOOL, lpName: *const u16) -> HANDLE;
    pub fn GetLastError() -> DWORD;
    pub fn CreateEventW(lpEventAttributes: *mut c_void, bManualReset: BOOL, bInitialState: BOOL, lpName: *const u16) -> HANDLE;
    pub fn SetEvent(hEvent: HANDLE) -> BOOL;
    pub fn CloseHandle(hObject: HANDLE) -> BOOL;
    pub fn WaitForSingleObject(hHandle: HANDLE, dwMilliseconds: DWORD) -> DWORD;
    pub fn WaitForMultipleObjects(nCount: DWORD, lpHandles: *const HANDLE, bWaitAll: BOOL, dwMilliseconds: DWORD) -> DWORD;
    pub fn GlobalAlloc(uFlags: UINT, dwBytes: usize) -> HANDLE;
    pub fn GlobalLock(hMem: HANDLE) -> *mut c_void;
    pub fn GlobalUnlock(hMem: HANDLE) -> BOOL;
    pub fn GlobalFree(hMem: HANDLE) -> HANDLE;
    pub fn Sleep(dwMilliseconds: DWORD);
    pub fn GetCurrentProcess() -> HANDLE;
    pub fn K32GetProcessMemoryInfo(
        Process: HANDLE,
        ppsmemCounters: *mut PROCESS_MEMORY_COUNTERS,
        cb: DWORD,
    ) -> BOOL;
    pub fn GetLogicalProcessorInformationEx(
        RelationshipType: i32,
        Buffer: *mut u8,
        ReturnedLength: *mut DWORD,
    ) -> BOOL;
    pub fn AttachConsole(dwProcessId: DWORD) -> BOOL;
    pub fn GetStdHandle(nStdHandle: DWORD) -> HANDLE;
    pub fn SetStdHandle(nStdHandle: DWORD, hHandle: HANDLE) -> BOOL;
    pub fn CreateFileW(
        lpFileName: *const u16,
        dwDesiredAccess: DWORD,
        dwShareMode: DWORD,
        lpSecurityAttributes: *mut c_void,
        dwCreationDisposition: DWORD,
        dwFlagsAndAttributes: DWORD,
        hTemplateFile: HANDLE,
    ) -> HANDLE;
    pub fn WriteFile(
        hFile: HANDLE,
        lpBuffer: *const u8,
        nNumberOfBytesToWrite: DWORD,
        lpNumberOfBytesWritten: *mut DWORD,
        lpOverlapped: *mut c_void,
    ) -> BOOL;
    pub fn GlobalMemoryStatusEx(lpBuffer: *mut MEMORYSTATUSEX) -> BOOL;
    pub fn MoveFileExW(
        lpExistingFileName: *const u16,
        lpNewFileName: *const u16,
        dwFlags: DWORD,
    ) -> BOOL;
}

#[link(name = "user32")]
extern "system" {
    pub fn SetProcessDpiAwarenessContext(value: isize) -> BOOL;
    pub fn GetDpiForWindow(hwnd: HWND) -> UINT;
    pub fn RegisterClassExW(lpWndClass: *const WNDCLASSEXW) -> u16;
    pub fn CreateWindowExW(
        dwExStyle: DWORD,
        lpClassName: *const u16,
        lpWindowName: *const u16,
        dwStyle: DWORD,
        X: i32,
        Y: i32,
        nWidth: i32,
        nHeight: i32,
        hWndParent: HWND,
        hMenu: HMENU,
        hInstance: HINSTANCE,
        lpParam: *mut c_void,
    ) -> HWND;
    pub fn FindWindowW(lpClassName: *const u16, lpWindowName: *const u16) -> HWND;
    pub fn DefWindowProcW(hWnd: HWND, Msg: UINT, wParam: WPARAM, lParam: LPARAM) -> LRESULT;
    pub fn DestroyWindow(hWnd: HWND) -> BOOL;
    pub fn IsWindow(hWnd: HWND) -> BOOL;
    pub fn ShowWindow(hWnd: HWND, nCmdShow: i32) -> BOOL;
    pub fn SetWindowPos(hWnd: HWND, hWndInsertAfter: HWND, X: i32, Y: i32, cx: i32, cy: i32, uFlags: UINT) -> BOOL;
    pub fn InvalidateRect(hWnd: HWND, lpRect: *const RECT, bErase: BOOL) -> BOOL;
    pub fn BeginPaint(hWnd: HWND, lpPaint: *mut PAINTSTRUCT) -> HDC;
    pub fn EndPaint(hWnd: HWND, lpPaint: *const PAINTSTRUCT) -> BOOL;
    pub fn GetMessageW(lpMsg: *mut MSG, hWnd: HWND, wMsgFilterMin: UINT, wMsgFilterMax: UINT) -> BOOL;
    pub fn TranslateMessage(lpMsg: *const MSG) -> BOOL;
    pub fn DispatchMessageW(lpMsg: *const MSG) -> LRESULT;
    pub fn PostMessageW(hWnd: HWND, Msg: UINT, wParam: WPARAM, lParam: LPARAM) -> BOOL;
    pub fn PostQuitMessage(nExitCode: i32);
    pub fn SetTimer(hWnd: HWND, nIDEvent: usize, uElapse: UINT, lpTimerFunc: *const c_void) -> usize;
    pub fn KillTimer(hWnd: HWND, uIDEvent: usize) -> BOOL;
    pub fn SystemParametersInfoW(uiAction: UINT, uiParam: UINT, pvParam: *mut c_void, fWinIni: UINT) -> BOOL;
    pub fn SetWindowsHookExW(idHook: i32, lpfn: unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT, hmod: HINSTANCE, dwThreadId: DWORD) -> HHOOK;
    pub fn CallNextHookEx(hhk: HHOOK, nCode: i32, wParam: WPARAM, lParam: LPARAM) -> LRESULT;
    pub fn UnhookWindowsHookEx(hhk: HHOOK) -> BOOL;
    pub fn CreatePopupMenu() -> HMENU;
    pub fn AppendMenuW(hMenu: HMENU, uFlags: UINT, uIDNewItem: usize, lpNewItem: *const u16) -> BOOL;
    pub fn TrackPopupMenu(hMenu: HMENU, uFlags: UINT, x: i32, y: i32, nReserved: i32, hWnd: HWND, prcRect: *const RECT) -> BOOL;
    pub fn DestroyMenu(hMenu: HMENU) -> BOOL;
    pub fn SetForegroundWindow(hWnd: HWND) -> BOOL;
    pub fn GetCursorPos(lpPoint: *mut POINT) -> BOOL;
    pub fn CreateIconIndirect(piconinfo: *const ICONINFO) -> HICON;
    pub fn DestroyIcon(hIcon: HICON) -> BOOL;
    pub fn OpenClipboard(hWndNewOwner: HWND) -> BOOL;
    pub fn CloseClipboard() -> BOOL;
    pub fn EmptyClipboard() -> BOOL;
    pub fn GetClipboardData(uFormat: UINT) -> HANDLE;
    pub fn SetClipboardData(uFormat: UINT, hMem: HANDLE) -> HANDLE;
    pub fn SendInput(cInputs: UINT, pInputs: *const INPUT, cbSize: i32) -> UINT;
    pub fn GetForegroundWindow() -> HWND;
    pub fn GetWindowThreadProcessId(hWnd: HWND, lpdwProcessId: *mut DWORD) -> DWORD;
    pub fn GetGUIThreadInfo(idThread: DWORD, pgui: *mut GUITHREADINFO) -> BOOL;
    pub fn GetWindowLongW(hWnd: HWND, nIndex: i32) -> i32;
    pub fn GetAsyncKeyState(vKey: i32) -> i16;
    pub fn GetSystemMetrics(nIndex: i32) -> i32;
    pub fn EnumDisplayDevicesW(
        lpDevice: *const u16,
        iDevNum: DWORD,
        lpDisplayDevice: *mut DISPLAY_DEVICEW,
        dwFlags: DWORD,
    ) -> BOOL;
    pub fn FillRect(hDC: HDC, lprc: *const RECT, hbr: isize) -> i32;
    pub fn GetDC(hWnd: HWND) -> HDC;
    pub fn ReleaseDC(hWnd: HWND, hDC: HDC) -> i32;
    pub fn LoadCursorW(hInstance: HINSTANCE, lpCursorName: *const u16) -> isize;
    pub fn GetClientRect(hWnd: HWND, lpRect: *mut RECT) -> BOOL;
    pub fn SetWindowTextW(hWnd: HWND, lpString: *const u16) -> BOOL;
    pub fn GetWindowTextW(hWnd: HWND, lpString: *mut u16, nMaxCount: i32) -> i32;
    pub fn GetWindowTextLengthW(hWnd: HWND) -> i32;
    pub fn SendMessageW(hWnd: HWND, Msg: UINT, wParam: WPARAM, lParam: LPARAM) -> LRESULT;
    pub fn SetFocus(hWnd: HWND) -> HWND;
    pub fn EnableWindow(hWnd: HWND, bEnable: BOOL) -> BOOL;
    pub fn MessageBoxW(hWnd: HWND, lpText: *const u16, lpCaption: *const u16, uType: UINT) -> i32;
    pub fn DrawTextW(hdc: HDC, lpchText: *const u16, cchText: i32, lprc: *mut RECT, format: UINT) -> i32;
    pub fn FrameRect(hDC: HDC, lprc: *const RECT, hbr: isize) -> i32;
    pub fn ScreenToClient(hWnd: HWND, lpPoint: *mut POINT) -> BOOL;
    pub fn ClientToScreen(hWnd: HWND, lpPoint: *mut POINT) -> BOOL;
    pub fn LoadImageW(
        hInst: HINSTANCE,
        name: *const u16,
        r#type: UINT,
        cx: i32,
        cy: i32,
        fuLoad: UINT,
    ) -> HANDLE;
    pub fn SetCapture(hWnd: HWND) -> HWND;
    pub fn ReleaseCapture() -> BOOL;
    pub fn UpdateLayeredWindow(
        hWnd: HWND,
        hdcDst: HDC,
        pptDst: *const POINT,
        psize: *const SIZE,
        hdcSrc: HDC,
        pptSrc: *const POINT,
        crKey: DWORD,
        pblend: *const BLENDFUNCTION,
        dwFlags: DWORD,
    ) -> BOOL;
}

#[link(name = "gdi32")]
extern "system" {
    pub fn CreateCompatibleDC(hdc: HDC) -> HDC;
    pub fn DeleteDC(hdc: HDC) -> BOOL;
    pub fn SelectObject(hdc: HDC, h: isize) -> isize;
    pub fn DeleteObject(ho: isize) -> BOOL;
    pub fn CreateDIBSection(hdc: HDC, pbmi: *const BITMAPINFO, usage: UINT, ppvBits: *mut *mut c_void, hSection: HANDLE, offset: DWORD) -> HBITMAP;
    pub fn CreateBitmap(nWidth: i32, nHeight: i32, nPlanes: UINT, nBitCount: UINT, lpBits: *const c_void) -> HBITMAP;
    pub fn BitBlt(hdc: HDC, x: i32, y: i32, cx: i32, cy: i32, hdcSrc: HDC, x1: i32, y1: i32, rop: DWORD) -> BOOL;
    pub fn StretchBlt(
        hdcDest: HDC,
        xDest: i32,
        yDest: i32,
        wDest: i32,
        hDest: i32,
        hdcSrc: HDC,
        xSrc: i32,
        ySrc: i32,
        wSrc: i32,
        hSrc: i32,
        rop: DWORD,
    ) -> BOOL;
    pub fn SetStretchBltMode(hdc: HDC, mode: i32) -> i32;
    pub fn GetStockObject(i: i32) -> isize;
    pub fn CreateFontW(
        cHeight: i32,
        cWidth: i32,
        cEscapement: i32,
        cOrientation: i32,
        cWeight: i32,
        bItalic: DWORD,
        bUnderline: DWORD,
        bStrikeOut: DWORD,
        iCharSet: DWORD,
        iOutPrecision: DWORD,
        iClipPrecision: DWORD,
        iQuality: DWORD,
        iPitchAndFamily: DWORD,
        pszFaceName: *const u16,
    ) -> isize;
    pub fn CreateSolidBrush(color: DWORD) -> isize;
    pub fn CreatePen(iStyle: i32, cWidth: i32, color: DWORD) -> isize;
    pub fn SetTextColor(hdc: HDC, color: DWORD) -> DWORD;
    pub fn SetBkMode(hdc: HDC, mode: i32) -> i32;
    pub fn SetBkColor(hdc: HDC, color: DWORD) -> DWORD;
    pub fn RoundRect(hdc: HDC, left: i32, top: i32, right: i32, bottom: i32, width: i32, height: i32) -> BOOL;
    pub fn Ellipse(hdc: HDC, left: i32, top: i32, right: i32, bottom: i32) -> BOOL;
    pub fn Rectangle(hdc: HDC, left: i32, top: i32, right: i32, bottom: i32) -> BOOL;
    pub fn MoveToEx(hdc: HDC, x: i32, y: i32, lppt: *mut POINT) -> BOOL;
    pub fn LineTo(hdc: HDC, x: i32, y: i32) -> BOOL;
    pub fn CreatePatternBrush(hbm: HBITMAP) -> isize;
    pub fn AddFontMemResourceEx(
        pFileView: *mut c_void,
        cjSize: DWORD,
        pvResrved: *mut c_void,
        pNumFonts: *mut DWORD,
    ) -> HANDLE;
    pub fn RemoveFontMemResourceEx(h: HANDLE) -> BOOL;
    pub fn GetTextExtentPoint32W(
        hdc: HDC,
        lpString: *const u16,
        c: i32,
        lpsize: *mut SIZE,
    ) -> BOOL;
}

#[link(name = "shell32")]
extern "system" {
    pub fn Shell_NotifyIconW(dwMessage: DWORD, lpData: *const NOTIFYICONDATAW) -> BOOL;
    pub fn ShellExecuteW(
        hwnd: HWND,
        lpOperation: *const u16,
        lpFile: *const u16,
        lpParameters: *const u16,
        lpDirectory: *const u16,
        nShowCmd: i32,
    ) -> isize;
}

#[repr(C)]
pub struct CREDENTIALW {
    pub Flags: DWORD,
    pub Type: DWORD,
    pub TargetName: *mut u16,
    pub Comment: *mut u16,
    pub LastWritten: [u32; 2],
    pub CredentialBlobSize: DWORD,
    pub CredentialBlob: *mut u8,
    pub Persist: DWORD,
    pub AttributeCount: DWORD,
    pub Attributes: *mut c_void,
    pub TargetAlias: *mut u16,
    pub UserName: *mut u16,
}

pub const CRED_TYPE_GENERIC: DWORD = 1;
pub const CRED_PERSIST_LOCAL_MACHINE: DWORD = 2;

pub const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: DWORD = 0;
pub const WINHTTP_FLAG_SECURE: DWORD = 0x0080_0000;
pub const WINHTTP_QUERY_CONTENT_LENGTH: DWORD = 5;
pub const WINHTTP_QUERY_STATUS_CODE: DWORD = 19;
pub const WINHTTP_QUERY_FLAG_NUMBER: DWORD = 0x2000_0000;
pub const WINHTTP_ADDREQ_FLAG_ADD: DWORD = 0x2000_0000;
pub const WINHTTP_ADDREQ_FLAG_REPLACE: DWORD = 0x8000_0000;

#[link(name = "winhttp")]
extern "system" {
    pub fn WinHttpOpen(
        pszAgentW: *const u16,
        dwAccessType: DWORD,
        pszProxyW: *const u16,
        pszProxyBypassW: *const u16,
        dwFlags: DWORD,
    ) -> *mut c_void;
    pub fn WinHttpConnect(
        hSession: *mut c_void,
        pswzServerName: *const u16,
        nServerPort: u16,
        dwReserved: DWORD,
    ) -> *mut c_void;
    pub fn WinHttpOpenRequest(
        hConnect: *mut c_void,
        pwszVerb: *const u16,
        pwszObjectName: *const u16,
        pwszVersion: *const u16,
        pwszReferrer: *const u16,
        ppwszAcceptTypes: *const *const u16,
        dwFlags: DWORD,
    ) -> *mut c_void;
    pub fn WinHttpAddRequestHeaders(
        hRequest: *mut c_void,
        lpszHeaders: *const u16,
        dwHeadersLength: DWORD,
        dwModifiers: DWORD,
    ) -> BOOL;
    pub fn WinHttpSetTimeouts(
        hInternet: *mut c_void,
        nResolveTimeout: i32,
        nConnectTimeout: i32,
        nSendTimeout: i32,
        nReceiveTimeout: i32,
    ) -> BOOL;
    pub fn WinHttpSendRequest(
        hRequest: *mut c_void,
        lpszHeaders: *const u16,
        dwHeadersLength: DWORD,
        lpOptional: *mut c_void,
        dwOptionalLength: DWORD,
        dwTotalLength: DWORD,
        dwContext: usize,
    ) -> BOOL;
    pub fn WinHttpReceiveResponse(hRequest: *mut c_void, lpReserved: *mut c_void) -> BOOL;
    pub fn WinHttpQueryHeaders(
        hRequest: *mut c_void,
        dwInfoLevel: DWORD,
        pwszName: *const u16,
        lpBuffer: *mut c_void,
        lpdwBufferLength: *mut DWORD,
        lpdwIndex: *mut DWORD,
    ) -> BOOL;
    pub fn WinHttpReadData(
        hRequest: *mut c_void,
        lpBuffer: *mut c_void,
        dwNumberOfBytesToRead: DWORD,
        lpdwNumberOfBytesRead: *mut DWORD,
    ) -> BOOL;
    pub fn WinHttpCloseHandle(hInternet: *mut c_void) -> BOOL;
}

#[link(name = "bcrypt")]
extern "system" {
    pub fn BCryptOpenAlgorithmProvider(
        phAlgorithm: *mut *mut c_void,
        pszAlgId: *const u16,
        pszImplementation: *const u16,
        dwFlags: DWORD,
    ) -> i32;
    pub fn BCryptCloseAlgorithmProvider(hAlgorithm: *mut c_void, dwFlags: DWORD) -> i32;
    pub fn BCryptCreateHash(
        hAlgorithm: *mut c_void,
        phHash: *mut *mut c_void,
        pbHashObject: *mut u8,
        cbHashObject: DWORD,
        pbSecret: *mut u8,
        cbSecret: DWORD,
        dwFlags: DWORD,
    ) -> i32;
    pub fn BCryptHashData(
        hHash: *mut c_void,
        pbInput: *mut u8,
        cbInput: DWORD,
        dwFlags: DWORD,
    ) -> i32;
    pub fn BCryptFinishHash(
        hHash: *mut c_void,
        pbOutput: *mut u8,
        cbOutput: DWORD,
        dwFlags: DWORD,
    ) -> i32;
    pub fn BCryptDestroyHash(hHash: *mut c_void) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    pub fn CredWriteW(Credential: *const CREDENTIALW, Flags: DWORD) -> BOOL;
    pub fn CredReadW(
        TargetName: *const u16,
        Type: DWORD,
        Flags: DWORD,
        Credential: *mut *mut CREDENTIALW,
    ) -> BOOL;
    pub fn CredDeleteW(TargetName: *const u16, Type: DWORD, Flags: DWORD) -> BOOL;
    pub fn CredFree(Buffer: *mut c_void);
    pub fn RegOpenKeyExW(
        hKey: isize,
        lpSubKey: *const u16,
        ulOptions: DWORD,
        samDesired: DWORD,
        phkResult: *mut isize,
    ) -> i32;
    pub fn RegSetValueExW(
        hKey: isize,
        lpValueName: *const u16,
        Reserved: DWORD,
        dwType: DWORD,
        lpData: *const u8,
        cbData: DWORD,
    ) -> i32;
    pub fn RegDeleteValueW(hKey: isize, lpValueName: *const u16) -> i32;
    pub fn RegQueryValueExW(
        hKey: isize,
        lpValueName: *const u16,
        lpReserved: *mut DWORD,
        lpType: *mut DWORD,
        lpData: *mut u8,
        lpcbData: *mut DWORD,
    ) -> i32;
    pub fn RegCloseKey(hKey: isize) -> i32;
}

#[link(name = "dwmapi")]
extern "system" {
    pub fn DwmExtendFrameIntoClientArea(hWnd: HWND, pMarInset: *const MARGINS) -> i32;
    pub fn DwmSetWindowAttribute(hwnd: HWND, dwAttribute: DWORD, pvAttribute: *const c_void, cbAttribute: DWORD) -> i32;
}

#[link(name = "gdiplus")]
extern "system" {
    pub fn GdiplusStartup(token: *mut usize, input: *const GdiplusStartupInput, output: *mut c_void) -> i32;
    pub fn GdiplusShutdown(token: usize);
    pub fn GdipCreateBitmapFromScan0(width: i32, height: i32, stride: i32, format: i32, scan0: *mut u8, bitmap: *mut *mut c_void) -> i32;
    pub fn GdipDisposeImage(image: *mut c_void) -> i32;
    pub fn GdipGetImageGraphicsContext(image: *mut c_void, graphics: *mut *mut c_void) -> i32;
    pub fn GdipDeleteGraphics(graphics: *mut c_void) -> i32;
    pub fn GdipSetSmoothingMode(graphics: *mut c_void, smoothingMode: i32) -> i32;
    pub fn GdipSetTextRenderingHint(graphics: *mut c_void, mode: i32) -> i32;
    pub fn GdipGraphicsClear(graphics: *mut c_void, color: u32) -> i32;
    pub fn GdipCreateSolidFill(color: u32, brush: *mut *mut c_void) -> i32;
    pub fn GdipDeleteBrush(brush: *mut c_void) -> i32;
    pub fn GdipCreatePen1(color: u32, width: f32, unit: i32, pen: *mut *mut c_void) -> i32;
    pub fn GdipDeletePen(pen: *mut c_void) -> i32;
    pub fn GdipDrawLine(graphics: *mut c_void, pen: *mut c_void, x1: f32, y1: f32, x2: f32, y2: f32) -> i32;
    pub fn GdipFillEllipse(graphics: *mut c_void, brush: *mut c_void, x: f32, y: f32, width: f32, height: f32) -> i32;
    pub fn GdipCreatePath(brushMode: i32, path: *mut *mut c_void) -> i32;
    pub fn GdipDeletePath(path: *mut c_void) -> i32;
    pub fn GdipAddPathArc(path: *mut c_void, x: f32, y: f32, width: f32, height: f32, startAngle: f32, sweepAngle: f32) -> i32;
    pub fn GdipClosePathFigure(path: *mut c_void) -> i32;
    pub fn GdipFillPath(graphics: *mut c_void, brush: *mut c_void, path: *mut c_void) -> i32;
    pub fn GdipDrawPath(graphics: *mut c_void, pen: *mut c_void, path: *mut c_void) -> i32;
    pub fn GdipCreateFontFamilyFromName(name: *const u16, fontCollection: *mut c_void, fontFamily: *mut *mut c_void) -> i32;
    pub fn GdipDeleteFontFamily(fontFamily: *mut c_void) -> i32;
    pub fn GdipCreateFont(fontFamily: *const c_void, emSize: f32, style: i32, unit: i32, font: *mut *mut c_void) -> i32;
    pub fn GdipDeleteFont(font: *mut c_void) -> i32;
    pub fn GdipCreateStringFormat(formatAttributes: i32, language: u16, format: *mut *mut c_void) -> i32;
    pub fn GdipDeleteStringFormat(format: *mut c_void) -> i32;
    pub fn GdipSetStringFormatAlign(format: *mut c_void, align: i32) -> i32;
    pub fn GdipSetStringFormatLineAlign(format: *mut c_void, align: i32) -> i32;
    pub fn GdipSetStringFormatTrimming(format: *mut c_void, trimming: i32) -> i32;
    pub fn GdipSetStringFormatFlags(format: *mut c_void, flags: i32) -> i32;
    pub fn GdipDrawString(
        graphics: *mut c_void,
        string: *const u16,
        length: i32,
        font: *const c_void,
        layoutRect: *const RectF,
        stringFormat: *const c_void,
        brush: *const c_void,
    ) -> i32;
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Returns physical CPU core count via GetLogicalProcessorInformationEx(RelationProcessorCore).
pub fn physical_core_count() -> usize {
    unsafe {
        let mut len: DWORD = 0;
        let _ = GetLogicalProcessorInformationEx(0, null_mut(), &mut len);
        if len >= 8 {
            let mut buf = vec![0u8; len as usize];
            if GetLogicalProcessorInformationEx(0, buf.as_mut_ptr(), &mut len) != 0 {
                let valid = (len as usize).min(buf.len());
                let mut offset = 0usize;
                let mut cores = 0usize;
                while offset + 8 <= valid {
                    let rel = i32::from_le_bytes([
                        buf[offset],
                        buf[offset + 1],
                        buf[offset + 2],
                        buf[offset + 3],
                    ]);
                    let rec_size = u32::from_le_bytes([
                        buf[offset + 4],
                        buf[offset + 5],
                        buf[offset + 6],
                        buf[offset + 7],
                    ]) as usize;
                    if rec_size < 8 || offset + rec_size > valid {
                        break;
                    }
                    if rel == 0 {
                        cores += 1;
                    }
                    offset += rec_size;
                }
                if cores > 0 {
                    return cores;
                }
            }
        }
    }
    let logical = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    (logical / 2).max(1)
}

#[derive(Default, Clone, Copy, Debug)]
pub struct ProcessMemStats {
    pub working_set_bytes: u64,
    pub peak_working_set_bytes: u64,
    pub commit_bytes: u64,
    pub peak_commit_bytes: u64,
}

/// Returns current & peak WorkingSet and Commit Charge (PagefileUsage) via Win32 K32GetProcessMemoryInfo.
pub fn process_mem_stats() -> ProcessMemStats {
    unsafe {
        let mut pmc = PROCESS_MEMORY_COUNTERS::default();
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
            ProcessMemStats {
                working_set_bytes: pmc.WorkingSetSize as u64,
                peak_working_set_bytes: pmc.PeakWorkingSetSize as u64,
                commit_bytes: pmc.PagefileUsage as u64,
                peak_commit_bytes: pmc.PeakPagefileUsage as u64,
            }
        } else {
            ProcessMemStats::default()
        }
    }
}

/// Returns (total_phys_bytes, avail_phys_bytes, memory_load_pct) via Win32 GlobalMemoryStatusEx.
pub fn system_memory_status() -> (u64, u64, u32) {
    unsafe {
        let mut ms = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if GlobalMemoryStatusEx(&mut ms) != 0 {
            (ms.ullTotalPhys, ms.ullAvailPhys, ms.dwMemoryLoad)
        } else {
            (0, 0, 0)
        }
    }
}

/// Returns total physical system RAM in MB via Win32 GlobalMemoryStatusEx.
pub fn total_physical_ram_mb() -> u64 {
    let (total, _, _) = system_memory_status();
    if total > 0 {
        total / (1024 * 1024)
    } else {
        8192
    }
}

pub fn enable_dark_titlebar_and_rounding(hwnd: HWND, border_bgr: u32) {
    unsafe {
        let dark: BOOL = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const BOOL as *const c_void,
            std::mem::size_of::<BOOL>() as u32,
        );
        let corner_pref = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner_pref as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border_bgr as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );
    }
}

/// Returns the current process peak working set size in bytes via Win32 K32GetProcessMemoryInfo.
pub fn peak_working_set_bytes() -> u64 {
    process_mem_stats().peak_working_set_bytes
}

/// CLI stdout writer that works in GUI-subsystem builds (both redirected pipes and parent console).
pub struct CliStdout {
    handle: HANDLE,
    owns_handle: bool,
}

impl CliStdout {
    pub fn open() -> Self {
        unsafe {
            let existing = GetStdHandle(STD_OUTPUT_HANDLE);
            if existing != 0 && existing != INVALID_HANDLE_VAL {
                return Self {
                    handle: existing,
                    owns_handle: false,
                };
            }
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
            let conout = wide("CONOUT$");
            let h = CreateFileW(
                conout.as_ptr(),
                GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null_mut(),
                OPEN_EXISTING,
                0,
                0,
            );
            if h != 0 && h != INVALID_HANDLE_VAL {
                let _ = SetStdHandle(STD_OUTPUT_HANDLE, h);
                let _ = SetStdHandle(STD_ERROR_HANDLE, h);
                return Self {
                    handle: h,
                    owns_handle: true,
                };
            }
            Self {
                handle: 0,
                owns_handle: false,
            }
        }
    }

    pub fn write_line(&self, line: &str) {
        let mut msg = String::with_capacity(line.len() + 2);
        msg.push_str(line);
        msg.push('\n');
        if self.handle != 0 && self.handle != INVALID_HANDLE_VAL {
            let bytes = msg.as_bytes();
            let mut offset = 0usize;
            while offset < bytes.len() {
                let mut written: DWORD = 0;
                let ok = unsafe {
                    WriteFile(
                        self.handle,
                        bytes[offset..].as_ptr(),
                        (bytes.len() - offset) as DWORD,
                        &mut written,
                        null_mut(),
                    )
                };
                if ok == 0 || written == 0 {
                    break;
                }
                offset += written as usize;
            }
        } else {
            println!("{line}");
        }
    }
}

impl Drop for CliStdout {
    fn drop(&mut self) {
        if self.owns_handle && self.handle != 0 && self.handle != INVALID_HANDLE_VAL {
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }
}

pub fn virtual_screen_rect() -> RECT {
    unsafe {
        let left = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let top = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let width = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1);
        let height = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1);
        RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }
}

unsafe fn set_window_acrylic(hwnd: HWND, gradient_color: u32) {
    let margins = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

    let user32_name = wide("user32.dll");
    let h_user32 = GetModuleHandleW(user32_name.as_ptr());
    if h_user32 != 0 {
        let proc = GetProcAddress(h_user32, b"SetWindowCompositionAttribute\0".as_ptr());
        if !proc.is_null() {
            type SetWcaFn = unsafe extern "system" fn(HWND, *mut WINDOWCOMPOSITIONATTRIBDATA) -> BOOL;
            let set_wca: SetWcaFn = std::mem::transmute(proc);
            let mut policy = ACCENT_POLICY {
                AccentState: 4, // ACCENT_ENABLE_ACRYLICBLURBEHIND
                AccentFlags: 2,
                GradientColor: gradient_color,
                AnimationId: 0,
            };
            let mut data = WINDOWCOMPOSITIONATTRIBDATA {
                Attrib: 19, // WCA_ACCENT_POLICY
                pvData: &mut policy as *mut ACCENT_POLICY as *mut c_void,
                cbData: std::mem::size_of::<ACCENT_POLICY>(),
            };
            let _ = set_wca(hwnd, &mut data);
        }
    }
}

pub fn enable_acrylic_and_rounding(hwnd: HWND, border_bgr: u32) {
    unsafe {
        let corner_pref = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner_pref as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );

        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border_bgr as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );

        // ~72% dark obsidian tint (#0B0B0D in AABBGGRR)
        set_window_acrylic(hwnd, 0xB8_0D_0B_0B);
    }
}

pub fn set_dwm_border_color(hwnd: HWND, border_bgr: u32) {
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &border_bgr as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );
    }
}

/// Generates a crisp 16x16 native ARGB tray icon (obsidian badge + Signal Orange dot).
pub fn create_tray_icon() -> HICON {
    create_crabb_icon(16)
}

/// Generates a crisp native ARGB icon at the requested pixel size (e.g. 16 or 32).
pub fn create_crabb_icon(size: i32) -> HICON {
    unsafe {
        let size = size.max(16);
        let mut pixels = vec![0u32; (size * size) as usize];
        let half = (size as f32 - 1.0) * 0.5;
        let scale = size as f32 / 16.0;
        let r_core = 3.1 * scale;
        let r_ring = 6.8 * scale;
        let r_rim = 7.6 * scale;
        for y in 0..size {
            for x in 0..size {
                let dx = x as f32 - half;
                let dy = y as f32 - half;
                let dist = (dx * dx + dy * dy).sqrt();
                let idx = (y * size + x) as usize;
                if dist <= r_core {
                    pixels[idx] = 0xFF_FF_4D_00; // Signal Orange core
                } else if dist <= r_ring {
                    pixels[idx] = 0xFF_16_16_1A; // Dark obsidian ring
                } else if dist <= r_rim {
                    pixels[idx] = 0x88_FF_4D_00; // Subtle orange rim
                }
            }
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [0],
        };

        let mut bits_ptr: *mut c_void = null_mut();
        let hbm_color = CreateDIBSection(0, &bmi, DIB_RGB_COLORS, &mut bits_ptr, 0, 0);
        if hbm_color != 0 && !bits_ptr.is_null() {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits_ptr as *mut u32, pixels.len());
        }
        let mask_bytes = vec![0u8; (size * size / 8) as usize];
        let hbm_mask = CreateBitmap(size, size, 1, 1, mask_bytes.as_ptr() as *const c_void);

        let info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let icon = CreateIconIndirect(&info);
        if hbm_color != 0 {
            DeleteObject(hbm_color);
        }
        if hbm_mask != 0 {
            DeleteObject(hbm_mask);
        }
        if icon == 0 {
            // Fallback empty icon handle if creation failed
            let _ = null::<u16>();
        }
        icon
    }
}
