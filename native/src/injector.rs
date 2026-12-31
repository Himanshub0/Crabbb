use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::thread;

use crate::win32::{
    CloseClipboard, CoCreateInstance, CoInitializeEx, CoUninitialize, EmptyClipboard,
    GetAsyncKeyState, GetClipboardData, GetForegroundWindow, GetGUIThreadInfo, GetWindowLongW,
    GlobalAlloc, GlobalFree, GlobalLock, GlobalUnlock, OpenClipboard, SendInput, SetClipboardData,
    Sleep, CF_UNICODETEXT, CLSID_CUI_AUTOMATION, CLSCTX_ALL, COINIT_MULTITHREADED, ES_PASSWORD,
    GMEM_MOVEABLE, GUITHREADINFO, GWL_STYLE, HWND, IID_IUI_AUTOMATION, INPUT, INPUT_KEYBOARD,
    INPUT_UNION, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VK_C, VK_CONTROL, VK_MENU,
    VK_SHIFT, VK_V,
};

pub enum InjectOutcome {
    Injected,
    BlockedPassword,
    FocusChanged,
}

pub fn capture_foreground_window() -> HWND {
    unsafe { GetForegroundWindow() }
}

/// Checks Win32 ES_PASSWORD and UI Automation CurrentIsPassword on the focused control.
pub fn is_focused_password_field() -> bool {
    unsafe {
        let mut gti = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(0, &mut gti) != 0 && gti.hwndFocus != 0 {
            let style = GetWindowLongW(gti.hwndFocus, GWL_STYLE);
            if (style & ES_PASSWORD) != 0 {
                return true;
            }
        }
        uia_is_focused_password()
    }
}

#[inline]
unsafe fn com_vtbl(obj: *mut c_void) -> *const usize {
    *(obj as *const *const usize)
}

#[inline]
unsafe fn com_release(obj: *mut c_void) {
    if !obj.is_null() {
        type FnRelease = unsafe extern "system" fn(*mut c_void) -> u32;
        let f: FnRelease = std::mem::transmute(*com_vtbl(obj).add(2));
        let _ = f(obj);
    }
}

unsafe fn uia_is_focused_password() -> bool {
    let hr_co = CoInitializeEx(null_mut(), COINIT_MULTITHREADED);
    let need_uninit = hr_co == 0 || hr_co == 1;
    if hr_co < 0 && hr_co != 0x8001_0106u32 as i32 {
        return false;
    }

    let mut uia_ptr: *mut c_void = null_mut();
    let mut elem_ptr: *mut c_void = null_mut();
    let mut is_pw: i32 = 0;

    let hr_ci = CoCreateInstance(
        &CLSID_CUI_AUTOMATION,
        null_mut(),
        CLSCTX_ALL,
        &IID_IUI_AUTOMATION,
        &mut uia_ptr,
    );
    if hr_ci >= 0 && !uia_ptr.is_null() {
        type FnGetFocusedElement =
            unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32;
        let get_focused: FnGetFocusedElement = std::mem::transmute(*com_vtbl(uia_ptr).add(8));
        if get_focused(uia_ptr, &mut elem_ptr) >= 0 && !elem_ptr.is_null() {
            type FnGetIsPassword = unsafe extern "system" fn(*mut c_void, *mut i32) -> i32;
            let get_pw: FnGetIsPassword = std::mem::transmute(*com_vtbl(elem_ptr).add(35));
            let _ = get_pw(elem_ptr, &mut is_pw);
        }
    }

    com_release(elem_ptr);
    com_release(uia_ptr);
    if need_uninit {
        CoUninitialize();
    }
    is_pw != 0
}

