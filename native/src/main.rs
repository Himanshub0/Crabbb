#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod asr;
mod audio;
mod cleanup;
mod config;
mod diag;
mod downloader;
mod history;
mod hud;
mod injector;
mod ort;
mod pipeline;
mod rewrite;
mod settings;
mod speccheck;
mod vad;
mod win32;

use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use asr::{find_sample_wav, AsrWorker};
use audio::MicRecorder;
use config::AppConfig;
use diag::load_wav_any_to_16k_mono;
use hud::{HudPhase, HudRenderer, HudState};
use injector::InjectOutcome;
use pipeline::{DictationMode, TranscriptEvent};
use settings::{
    is_scratchpad_target, open_or_focus_settings, post_download_update_to_settings,
    post_jfk_result_to_settings, post_scratchpad_final_text, post_scratchpad_live_text,
    take_pending_applied_config, SettingsLaunchContext, WM_APP_APPLY_CONFIG, WM_APP_RUN_JFK_TEST,
    WM_APP_UNLOAD_NOW,
};
use win32::*;

const WM_TRAY: u32 = WM_APP + 1;
const WM_HOTKEY_STATE: u32 = WM_APP + 2;
const WM_ASR_RESULT: u32 = WM_APP + 3;
const WM_BLUR_READY: u32 = WM_APP + 4;
pub const WM_DOWNLOAD_UPDATE: u32 = WM_APP + 5;

const HOTKEY_RALT_DOWN: usize = 1;
const HOTKEY_RALT_UP: usize = 2;
const HOTKEY_CANCEL: usize = 3;
const HOTKEY_TOGGLE: usize = 4;
const HOTKEY_PASTE_LAST: usize = 5;
const HOTKEY_SETTINGS: usize = 6;
const HOTKEY_RAW_DOWN: usize = 7;
const HOTKEY_RAW_UP: usize = 8;
const HOTKEY_EDIT_MODE: usize = 9;

const TIMER_FRAME: usize = 1;
const TIMER_PHASE: usize = 2;
const TIMER_FINALIZE_WATCHDOG: usize = 3;
const TIMER_DOUBLE_TAP: usize = 4;

const CMD_TOGGLE_HANDSFREE: usize = 1000;
const CMD_TEST_SAMPLE: usize = 1001;
const CMD_COPY_LAST: usize = 1002;
const CMD_PASTE_LAST: usize = 1003;
const CMD_LOCK_FOCUS: usize = 1004;
const CMD_HIDE: usize = 1005;
const CMD_QUIT: usize = 1006;
const CMD_SETTINGS: usize = 1008;

static HUD_HWND: AtomicIsize = AtomicIsize::new(0);
static BLUR_BITMAP: AtomicIsize = AtomicIsize::new(0);
static BLUR_W: AtomicI32 = AtomicI32::new(0);
static BLUR_H: AtomicI32 = AtomicI32::new(0);
static BLUR_GEN: AtomicU64 = AtomicU64::new(0);
static BLUR_PENDING: Mutex<Option<(u64, isize, i32, i32, RECT)>> = Mutex::new(None);
static RALT_DOWN: AtomicBool = AtomicBool::new(false);
static RAW_DOWN: AtomicBool = AtomicBool::new(false);
static TOGGLE_SPACE_HELD: AtomicBool = AtomicBool::new(false);
static PASTE_V_HELD: AtomicBool = AtomicBool::new(false);
static EDIT_KEY_HELD: AtomicBool = AtomicBool::new(false);
static SETTINGS_KEY_HELD: AtomicBool = AtomicBool::new(false);
static DICTATION_ACTIVE: AtomicBool = AtomicBool::new(false);

static PTT_VK: AtomicU32 = AtomicU32::new(VK_RMENU);
static RAW_PTT_VK: AtomicU32 = AtomicU32::new(VK_RCONTROL);
static TOGGLE_VK: AtomicU32 = AtomicU32::new(VK_SPACE);
static TOGGLE_NEEDS_MODS: AtomicBool = AtomicBool::new(true);
static PASTE_VK: AtomicU32 = AtomicU32::new(VK_V as u32);
static PASTE_NEEDS_MODS: AtomicBool = AtomicBool::new(true);
static EDIT_VK: AtomicU32 = AtomicU32::new(VK_E);
static EDIT_NEEDS_MODS: AtomicBool = AtomicBool::new(true);

fn parse_ptt_vk(name: &str) -> u32 {
    match name.trim().to_ascii_lowercase().as_str() {
        "rightctrl" | "rctrl" => VK_RCONTROL,
        "f9" => VK_F9,
        "none" | "off" | "" => 0,
        _ => VK_RMENU,
    }
}

fn sync_hotkey_bindings(cfg: &AppConfig) {
    let ptt = parse_ptt_vk(&cfg.ptt_key);
    let ptt = if ptt == 0 { VK_RMENU } else { ptt };
    PTT_VK.store(ptt, Ordering::Release);

    let raw_ptt = parse_ptt_vk(&cfg.raw_ptt_key);
    RAW_PTT_VK.store(if raw_ptt == ptt { 0 } else { raw_ptt }, Ordering::Release);

    if cfg.toggle_key.eq_ignore_ascii_case("F8") {
        TOGGLE_VK.store(VK_F8, Ordering::Release);
        TOGGLE_NEEDS_MODS.store(false, Ordering::Release);
    } else {
        TOGGLE_VK.store(VK_SPACE, Ordering::Release);
        TOGGLE_NEEDS_MODS.store(true, Ordering::Release);
    }

    if cfg.paste_again_key.eq_ignore_ascii_case("F10") {
        PASTE_VK.store(VK_F10, Ordering::Release);
        PASTE_NEEDS_MODS.store(false, Ordering::Release);
    } else {
        PASTE_VK.store(VK_V as u32, Ordering::Release);
        PASTE_NEEDS_MODS.store(true, Ordering::Release);
    }

    if cfg.edit_mode_key.eq_ignore_ascii_case("F9") {
        EDIT_VK.store(VK_F9, Ordering::Release);
        EDIT_NEEDS_MODS.store(false, Ordering::Release);
    } else {
        EDIT_VK.store(VK_E, Ordering::Release);
        EDIT_NEEDS_MODS.store(true, Ordering::Release);
    }
}

struct PendingEdit {
    target_hwnd: HWND,
    selected_text: String,
    prev_clipboard: Option<String>,
}

struct AppContext {
    hwnd: HWND,
    blur_hwnd: HWND,
    blur_active: bool,
    work_area: RECT,
    logical_width: f32,
    width: i32,
    height: i32,
    dpi_scale: f32,
    state: HudState,
    renderer: HudRenderer,
    mic: MicRecorder,
    asr: AsrWorker,
    config: AppConfig,
    model_ready: bool,
    model_name: String,
    vad_active: bool,
    active_utterance_id: u64,
    jfk_test_uid: u64,
    toggle_mode: bool,
    active_mode: DictationMode,
    ptt_pressed_at: Option<Instant>,
    ptt_pending_latch: bool,
    pending_edit: Option<PendingEdit>,
    lock_focus: bool,
    target_hwnd: HWND,
    last_transcript: String,
    tray_icon: HICON,
}

thread_local! {
    static APP: RefCell<Option<AppContext>> = const { RefCell::new(None) };
}

fn with_app<F: FnOnce(&mut AppContext)>(f: F) {
    APP.with(|cell| {
        if let Some(ctx) = cell.borrow_mut().as_mut() {
            f(ctx);
        }
    });
}

fn tail_preview(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    let count = trimmed.chars().count();
    if count <= max_chars {
        return trimmed.to_string();
    }
    let skip = count.saturating_sub(max_chars.saturating_sub(3));
    let tail: String = trimmed.chars().skip(skip).collect();
    format!("...{}", tail.trim_start())
}

unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && lparam != 0 {
        let kb = &*(lparam as *const KBDLLHOOKSTRUCT);
        let hwnd = HUD_HWND.load(Ordering::Relaxed);
        if hwnd != 0 {
            let is_down = wparam == WM_KEYDOWN || wparam == WM_SYSKEYDOWN;
            let is_up = wparam == WM_KEYUP || wparam == WM_SYSKEYUP;
            let ptt_vk = PTT_VK.load(Ordering::Relaxed);
            let raw_ptt_vk = RAW_PTT_VK.load(Ordering::Relaxed);
            let toggle_vk = TOGGLE_VK.load(Ordering::Relaxed);
            let toggle_mods = TOGGLE_NEEDS_MODS.load(Ordering::Relaxed);
            let paste_vk = PASTE_VK.load(Ordering::Relaxed);
            let paste_mods = PASTE_NEEDS_MODS.load(Ordering::Relaxed);
            let edit_vk = EDIT_VK.load(Ordering::Relaxed);
            let edit_mods = EDIT_NEEDS_MODS.load(Ordering::Relaxed);

            if kb.vkCode == VK_RMENU {
                let win_down = (GetAsyncKeyState(VK_LWIN as i32) as u16 & 0x8000) != 0
                    || (GetAsyncKeyState(VK_RWIN as i32) as u16 & 0x8000) != 0;
                if is_down && win_down {
                    if !SETTINGS_KEY_HELD.swap(true, Ordering::Relaxed) {
                        PostMessageW(hwnd, WM_HOTKEY_STATE, HOTKEY_SETTINGS, 0);
                    }
                    return 1;
                } else if is_up && SETTINGS_KEY_HELD.swap(false, Ordering::Relaxed) {
                    return 1;
                }
            }

            if kb.vkCode == ptt_vk {
                let ctrl = (GetAsyncKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0;
                if is_down {
                    if !ctrl || ptt_vk == VK_RCONTROL {
                        if !RALT_DOWN.swap(true, Ordering::Relaxed) {
                            PostMessageW(hwnd, WM_HOTKEY_STATE, HOTKEY_RALT_DOWN, 0);
                        }
                        return 1; // Suppress PTT key so target app menus don't steal focus
                    }
                } else if is_up && RALT_DOWN.swap(false, Ordering::Relaxed) {
                    PostMessageW(hwnd, WM_HOTKEY_STATE, HOTKEY_RALT_UP, 0);
                    return 1;
                }
            } else if raw_ptt_vk != 0 && kb.vkCode == raw_ptt_vk {
                if is_down {
                    if !RAW_DOWN.swap(true, Ordering::Relaxed) {
                        PostMessageW(hwnd, WM_HOTKEY_STATE, HOTKEY_RAW_DOWN, 0);
                    }
                    return 1;
                } else if is_up && RAW_DOWN.swap(false, Ordering::Relaxed) {
                    PostMessageW(hwnd, WM_HOTKEY_STATE, HOTKEY_RAW_UP, 0);
                    return 1;
                }
            } else if kb.vkCode == toggle_vk {
                if is_down {
                    let ctrl = (GetAsyncKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0;
                    let shift = (GetAsyncKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0;
                    if !toggle_mods || (ctrl && shift) {
                        if !TOGGLE_SPACE_HELD.swap(true, Ordering::Relaxed) {
                            PostMessageW(hwnd, WM_HOTKEY_STATE, HOTKEY_TOGGLE, 0);
                        }
                        return 1;
                    }
                } else if is_up && TOGGLE_SPACE_HELD.swap(false, Ordering::Relaxed) {
                    return 1;
                }
            } else if kb.vkCode == paste_vk {
                if is_down {
                    let ctrl = (GetAsyncKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0;
                    let alt = (GetAsyncKeyState(VK_MENU as i32) as u16 & 0x8000) != 0
                        || RALT_DOWN.load(Ordering::Relaxed);
                    if !paste_mods || (ctrl && alt) {
                        if !PASTE_V_HELD.swap(true, Ordering::Relaxed) {
                            PostMessageW(hwnd, WM_HOTKEY_STATE, HOTKEY_PASTE_LAST, 0);
                        }
                        return 1;
                    }
                } else if is_up && PASTE_V_HELD.swap(false, Ordering::Relaxed) {
                    return 1;
                }
            } else if kb.vkCode == edit_vk {
                if is_down {
                    let ctrl = (GetAsyncKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0;
                    let alt = (GetAsyncKeyState(VK_MENU as i32) as u16 & 0x8000) != 0
                        || RALT_DOWN.load(Ordering::Relaxed);
                    if !edit_mods || (ctrl && alt) {
                        if !EDIT_KEY_HELD.swap(true, Ordering::Relaxed) {
                            PostMessageW(hwnd, WM_HOTKEY_STATE, HOTKEY_EDIT_MODE, 0);
                        }
                        return 1;
                    }
                } else if is_up && EDIT_KEY_HELD.swap(false, Ordering::Relaxed) {
                    return 1;
                }
            } else if kb.vkCode == VK_OEM_COMMA {
                if is_down {
                    let ctrl = (GetAsyncKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0;
                    let alt = (GetAsyncKeyState(VK_MENU as i32) as u16 & 0x8000) != 0
                        || RALT_DOWN.load(Ordering::Relaxed);
                    if ctrl && alt {
                        if !SETTINGS_KEY_HELD.swap(true, Ordering::Relaxed) {
                            PostMessageW(hwnd, WM_HOTKEY_STATE, HOTKEY_SETTINGS, 0);
                        }
                        return 1;
                    }
                } else if is_up && SETTINGS_KEY_HELD.swap(false, Ordering::Relaxed) {
                    return 1;
                }
            } else if kb.vkCode == VK_ESCAPE && is_down && DICTATION_ACTIVE.load(Ordering::Relaxed)
            {
                PostMessageW(hwnd, WM_HOTKEY_STATE, HOTKEY_CANCEL, 0);
                return 1;
            }
        }
    }
    CallNextHookEx(0, code, wparam, lparam)
}

fn box_blur_2pass(pixels: &mut [u32], w: usize, h: usize, radius: usize) {
    if w == 0 || h == 0 || radius == 0 || pixels.len() < w * h {
        return;
    }
    let mut tmp = vec![0u32; w * h];
    let win = (radius * 2 + 1) as u32;
    let r = radius as isize;
    let wi = w as isize;
    let hi = h as isize;

    let mut col_r = vec![0u32; w];
    let mut col_g = vec![0u32; w];
    let mut col_b = vec![0u32; w];

    for _ in 0..2 {
        for y in 0..h {
            let row = &pixels[y * w..(y + 1) * w];
            let out = &mut tmp[y * w..(y + 1) * w];
            let mut sr = 0u32;
            let mut sg = 0u32;
            let mut sb = 0u32;
            for dx in -r..=r {
                let p = row[dx.clamp(0, wi - 1) as usize];
                sr += (p >> 16) & 0xFF;
                sg += (p >> 8) & 0xFF;
                sb += p & 0xFF;
            }
            for x in 0..w {
                out[x] = 0xFF00_0000 | ((sr / win) << 16) | ((sg / win) << 8) | (sb / win);
                let add_x = (x as isize + r + 1).clamp(0, wi - 1) as usize;
                let sub_x = (x as isize - r).clamp(0, wi - 1) as usize;
                let pa = row[add_x];
                let ps = row[sub_x];
                sr = sr + ((pa >> 16) & 0xFF) - ((ps >> 16) & 0xFF);
                sg = sg + ((pa >> 8) & 0xFF) - ((ps >> 8) & 0xFF);
                sb = sb + (pa & 0xFF) - (ps & 0xFF);
            }
        }

        col_r.fill(0);
        col_g.fill(0);
        col_b.fill(0);
        for dy in -r..=r {
            let sy = dy.clamp(0, hi - 1) as usize;
            let row = &tmp[sy * w..(sy + 1) * w];
            for x in 0..w {
                let p = row[x];
                col_r[x] += (p >> 16) & 0xFF;
                col_g[x] += (p >> 8) & 0xFF;
                col_b[x] += p & 0xFF;
            }
        }
        for y in 0..h {
            let out = &mut pixels[y * w..(y + 1) * w];
            for x in 0..w {
                out[x] = 0xFF00_0000
                    | ((col_r[x] / win) << 16)
                    | ((col_g[x] / win) << 8)
                    | (col_b[x] / win);
            }
            let add_y = (y as isize + r + 1).clamp(0, hi - 1) as usize;
            let sub_y = (y as isize - r).clamp(0, hi - 1) as usize;
            let add_row = &tmp[add_y * w..(add_y + 1) * w];
            let sub_row = &tmp[sub_y * w..(sub_y + 1) * w];
            for x in 0..w {
                let pa = add_row[x];
                let ps = sub_row[x];
                col_r[x] = col_r[x] + ((pa >> 16) & 0xFF) - ((ps >> 16) & 0xFF);
                col_g[x] = col_g[x] + ((pa >> 8) & 0xFF) - ((ps >> 8) & 0xFF);
                col_b[x] = col_b[x] + (pa & 0xFF) - (ps & 0xFF);
            }
        }
    }
}

fn apply_basic_radial_blur(pixels: &mut [u32], w: usize, h: usize) {
    if w < 4 || h < 4 || pixels.len() < w * h {
        return;
    }
    let sharp = pixels.to_vec();
    box_blur_2pass(pixels, w, h, 3);

    let cx = (w as f32) * 0.5;
    let cy = (h as f32) * 0.5;
    let mut dx2 = vec![0.0f32; w];
    let mut dy2 = vec![0.0f32; h];
    for (x, v) in dx2.iter_mut().enumerate() {
        let nx = (x as f32 - cx) / cx.max(1.0);
        *v = nx * nx;
    }
    for (y, v) in dy2.iter_mut().enumerate() {
        let ny = (y as f32 - cy) / cy.max(1.0);
        *v = ny * ny;
    }

    for y in 0..h {
        let ny2 = dy2[y];
        let srow = &sharp[y * w..(y + 1) * w];
        let row = &mut pixels[y * w..(y + 1) * w];

        for x in 0..w {
            let d2 = dx2[x] + ny2;
            let t = ((d2 - 0.06) / 1.05).clamp(0.0, 1.0);
            let smooth = t * t * (3.0 - 2.0 * t);
            let m = (14.0 + smooth * 242.0) as u32;
            let inv_m = 256 - m;

            let orig = srow[x];
            let blur = row[x];

            let mr = (((orig >> 16) & 0xFF) * inv_m + ((blur >> 16) & 0xFF) * m) >> 8;
            let mg = (((orig >> 8) & 0xFF) * inv_m + ((blur >> 8) & 0xFF) * m) >> 8;
            let mb = ((orig & 0xFF) * inv_m + (blur & 0xFF) * m) >> 8;

            let mut hval =
                (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
            hval ^= hval >> 13;
            hval = hval.wrapping_mul(0xC2B2_AE35);
            hval ^= hval >> 16;
            let n_raw = ((hval & 0xFF) as i32) - 128;
            let grain = (n_raw * 3) >> 7;

            let r = (mr as i32 + grain).clamp(0, 255) as u32;
            let g = (mg as i32 + grain).clamp(0, 255) as u32;
            let b = (mb as i32 + grain).clamp(0, 255) as u32;
            row[x] = 0xFF00_0000 | (r << 16) | (g << 8) | b;
        }
    }
}

unsafe fn capture_and_blur_screen(vr: RECT) -> (HBITMAP, i32, i32) {
    let vw = (vr.right - vr.left).max(1);
    let vh = (vr.bottom - vr.top).max(1);
    let bw = (vw / 2).max(1);
    let bh = (vh / 2).max(1);

    let screen_dc = GetDC(0);
    if screen_dc == 0 {
        return (0, 0, 0);
    }
    let mem_dc = CreateCompatibleDC(screen_dc);
    if mem_dc == 0 {
        ReleaseDC(0, screen_dc);
        return (0, 0, 0);
    }

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: bw,
            biHeight: -bh,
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

    let mut bits: *mut c_void = null_mut();
    let hbm = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0);
    if hbm != 0 && !bits.is_null() {
        let old_bm = SelectObject(mem_dc, hbm);
        SetStretchBltMode(mem_dc, 3); // COLORONCOLOR
        StretchBlt(mem_dc, 0, 0, bw, bh, screen_dc, vr.left, vr.top, vw, vh, SRCCOPY);
        SelectObject(mem_dc, old_bm);

        let pixel_count = (bw as usize) * (bh as usize);
        let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, pixel_count);
        apply_basic_radial_blur(pixels, bw as usize, bh as usize);
    } else if hbm != 0 {
        DeleteObject(hbm);
        DeleteDC(mem_dc);
        ReleaseDC(0, screen_dc);
        return (0, 0, 0);
    }

    DeleteDC(mem_dc);
    ReleaseDC(0, screen_dc);
    (hbm, bw, bh)
}

fn set_screen_blur(ctx: &mut AppContext, active: bool) {
    if ctx.blur_hwnd == 0 {
        return;
    }
    if active {
        if !ctx.blur_active {
            ctx.blur_active = true;
            let gen = BLUR_GEN.fetch_add(1, Ordering::AcqRel) + 1;
            let hwnd = ctx.hwnd;
            std::thread::spawn(move || {
                let vr = virtual_screen_rect();
                let (hbm, bw, bh) = unsafe { capture_and_blur_screen(vr) };
                if hbm == 0 {
                    return;
                }
                if BLUR_GEN.load(Ordering::Acquire) != gen {
                    unsafe {
                        DeleteObject(hbm);
                    }
                    return;
                }
                if let Ok(mut guard) = BLUR_PENDING.lock() {
                    if let Some((_, old_hbm, _, _, _)) = guard.take() {
                        if old_hbm != 0 {
                            unsafe {
                                DeleteObject(old_hbm);
                            }
                        }
                    }
                    *guard = Some((gen, hbm, bw, bh, vr));
                }
                unsafe {
                    PostMessageW(hwnd, WM_BLUR_READY, 0, 0);
                }
            });
        }
    } else if ctx.blur_active {
        BLUR_GEN.fetch_add(1, Ordering::AcqRel);
        ctx.blur_active = false;
        if let Ok(mut guard) = BLUR_PENDING.lock() {
            if let Some((_, old_hbm, _, _, _)) = guard.take() {
                if old_hbm != 0 {
                    unsafe {
                        DeleteObject(old_hbm);
                    }
                }
            }
        }
        unsafe {
            ShowWindow(ctx.blur_hwnd, SW_HIDE);
            let old = BLUR_BITMAP.swap(0, Ordering::AcqRel);
            if old != 0 {
                DeleteObject(old);
            }
        }
    }
}

fn sync_hud_width(ctx: &mut AppContext, snap: bool) {
    let target = ctx.state.target_logical_width();
    if snap {
        ctx.logical_width = target;
    } else {
        let diff = target - ctx.logical_width;
        if diff.abs() < 0.5 {
            ctx.logical_width = target;
        } else {
            ctx.logical_width += diff * 0.28;
        }
    }
    let new_w = (ctx.logical_width * ctx.dpi_scale).round() as i32;
    if new_w != ctx.width && new_w > 0 {
        ctx.width = new_w;
        let margin_bottom = (28.0 * ctx.dpi_scale).round() as i32;
        let x = ctx.work_area.left + ((ctx.work_area.right - ctx.work_area.left) - new_w) / 2;
        let y = ctx.work_area.bottom - ctx.height - margin_bottom;
        unsafe {
            SetWindowPos(
                ctx.hwnd,
                HWND_TOPMOST,
                x,
                y,
                new_w,
                ctx.height,
                SWP_NOACTIVATE,
            );
        }
    }
}

fn enter_phase(ctx: &mut AppContext, phase: HudPhase, text: &str, badge: &str, hide_after_ms: u32) {
    unsafe {
        KillTimer(ctx.hwnd, TIMER_PHASE);
        KillTimer(ctx.hwnd, TIMER_FINALIZE_WATCHDOG);
        if phase != HudPhase::Listening {
            KillTimer(ctx.hwnd, TIMER_DOUBLE_TAP);
            ctx.ptt_pending_latch = false;
        }
    }
    ctx.state.set_phase(phase, text, badge);
    if phase != HudPhase::Idle {
        sync_hud_width(ctx, phase == HudPhase::Listening);
    }

    match phase {
        HudPhase::Listening => {
            DICTATION_ACTIVE.store(true, Ordering::Relaxed);
            if ctx.config.hud_visible {
                unsafe {
                    SetTimer(ctx.hwnd, TIMER_FRAME, 16, null());
                    ShowWindow(ctx.hwnd, SW_SHOWNOACTIVATE);
                }
                if ctx.config.hud_visible && !is_scratchpad_target(ctx.target_hwnd) {
                set_screen_blur(ctx, true);
            } else {
                set_screen_blur(ctx, false);
            }
            }
        }
        HudPhase::Transcribing => {
            DICTATION_ACTIVE.store(true, Ordering::Relaxed);
            if ctx.config.hud_visible {
                unsafe {
                    SetTimer(ctx.hwnd, TIMER_FRAME, 16, null());
                    if ctx.model_ready {
                        SetTimer(ctx.hwnd, TIMER_FINALIZE_WATCHDOG, 45_000, null());
                    }
                    ShowWindow(ctx.hwnd, SW_SHOWNOACTIVATE);
                }
                if ctx.model_ready && !is_scratchpad_target(ctx.target_hwnd) {
                set_screen_blur(ctx, true);
            } else {
                set_screen_blur(ctx, false);
            }
            }
        }
        HudPhase::Done | HudPhase::Error => {
            DICTATION_ACTIVE.store(false, Ordering::Relaxed);
            set_screen_blur(ctx, false);
            if ctx.config.hud_visible || phase == HudPhase::Error {
                unsafe {
                    SetTimer(ctx.hwnd, TIMER_FRAME, 16, null());
                    ShowWindow(ctx.hwnd, SW_SHOWNOACTIVATE);
                    if hide_after_ms > 0 {
                        SetTimer(ctx.hwnd, TIMER_PHASE, hide_after_ms, null());
                    }
                }
            }
        }
        HudPhase::Idle => {
            DICTATION_ACTIVE.store(false, Ordering::Relaxed);
            ctx.toggle_mode = false;
            set_screen_blur(ctx, false);
            unsafe {
                KillTimer(ctx.hwnd, TIMER_FRAME);
                ShowWindow(ctx.hwnd, SW_HIDE);
            }
        }
    }

    if ctx.state.phase != HudPhase::Idle && (ctx.config.hud_visible || phase == HudPhase::Error) {
        ctx.renderer
            .paint(ctx.hwnd, ctx.width, ctx.height, ctx.dpi_scale, &ctx.state);
    }
}

fn begin_listening(ctx: &mut AppContext, toggle_mode: bool) {
    begin_listening_with_mode(ctx, toggle_mode, DictationMode::Polished);
}

fn begin_listening_with_mode(ctx: &mut AppContext, toggle_mode: bool, mode: DictationMode) {
    if !ctx.model_ready {
        enter_phase(ctx, HudPhase::Error, "LOADING MOONSHINE MODEL...", "WAIT", 1500);
        return;
    }

    ctx.active_mode = mode;
    ctx.ptt_pending_latch = false;
    ctx.target_hwnd = injector::capture_foreground_window();
    let uid = ctx.asr.begin_utterance_with_mode(mode);
    ctx.active_utterance_id = uid;
    ctx.toggle_mode = toggle_mode;

    let audio_tx = ctx.asr.audio_sender();
    let asr_busy = ctx.asr.busy_flag();
    if !ctx.mic.start_streaming(uid, toggle_mode, audio_tx, asr_busy) {
        ctx.asr.cancel_current();
        enter_phase(ctx, HudPhase::Error, "NO MIC DETECTED", "ERROR", 1800);
        return;
    }

    let prompt = if ctx.pending_edit.is_some() {
        "Speak edit command..."
    } else if mode == DictationMode::Raw {
        "Listening (Raw / Verbatim)..."
    } else if toggle_mode {
        "Listening (Hands-Free · Esc cancels)..."
    } else {
        "Listening..."
    };
    enter_phase(ctx, HudPhase::Listening, prompt, "REC 00:00", 0);
}

fn finish_listening(ctx: &mut AppContext) {
    if ctx.state.phase != HudPhase::Listening {
        return;
    }
    unsafe {
        KillTimer(ctx.hwnd, TIMER_DOUBLE_TAP);
    }
    ctx.ptt_pending_latch = false;
    ctx.toggle_mode = false;
    ctx.asr.mark_finalizing(ctx.active_utterance_id);
    ctx.mic.stop_async();
    let preview = if ctx.state.text.starts_with("Listening")
        || ctx.state.text.starts_with("Locked")
        || ctx.state.text.starts_with("Speak edit")
    {
        "Finalizing...".to_string()
    } else {
        ctx.state.text.clone()
    };
    enter_phase(ctx, HudPhase::Transcribing, &preview, "PROCESSING", 0);
}

fn cancel_dictation(ctx: &mut AppContext) {
    RALT_DOWN.store(false, Ordering::Relaxed);
    RAW_DOWN.store(false, Ordering::Relaxed);
    unsafe {
        KillTimer(ctx.hwnd, TIMER_DOUBLE_TAP);
    }
    ctx.ptt_pending_latch = false;
    ctx.pending_edit = None;
    ctx.toggle_mode = false;
    ctx.asr.cancel_current();
    ctx.active_utterance_id = ctx.asr.current_utterance_id();
    ctx.mic.cancel_async();
    if is_scratchpad_target(ctx.target_hwnd) {
        post_scratchpad_final_text(String::new());
    }
    enter_phase(ctx, HudPhase::Idle, "", "", 0);
}

fn begin_edit_mode(ctx: &mut AppContext) {
    if ctx.state.phase == HudPhase::Listening {
        finish_listening(ctx);
        return;
    }
    let target_hwnd = injector::capture_foreground_window();
    let Some((selected_text, prev_clipboard)) = injector::capture_selection_via_clipboard() else {
        enter_phase(ctx, HudPhase::Error, "Highlight text first", "NO SEL", 1500);
        return;
    };
    ctx.pending_edit = Some(PendingEdit {
        target_hwnd,
        selected_text,
        prev_clipboard,
    });
    begin_listening_with_mode(ctx, true, DictationMode::Polished);
}

fn launch_settings_window(ctx: &AppContext) {
    open_or_focus_settings(SettingsLaunchContext {
        hud_hwnd: ctx.hwnd,
        config: ctx.config.clone(),
        model_loaded: ctx.asr.model_loaded_flag(),
        asr_busy: ctx.asr.busy_flag(),
        idle_unload_secs: ctx.asr.idle_unload_secs_flag(),
        last_activity_unix_ms: ctx.asr.last_activity_unix_ms_flag(),
        live_rms_bits: ctx.mic.rms_flag(),
        mix_format: ctx.mic.active_mix_format(),
        asr_engine_label: if ctx.model_name.is_empty() {
            "Moonshine v2 Small".to_string()
        } else {
            ctx.model_name.clone()
        },
    });
}

fn paste_last_transcript(ctx: &mut AppContext) {
    if ctx.last_transcript.is_empty() {
        enter_phase(ctx, HudPhase::Error, "No transcript to paste", "EMPTY", 1200);
        return;
    }
    let text = ctx.last_transcript.clone();
    match injector::inject_text_with_opts(
        &text,
        None,
        false,
        ctx.config.sendinput_max_chars,
        ctx.config.clipboard_restore_ms,
    ) {
        Ok(InjectOutcome::BlockedPassword) => {
            enter_phase(ctx, HudPhase::Error, "Blocked in password field", "SAFE", 1800);
        }
        Ok(_) => {
            let preview = tail_preview(&text, 72);
            enter_phase(ctx, HudPhase::Done, &preview, "PASTED", 1000);
        }
        Err(e) => {
            enter_phase(ctx, HudPhase::Error, &e, "PASTE ERR", 1800);
        }
    }
}

unsafe fn show_tray_menu(
    hwnd: HWND,
    model_ready: bool,
    model_name: &str,
    vad_active: bool,
    has_last: bool,
    lock_focus: bool,
    toggle_mode: bool,
) {
    let menu = CreatePopupMenu();
    if menu == 0 {
        return;
    }

    let status = if model_ready {
        let vad_tag = if vad_active { " + VAD" } else { "" };
        format!("Crabb — {model_name}{vad_tag} Ready")
    } else {
        "Crabb — Loading Moonshine...".to_string()
    };
    let hdr = wide(&status);
    let toggle_lbl = wide(if toggle_mode {
        "Stop Hands-Free Dictation (Ctrl+Shift+Space)"
    } else {
        "Start Hands-Free Dictation (Ctrl+Shift+Space)"
    });
    let paste_last = wide("Paste Again (Ctrl+Alt+V)");
    let copy_last = wide("Copy Last Transcript");
    let test_sample = wide("Test Transcription (jfk.wav)");
    let lock_lbl = wide("Lock Target Field (Prevent Mid-Speech Focus Jump)");
    let settings_lbl = wide("Settings... (Win+RightAlt / Ctrl+Alt+,)");
    let hide = wide("Hide HUD");
    let quit = wide("Quit Crabb");

    AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, hdr.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, CMD_TOGGLE_HANDSFREE, toggle_lbl.as_ptr());
    let last_flags = if has_last { MF_STRING } else { MF_STRING | MF_GRAYED };
    AppendMenuW(menu, last_flags, CMD_PASTE_LAST, paste_last.as_ptr());
    AppendMenuW(menu, last_flags, CMD_COPY_LAST, copy_last.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, CMD_TEST_SAMPLE, test_sample.as_ptr());
    let lock_flags = if lock_focus {
        MF_STRING | MF_CHECKED
    } else {
        MF_STRING
    };
    AppendMenuW(menu, lock_flags, CMD_LOCK_FOCUS, lock_lbl.as_ptr());
    AppendMenuW(menu, MF_STRING, CMD_SETTINGS, settings_lbl.as_ptr());
    AppendMenuW(menu, MF_STRING, CMD_HIDE, hide.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(menu, MF_STRING, CMD_QUIT, quit.as_ptr());

    let mut pt = POINT::default();
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    TrackPopupMenu(
        menu,
        TPM_RIGHTALIGN | TPM_BOTTOMALIGN,
        pt.x,
        pt.y,
        0,
        hwnd,
        null(),
    );
    DestroyMenu(menu);
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: UINT, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps = std::mem::zeroed::<PAINTSTRUCT>();
            let _hdc = BeginPaint(hwnd, &mut ps);
            with_app(|ctx| {
                if ctx.state.phase != HudPhase::Idle {
                    ctx.renderer
                        .paint(ctx.hwnd, ctx.width, ctx.height, ctx.dpi_scale, &ctx.state);
                }
            });
            EndPaint(hwnd, &ps);
            0
        }
        WM_TIMER => {
            with_app(|ctx| {
                if wparam == TIMER_FRAME {
                    let rms = ctx.mic.rms();
                    let has_mic = ctx.mic.is_live_mic();
                    ctx.state.step(rms, has_mic);
                    sync_hud_width(ctx, false);
                    if ctx.state.phase != HudPhase::Idle {
                        ctx.renderer.paint(
                            ctx.hwnd,
                            ctx.width,
                            ctx.height,
                            ctx.dpi_scale,
                            &ctx.state,
                        );
                    }
                } else if wparam == TIMER_PHASE {
                    KillTimer(ctx.hwnd, TIMER_PHASE);
                    if matches!(ctx.state.phase, HudPhase::Done | HudPhase::Error) {
                        enter_phase(ctx, HudPhase::Idle, "", "", 0);
                    }
                } else if wparam == TIMER_FINALIZE_WATCHDOG {
                    KillTimer(ctx.hwnd, TIMER_FINALIZE_WATCHDOG);
                    if ctx.state.phase == HudPhase::Transcribing && ctx.model_ready {
                        cancel_dictation(ctx);
                    }
                } else if wparam == TIMER_DOUBLE_TAP {
                    KillTimer(ctx.hwnd, TIMER_DOUBLE_TAP);
                    if ctx.ptt_pending_latch && ctx.state.phase == HudPhase::Listening {
                        ctx.ptt_pending_latch = false;
                        finish_listening(ctx);
                    }
                }
            });
            0
        }
        WM_HOTKEY_STATE => {
            with_app(|ctx| match wparam {
                HOTKEY_RALT_DOWN => {
                    if ctx.ptt_pending_latch && ctx.state.phase == HudPhase::Listening {
                        unsafe {
                            KillTimer(ctx.hwnd, TIMER_DOUBLE_TAP);
                        }
                        ctx.ptt_pending_latch = false;
                        ctx.toggle_mode = true;
                        ctx.state.text = "Locked (Hands-Free · Esc cancels)...".to_string();
                        ctx.renderer.paint(
                            ctx.hwnd,
                            ctx.width,
                            ctx.height,
                            ctx.dpi_scale,
                            &ctx.state,
                        );
                    } else if ctx.state.phase == HudPhase::Listening && ctx.toggle_mode {
                        finish_listening(ctx);
                    } else if ctx.state.phase != HudPhase::Listening {
                        ctx.ptt_pressed_at = Some(Instant::now());
                        begin_listening_with_mode(ctx, false, DictationMode::Polished);
                    }
                }
                HOTKEY_RALT_UP => {
                    if ctx.state.phase == HudPhase::Listening && !ctx.toggle_mode {
                        let quick_tap = ctx.config.double_tap_lock
                            && ctx
                                .ptt_pressed_at
                                .is_some_and(|t| t.elapsed().as_millis() <= 260);
                        if quick_tap {
                            ctx.ptt_pending_latch = true;
                            unsafe {
                                SetTimer(
                                    ctx.hwnd,
                                    TIMER_DOUBLE_TAP,
                                    ctx.config.double_tap_window_ms.clamp(120, 600),
                                    null(),
                                );
                            }
                        } else {
                            finish_listening(ctx);
                        }
                    }
                }
                HOTKEY_RAW_DOWN => {
                    if ctx.state.phase == HudPhase::Listening && ctx.toggle_mode {
                        finish_listening(ctx);
                    } else if ctx.state.phase != HudPhase::Listening {
                        begin_listening_with_mode(ctx, false, DictationMode::Raw);
                    }
                }
                HOTKEY_RAW_UP => {
                    if ctx.state.phase == HudPhase::Listening
                        && !ctx.toggle_mode
                        && ctx.active_mode == DictationMode::Raw
                    {
                        finish_listening(ctx);
                    }
                }
                HOTKEY_TOGGLE => {
                    if ctx.state.phase == HudPhase::Listening {
                        finish_listening(ctx);
                    } else {
                        begin_listening_with_mode(ctx, true, DictationMode::Polished);
                    }
                }
                HOTKEY_EDIT_MODE => {
                    begin_edit_mode(ctx);
                }
                HOTKEY_CANCEL => {
                    cancel_dictation(ctx);
                }
                HOTKEY_PASTE_LAST => {
                    paste_last_transcript(ctx);
                }
                HOTKEY_SETTINGS => {
                    launch_settings_window(ctx);
                }
                _ => {}
            });
            0
        }
        WM_DOWNLOAD_UPDATE => {
            post_download_update_to_settings();
            0
        }
        WM_BLUR_READY => {
            with_app(|ctx| {
                let item = BLUR_PENDING.lock().ok().and_then(|mut g| g.take());
                if let Some((gen, hbm, bw, bh, vr)) = item {
                    if ctx.blur_active && gen == BLUR_GEN.load(Ordering::Acquire) {
                        let old = BLUR_BITMAP.swap(hbm, Ordering::AcqRel);
                        if old != 0 {
                            DeleteObject(old);
                        }
                        BLUR_W.store(bw, Ordering::Release);
                        BLUR_H.store(bh, Ordering::Release);
                        let vw = (vr.right - vr.left).max(1);
                        let vh = (vr.bottom - vr.top).max(1);
                        SetWindowPos(
                            ctx.blur_hwnd,
                            ctx.hwnd,
                            vr.left,
                            vr.top,
                            vw,
                            vh,
                            SWP_NOACTIVATE,
                        );
                        ShowWindow(ctx.blur_hwnd, SW_SHOWNOACTIVATE);
                        SetWindowPos(
                            ctx.hwnd,
                            HWND_TOPMOST,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                        SetWindowPos(
                            ctx.blur_hwnd,
                            ctx.hwnd,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                        InvalidateRect(ctx.blur_hwnd, null(), 0);
                    } else if hbm != 0 {
                        DeleteObject(hbm);
                    }
                }
            });
            0
        }
        WM_ASR_RESULT => {
            with_app(|ctx| {
                for ev in ctx.asr.drain_events() {
                    match ev {
                        TranscriptEvent::ModelReady { name, vad_active } => {
                            ctx.model_ready = true;
                            ctx.model_name = name.clone();
                            ctx.vad_active = vad_active;
                            let vad_str = if vad_active { " + Silero VAD" } else { "" };
                            let msg = format!("Ready ({name}{vad_str}) — Hold Right Alt");
                            enter_phase(ctx, HudPhase::Done, &msg, "ASR READY", 2200);
                        }
                        TranscriptEvent::ModelError(err) => {
                            ctx.model_ready = false;
                            enter_phase(ctx, HudPhase::Error, &err, "ERROR", 2500);
                        }
                        TranscriptEvent::Partial {
                            utterance_id,
                            text,
                            mode: _,
                        } => {
                            if utterance_id == ctx.active_utterance_id
                                && ctx.config.show_live_preview
                                && matches!(ctx.state.phase, HudPhase::Listening | HudPhase::Transcribing)
                                && !text.is_empty()
                            {
                                if is_scratchpad_target(ctx.target_hwnd) {
                                    post_scratchpad_live_text(text.clone());
                                }
                                let preview = tail_preview(&text, 64);
                                ctx.state.set_live_text(&preview);
                                sync_hud_width(ctx, false);
                                ctx.renderer.paint(
                                    ctx.hwnd,
                                    ctx.width,
                                    ctx.height,
                                    ctx.dpi_scale,
                                    &ctx.state,
                                );
                            }
                        }
                        TranscriptEvent::Final {
                            utterance_id,
                            text,
                            latency_ms,
                            mode,
                        } => {
                            if utterance_id != ctx.active_utterance_id {
                                continue;
                            }
                            if utterance_id == ctx.jfk_test_uid {
                                ctx.jfk_test_uid = 0;
                                let snippet = tail_preview(&text, 64);
                                post_jfk_result_to_settings(format!("{latency_ms} ms — \"{snippet}\""));
                            }
                            if text.is_empty() {
                                ctx.pending_edit = None;
                                if is_scratchpad_target(ctx.target_hwnd) {
                                    post_scratchpad_final_text(String::new());
                                }
                                enter_phase(ctx, HudPhase::Idle, "", "", 0);
                            } else if let Some(edit) = ctx.pending_edit.take() {
                                let (rewritten, tag) = rewrite::rewrite_selection(
                                    &edit.selected_text,
                                    &text,
                                    ctx.config.byok_enabled,
                                    &ctx.config.byok_endpoint,
                                    &ctx.config.byok_model,
                                );
                                ctx.last_transcript = rewritten.clone();
                                let _ = history::append_history_entry(&history::HistoryEntry {
                                    timestamp_unix: history::now_unix_secs(),
                                    mode: tag.to_string(),
                                    asr_ms: latency_ms,
                                    model: ctx.model_name.clone(),
                                    text: rewritten.clone(),
                                });
                                match injector::replace_selection_preserving_clipboard(
                                    &rewritten,
                                    edit.target_hwnd,
                                    edit.prev_clipboard,
                                    ctx.config.clipboard_restore_ms,
                                ) {
                                    Ok(InjectOutcome::BlockedPassword) => {
                                        enter_phase(
                                            ctx,
                                            HudPhase::Error,
                                            "Blocked in password field",
                                            "SAFE",
                                            1800,
                                        );
                                    }
                                    Ok(InjectOutcome::FocusChanged) => {
                                        enter_phase(
                                            ctx,
                                            HudPhase::Done,
                                            "Focus moved — press Ctrl+Alt+V to paste",
                                            "HELD",
                                            2400,
                                        );
                                    }
                                    Ok(InjectOutcome::Injected) => {
                                        let badge = format!("{latency_ms}ms · {tag}");
                                        let preview = tail_preview(&rewritten, 72);
                                        enter_phase(ctx, HudPhase::Done, &preview, &badge, 1200);
                                    }
                                    Err(e) => {
                                        enter_phase(ctx, HudPhase::Error, &e, "PASTE ERR", 1800);
                                    }
                                }
                            } else if is_scratchpad_target(ctx.target_hwnd) {
                                ctx.last_transcript = text.clone();
                                let _ = history::append_history_entry(&history::HistoryEntry {
                                    timestamp_unix: history::now_unix_secs(),
                                    mode: mode.badge_label().to_string(),
                                    asr_ms: latency_ms,
                                    model: ctx.model_name.clone(),
                                    text: text.clone(),
                                });
                                post_scratchpad_final_text(text.clone());
                                let badge = format!("{latency_ms}ms · {}", mode.badge_label());
                                let preview = tail_preview(&text, 72);
                                enter_phase(ctx, HudPhase::Done, &preview, &badge, 1200);
                            } else {
                                ctx.last_transcript = text.clone();
                                let _ = history::append_history_entry(&history::HistoryEntry {
                                    timestamp_unix: history::now_unix_secs(),
                                    mode: mode.badge_label().to_string(),
                                    asr_ms: latency_ms,
                                    model: ctx.model_name.clone(),
                                    text: text.clone(),
                                });
                                match injector::inject_text_with_opts(
                                    &text,
                                    Some(ctx.target_hwnd),
                                    ctx.lock_focus,
                                    ctx.config.sendinput_max_chars,
                                    ctx.config.clipboard_restore_ms,
                                ) {
                                    Ok(InjectOutcome::BlockedPassword) => {
                                        enter_phase(
                                            ctx,
                                            HudPhase::Error,
                                            "Blocked in password field",
                                            "SAFE",
                                            1800,
                                        );
                                    }
                                    Ok(InjectOutcome::FocusChanged) => {
                                        enter_phase(
                                            ctx,
                                            HudPhase::Done,
                                            "Focus moved — press Ctrl+Alt+V to paste",
                                            "HELD",
                                            2400,
                                        );
                                    }
                                    Ok(InjectOutcome::Injected) => {
                                        let badge = format!("{latency_ms}ms · {}", mode.badge_label());
                                        let preview = tail_preview(&text, 72);
                                        enter_phase(ctx, HudPhase::Done, &preview, &badge, 1200);
                                    }
                                    Err(e) => {
                                        enter_phase(ctx, HudPhase::Error, &e, "PASTE ERR", 1800);
                                    }
                                }
                            }
                        }
                        TranscriptEvent::Error {
                            utterance_id,
                            message,
                        } => {
                            if utterance_id == ctx.active_utterance_id {
                                enter_phase(ctx, HudPhase::Error, &message, "ERROR", 1800);
                            }
                        }
                    }
                }
            });
            0
        }
        WM_TRAY => {
            let ev = (lparam & 0xFFFF) as u32;
            if ev == WM_RBUTTONUP {
                let mut ready = false;
                let mut model = String::new();
                let mut vad = false;
                let mut has_last = false;
                let mut lock = false;
                let mut toggle = false;
                with_app(|ctx| {
                    ready = ctx.model_ready;
                    model = ctx.model_name.clone();
                    vad = ctx.vad_active;
                    has_last = !ctx.last_transcript.is_empty();
                    lock = ctx.lock_focus;
                    toggle = ctx.toggle_mode && ctx.state.phase == HudPhase::Listening;
                });
                show_tray_menu(hwnd, ready, &model, vad, has_last, lock, toggle);
            } else if ev == WM_LBUTTONDBLCLK {
                with_app(|ctx| {
                    enter_phase(
                        ctx,
                        HudPhase::Done,
                        "Hold Right Alt or Ctrl+Shift+Space",
                        if ctx.model_ready { "READY" } else { "LOADING" },
                        1800,
                    );
                });
            }
            0
        }
        WM_COMMAND => {
            let cmd = wparam & 0xFFFF;
            match cmd {
                CMD_TOGGLE_HANDSFREE => with_app(|ctx| {
                    if ctx.state.phase == HudPhase::Listening {
                        finish_listening(ctx);
                    } else {
                        begin_listening(ctx, true);
                    }
                }),
                CMD_TEST_SAMPLE => with_app(|ctx| {
                    if !ctx.model_ready {
                        enter_phase(ctx, HudPhase::Error, "MOONSHINE STILL LOADING", "WAIT", 1500);
                        return;
                    }
                    match find_sample_wav()
                        .and_then(|p| load_wav_any_to_16k_mono(&p).ok().map(|(pcm, _)| pcm))
                    {
                        Some(pcm) => {
                            ctx.target_hwnd = injector::capture_foreground_window();
                            let uid = ctx.asr.begin_utterance();
                            ctx.active_utterance_id = uid;
                            enter_phase(
                                ctx,
                                HudPhase::Transcribing,
                                "Transcribing jfk.wav...",
                                "PROCESSING",
                                0,
                            );
                            ctx.asr.transcribe_test_clip(uid, pcm);
                        }
                        None => {
                            enter_phase(ctx, HudPhase::Error, "jfk.wav NOT FOUND", "ERROR", 1800);
                        }
                    }
                }),
                CMD_PASTE_LAST => with_app(|ctx| {
                    paste_last_transcript(ctx);
                }),
                CMD_COPY_LAST => with_app(|ctx| {
                    if !ctx.last_transcript.is_empty() {
                        let _ = injector::copy_text(&ctx.last_transcript);
                        let msg = tail_preview(&ctx.last_transcript, 44);
                        enter_phase(ctx, HudPhase::Done, &msg, "COPIED", 900);
                    }
                }),
                CMD_LOCK_FOCUS => with_app(|ctx| {
                    ctx.lock_focus = !ctx.lock_focus;
                    ctx.config.lock_focus = ctx.lock_focus;
                    let _ = ctx.config.save();
                }),
                CMD_SETTINGS => with_app(|ctx| {
                    launch_settings_window(ctx);
                }),
                CMD_HIDE => with_app(|ctx| {
                    enter_phase(ctx, HudPhase::Idle, "", "", 0);
                }),
                CMD_QUIT => {
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            0
        }
        WM_APP_APPLY_CONFIG => {
            if let Some(new_cfg) = take_pending_applied_config() {
                with_app(|ctx| {
                    ctx.lock_focus = new_cfg.lock_focus;
                    sync_hotkey_bindings(&new_cfg);
                    ctx.mic.apply_config(&new_cfg);
                    ctx.asr.apply_config(&new_cfg);
                    ctx.config = new_cfg;
                });
            }
            0
        }
        WM_APP_UNLOAD_NOW => {
            with_app(|ctx| {
                ctx.asr.unload_now();
            });
            0
        }
        WM_APP_RUN_JFK_TEST => {
            with_app(|ctx| {
                if !ctx.model_ready {
                    post_jfk_result_to_settings("ASR not ready".to_string());
                    return;
                }
                match find_sample_wav()
                    .and_then(|p| load_wav_any_to_16k_mono(&p).ok().map(|(pcm, _)| pcm))
                {
                    Some(pcm) => {
                        ctx.target_hwnd = injector::capture_foreground_window();
                        let uid = ctx.asr.begin_utterance();
                        ctx.active_utterance_id = uid;
                        ctx.jfk_test_uid = uid;
                        enter_phase(
                            ctx,
                            HudPhase::Transcribing,
                            "Transcribing jfk.wav...",
                            "PROCESSING",
                            0,
                        );
                        ctx.asr.transcribe_test_clip(uid, pcm);
                    }
                    None => {
                        post_jfk_result_to_settings("jfk.wav not found".to_string());
                    }
                }
            });
            0
        }
        WM_DESTROY => {
            with_app(|ctx| {
                ctx.mic.cancel_async();
                KillTimer(hwnd, TIMER_FRAME);
                KillTimer(hwnd, TIMER_PHASE);
                let old_bm = BLUR_BITMAP.swap(0, Ordering::AcqRel);
                if old_bm != 0 {
                    DeleteObject(old_bm);
                }
                if ctx.blur_hwnd != 0 {
                    DestroyWindow(ctx.blur_hwnd);
                    ctx.blur_hwnd = 0;
                }
                let mut nid = std::mem::zeroed::<NOTIFYICONDATAW>();
                nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                nid.hWnd = hwnd;
                nid.uID = 1;
                Shell_NotifyIconW(NIM_DELETE, &nid);
                if ctx.tray_icon != 0 {
                    DestroyIcon(ctx.tray_icon);
                }
            });
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn blur_wnd_proc(
    hwnd: HWND,
    msg: UINT,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps = std::mem::zeroed::<PAINTSTRUCT>();
            let hdc = BeginPaint(hwnd, &mut ps);
            let hbm = BLUR_BITMAP.load(Ordering::Acquire);
            if hbm != 0 {
                let bw = BLUR_W.load(Ordering::Acquire);
                let bh = BLUR_H.load(Ordering::Acquire);
                let mem_dc = CreateCompatibleDC(hdc);
                if mem_dc != 0 {
                    let old_bm = SelectObject(mem_dc, hbm);
                    let vr = virtual_screen_rect();
                    let vw = (vr.right - vr.left).max(1);
                    let vh = (vr.bottom - vr.top).max(1);
                    SetStretchBltMode(hdc, HALFTONE);
                    StretchBlt(hdc, 0, 0, vw, vh, mem_dc, 0, 0, bw, bh, SRCCOPY);
                    SelectObject(mem_dc, old_bm);
                    DeleteDC(mem_dc);
                }
            }
            EndPaint(hwnd, &ps);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn parse_bench_arg(args: &[String]) -> Option<Result<String, &'static str>> {
    let mut i = 1usize;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--bench" {
            return match args.get(i + 1) {
                Some(folder) if !folder.starts_with("--") && !folder.trim().is_empty() => {
                    Some(Ok(folder.clone()))
                }
                _ => Some(Err("Usage: crabb.exe --bench <folder>")),
            };
        }
        if let Some(rest) = a.strip_prefix("--bench=") {
            if !rest.trim().is_empty() {
                return Some(Ok(rest.trim().to_string()));
            }
            return Some(Err("Usage: crabb.exe --bench <folder>"));
        }
        i += 1;
    }
    None
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(bench_req) = parse_bench_arg(&args) {
        let code = match bench_req {
            Ok(folder) => diag::run_bench(std::path::Path::new(&folder)),
            Err(usage) => {
                win32::CliStdout::open().write_line(usage);
                1
            }
        };
        std::process::exit(code);
    }

    unsafe {
        SetProcessDpiAwarenessContext(-4);

        let mutex_name = wide("Local\\CrabbNativeHudSingleton");
        let mutex = CreateMutexW(null_mut(), 0, mutex_name.as_ptr());
        if mutex == 0 || GetLastError() == ERROR_ALREADY_EXISTS {
            let class_name = wide("CrabbNativeHudClass");
            let existing = FindWindowW(class_name.as_ptr(), null());
            if existing != 0 {
                PostMessageW(existing, WM_TRAY, 0, WM_LBUTTONDBLCLK as isize);
            }
            if mutex != 0 {
                CloseHandle(mutex);
            }
            return;
        }

        let mut gdiplus_token: usize = 0;
        let startup_input = GdiplusStartupInput {
            GdiplusVersion: 1,
            DebugEventCallback: 0,
            SuppressBackgroundThread: 0,
            SuppressExternalCodecs: 0,
        };
        if GdiplusStartup(&mut gdiplus_token, &startup_input, null_mut()) != 0 {
            CloseHandle(mutex);
            return;
        }

        let h_instance = GetModuleHandleW(null());
        let class_name = wide("CrabbNativeHudClass");
        let window_title = wide("Crabb Native HUD");

        let arrow_cursor = LoadCursorW(0, 32512 as *const u16);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: h_instance,
            hIcon: 0,
            hCursor: arrow_cursor,
            hbrBackground: 0,
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: 0,
        };
        if RegisterClassExW(&wc) == 0 {
            GdiplusShutdown(gdiplus_token);
            CloseHandle(mutex);
            return;
        }

        let mut work_area = RECT::default();
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            &mut work_area as *mut RECT as *mut c_void,
            0,
        );

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE
                | WS_EX_TRANSPARENT
                | WS_EX_LAYERED,
            class_name.as_ptr(),
            window_title.as_ptr(),
            WS_POPUP,
            0,
            0,
            420,
            48,
            0,
            0,
            h_instance,
            null_mut(),
        );
        if hwnd == 0 {
            GdiplusShutdown(gdiplus_token);
            CloseHandle(mutex);
            return;
        }

        HUD_HWND.store(hwnd, Ordering::Relaxed);

        let dpi = GetDpiForWindow(hwnd);
        let dpi_scale = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };
        let width = (260.0 * dpi_scale).round() as i32;
        let height = (48.0 * dpi_scale).round() as i32;
        let margin_bottom = (28.0 * dpi_scale).round() as i32;
        let x = work_area.left + ((work_area.right - work_area.left) - width) / 2;
        let y = work_area.bottom - height - margin_bottom;

        SetWindowPos(hwnd, HWND_TOPMOST, x, y, width, height, SWP_NOACTIVATE);

        let blur_class_name = wide("CrabbScreenBlurClass");
        let blur_title = wide("Crabb Screen Blur");
        let arrow_cursor = LoadCursorW(0, 32512 as *const u16);
        let blur_wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(blur_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: h_instance,
            hIcon: 0,
            hCursor: arrow_cursor,
            hbrBackground: 0,
            lpszMenuName: null(),
            lpszClassName: blur_class_name.as_ptr(),
            hIconSm: 0,
        };
        let blur_hwnd = if RegisterClassExW(&blur_wc) != 0 {
            let vr = virtual_screen_rect();
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
                blur_class_name.as_ptr(),
                blur_title.as_ptr(),
                WS_POPUP,
                vr.left,
                vr.top,
                (vr.right - vr.left).max(1),
                (vr.bottom - vr.top).max(1),
                0,
                0,
                h_instance,
                null_mut(),
            )
        } else {
            0
        };

        let tray_icon = create_tray_icon();
        let mut nid = std::mem::zeroed::<NOTIFYICONDATAW>();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = tray_icon;
        let tip = wide("Crabb — Local Dictation (Right Alt / Ctrl+Shift+Space)");
        let copy_len = tip.len().min(nid.szTip.len());
        nid.szTip[..copy_len].copy_from_slice(&tip[..copy_len]);
        Shell_NotifyIconW(NIM_ADD, &nid);

        let cfg = AppConfig::load();
        sync_hotkey_bindings(&cfg);
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, keyboard_hook, h_instance, 0);
        let asr = AsrWorker::spawn_with_config(hwnd, WM_ASR_RESULT, &cfg);
        let lock_default = cfg.lock_focus;

        APP.with(|cell| {
            *cell.borrow_mut() = Some(AppContext {
                hwnd,
                blur_hwnd,
                blur_active: false,
                work_area,
                logical_width: 260.0,
                width,
                height,
                dpi_scale,
                state: HudState::new(),
                renderer: HudRenderer::new(dpi_scale),
                mic: MicRecorder::new_with_config(&cfg),
                asr,
                config: cfg,
                model_ready: false,
                model_name: String::new(),
                vad_active: false,
                active_utterance_id: 0,
                jfk_test_uid: 0,
                toggle_mode: false,
                active_mode: DictationMode::Polished,
                ptt_pressed_at: None,
                ptt_pending_latch: false,
                pending_edit: None,
                lock_focus: lock_default,
                target_hwnd: 0,
                last_transcript: String::new(),
                tray_icon,
            });
        });

        with_app(|ctx| {
            enter_phase(ctx, HudPhase::Transcribing, "Loading local ASR...", "BOOT", 0);
        });

        let mut msg = std::mem::zeroed::<MSG>();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        if hook != 0 {
            UnhookWindowsHookEx(hook);
        }
        APP.with(|cell| {
            *cell.borrow_mut() = None;
        });
        GdiplusShutdown(gdiplus_token);
        CloseHandle(mutex);
    }
}