fn wait_for_modifiers_released(max_ms: u32) {
    let steps = max_ms / 10;
    for _ in 0..steps {
        unsafe {
            let ctrl = (GetAsyncKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0;
            let alt = (GetAsyncKeyState(VK_MENU as i32) as u16 & 0x8000) != 0;
            let shift = (GetAsyncKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0;
            if !ctrl && !alt && !shift {
                break;
            }
            Sleep(10);
        }
    }
}

/// Stage 6 verified hybrid OS injection:
/// - Aborts on password fields (Win32 + UIA)
/// - Respects Optional Original-Field Lock
/// - Uses clipboard-free SendInput(KEYEVENTF_UNICODE) for short single-line phrases,
///   and atomic Save -> Ctrl+V -> Restore for longer or multi-line text.
#[allow(dead_code)]
pub fn inject_text(
    text: &str,
    expected_hwnd: Option<HWND>,
    lock_focus: bool,
) -> Result<InjectOutcome, String> {
    inject_text_with_opts(text, expected_hwnd, lock_focus, 80, 220)
}

pub fn inject_text_with_opts(
    text: &str,
    expected_hwnd: Option<HWND>,
    lock_focus: bool,
    sendinput_max_chars: usize,
    clipboard_restore_ms: u32,
) -> Result<InjectOutcome, String> {
    if text.is_empty() {
        return Ok(InjectOutcome::Injected);
    }

    if is_focused_password_field() {
        return Ok(InjectOutcome::BlockedPassword);
    }

    if lock_focus {
        if let Some(target) = expected_hwnd {
            let current = unsafe { GetForegroundWindow() };
            if target != 0 && current != 0 && current != target {
                return Ok(InjectOutcome::FocusChanged);
            }
        }
    }

    wait_for_modifiers_released(550);

    let use_unicode_send = sendinput_max_chars > 0
        && text.chars().count() <= sendinput_max_chars
        && !text.contains(['\n', '\r', '\t'])
        && text.chars().all(|c| (c as u32) <= 0xFFFF);

    if use_unicode_send && send_unicode_text(text) {
        return Ok(InjectOutcome::Injected);
    }

    paste_via_clipboard_with_delay(text, clipboard_restore_ms)?;
    Ok(InjectOutcome::Injected)
}

#[allow(dead_code)]
pub fn paste_via_clipboard(text: &str) -> Result<(), String> {
    paste_via_clipboard_with_delay(text, 220)
}

pub fn paste_via_clipboard_with_delay(text: &str, restore_ms: u32) -> Result<(), String> {
    if text.is_empty() {
        return Ok(());
    }
    wait_for_modifiers_released(550);
    let previous = read_clipboard_text();
    write_clipboard_text(text)?;
    send_ctrl_v();

    let delay = restore_ms.clamp(50, 5000);
    thread::spawn(move || unsafe {
        Sleep(delay);
        if let Some(prev) = previous {
            let _ = write_clipboard_text(&prev);
        }
    });

    Ok(())
}

pub fn copy_text(text: &str) -> Result<(), String> {
    write_clipboard_text(text)
}

/// Captures the currently highlighted text in the active window via Ctrl+C without destroying
/// the user's prior clipboard (returns `(selected_text, previous_clipboard)`).
pub fn capture_selection_via_clipboard() -> Option<(String, Option<String>)> {
    wait_for_modifiers_released(550);
    let previous = read_clipboard_text();
    let _ = write_clipboard_text("");
    send_ctrl_key(VK_C);
    unsafe {
        Sleep(70);
    }
    let selected = read_clipboard_text().unwrap_or_default();
    if selected.trim().is_empty() {
        if let Some(prev) = previous {
            let _ = write_clipboard_text(&prev);
        }
        return None;
    }
    Some((selected, previous))
}

pub fn replace_selection_preserving_clipboard(
    text: &str,
    expected_hwnd: HWND,
    previous_clipboard: Option<String>,
    restore_ms: u32,
) -> Result<InjectOutcome, String> {
    if is_focused_password_field() {
        if let Some(prev) = previous_clipboard {
            let _ = write_clipboard_text(&prev);
        }
        return Ok(InjectOutcome::BlockedPassword);
    }
    let current = unsafe { GetForegroundWindow() };
    if expected_hwnd != 0 && current != 0 && current != expected_hwnd {
        if let Some(prev) = previous_clipboard {
            let _ = write_clipboard_text(&prev);
        }
        return Ok(InjectOutcome::FocusChanged);
    }
    wait_for_modifiers_released(550);
    write_clipboard_text(text)?;
    send_ctrl_v();
    let delay = restore_ms.clamp(50, 5000);
    thread::spawn(move || unsafe {
        Sleep(delay);
        if let Some(prev) = previous_clipboard {
            let _ = write_clipboard_text(&prev);
        }
    });
    Ok(InjectOutcome::Injected)
}

fn send_ctrl_key(vk: u16) {
    let key = |vk_code: u16, flags: u32| INPUT {
        r#type: INPUT_KEYBOARD,
        u: INPUT_UNION {
            ki: KEYBDINPUT {
                wVk: vk_code,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [
        key(VK_CONTROL, 0),
        key(vk, 0),
        key(vk, KEYEVENTF_KEYUP),
        key(VK_CONTROL, KEYEVENTF_KEYUP),
    ];
    unsafe {
        let _ = null::<c_void>();
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        );
    }
}

fn send_unicode_text(text: &str) -> bool {
    let mut inputs = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            u: INPUT_UNION {
                ki: KEYBDINPUT {
                    wVk: 0,
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            u: INPUT_UNION {
                ki: KEYBDINPUT {
                    wVk: 0,
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
    }
    if inputs.is_empty() {
        return true;
    }
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    sent as usize == inputs.len()
}

fn read_clipboard_text() -> Option<String> {
    unsafe {
        if OpenClipboard(0) == 0 {
            return None;
        }
        let mut result = None;
        let handle = GetClipboardData(CF_UNICODETEXT);
        if handle != 0 {
            let ptr = GlobalLock(handle) as *const u16;
            if !ptr.is_null() {
                let mut len = 0usize;
                while *ptr.add(len) != 0 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(ptr, len);
                result = Some(String::from_utf16_lossy(slice));
                GlobalUnlock(handle);
            }
        }
        CloseClipboard();
        result
    }
}

fn write_clipboard_text(text: &str) -> Result<(), String> {
    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = utf16.len() * 2;

    unsafe {
        if OpenClipboard(0) == 0 {
            return Err("Clipboard busy".to_string());
        }
        EmptyClipboard();
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        if hmem == 0 {
            CloseClipboard();
            return Err("Clipboard alloc failed".to_string());
        }
        let dst = GlobalLock(hmem) as *mut u16;
        if dst.is_null() {
            GlobalFree(hmem);
            CloseClipboard();
            return Err("Clipboard lock failed".to_string());
        }
        std::ptr::copy_nonoverlapping(utf16.as_ptr(), dst, utf16.len());
        GlobalUnlock(hmem);

        if SetClipboardData(CF_UNICODETEXT, hmem) == 0 {
            GlobalFree(hmem);
            CloseClipboard();
            return Err("Clipboard write failed".to_string());
        }
        CloseClipboard();
    }
    Ok(())
}

fn send_ctrl_v() {
    let key = |vk: u16, flags: u32| INPUT {
        r#type: INPUT_KEYBOARD,
        u: INPUT_UNION {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };

    let inputs = [
        key(VK_CONTROL, 0),
        key(VK_V, 0),
        key(VK_V, KEYEVENTF_KEYUP),
        key(VK_CONTROL, KEYEVENTF_KEYUP),
    ];

    unsafe {
        let _ = null::<c_void>();
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::is_focused_password_field;

    #[test]
    fn uia_password_probe_executes_safely() {
        let _ = is_focused_password_field();
    }
}
