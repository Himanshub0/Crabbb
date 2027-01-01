#![allow(non_snake_case, dead_code)]

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

use crate::audio::{enumerate_capture_devices, AudioDeviceInfo};
use crate::config::{
    candidate_roots, crabb_data_dir, discover_models, load_rule_text_file, now_unix_ms,
    read_tzf_langs, save_rule_text_file, select_auto_model, sync_windows_startup, AppConfig,
    DiscoveredModel,
};
use crate::diag::{clear_diag_dumps, diag_dir_path};
use crate::downloader::{
    cancel_active_download, current_download_state, delete_installed_model, is_model_installed,
    start_model_download, DownloadState, MODEL_CATALOG,
};
use crate::history::{clear_history, filter_history, load_history, HistoryEntry};
use crate::hud::common_char_prefix;
use crate::injector;
use crate::rewrite::{delete_byok_api_key, has_byok_api_key, save_byok_api_key};
use crate::win32::*;

pub const WM_SETTINGS_JFK_RESULT: u32 = WM_APP + 20;
pub const WM_SETTINGS_ASR_STATUS: u32 = WM_APP + 21;
pub const WM_SETTINGS_DOWNLOAD_UPDATE: u32 = WM_APP + 22;
pub const WM_SETTINGS_SCRATCHPAD_LIVE: u32 = WM_APP + 23;
pub const WM_SETTINGS_SCRATCHPAD_FINAL: u32 = WM_APP + 24;

// Custom messages posted from Settings -> Main HUD window
pub const WM_APP_APPLY_CONFIG: u32 = WM_APP + 30;
pub const WM_APP_UNLOAD_NOW: u32 = WM_APP + 31;
pub const WM_APP_RUN_JFK_TEST: u32 = WM_APP + 32;

const TIMER_TELEMETRY: usize = 101;
const TIMER_RMS: usize = 102;
const TIMER_FEEDBACK: usize = 103;
const TIMER_RESET_ARM: usize = 104;
const TIMER_SCRATCHPAD_TYPE: usize = 105;

const ID_EDIT_VOCAB: isize = 201;
const ID_EDIT_DICT: isize = 202;
const ID_EDIT_SNIPPETS: isize = 203;
const ID_EDIT_HIST_SEARCH: isize = 204;
const ID_EDIT_SCRATCHPAD: isize = 205;
const ID_EDIT_BYOK_ENDPOINT: isize = 206;
const ID_EDIT_BYOK_KEY: isize = 207;

// Vintage Mechanical Typewriter Palette ("Enamel Chassis & Cotton Paper", COLORREF = 0x00BBGGRR)
const CLR_RAIL: u32 = 0x00_1B_1D_1F; // #1F1D1B enamel body
const CLR_RAIL_ACTIVE: u32 = 0x00_24_27_2B; // #2B2724 active rail keycap
const CLR_RAIL_HOVER: u32 = 0x00_20_22_25; // #252220 hovered rail row
const CLR_RAIL_BORDER: u32 = 0x00_2B_30_35; // #35302B rail right border
const CLR_RAIL_INACTIVE: u32 = 0x00_B8_C6_CF; // #CFC6B8 cream inactive labels
const CLR_PAPER: u32 = 0x00_E0_ED_F3; // #F3EDE0 cotton paper stock & active nav text
const CLR_PAPER_CARD: u32 = 0x00_EC_F6_FA; // #FAF6EC input/paper cards
const CLR_KEY_FACE: u32 = 0x00_EE_F6_FA; // #FAF6EE keycap face
const CLR_KEY_HOVER: u32 = 0x00_F5_FA_FC; // warm hover highlight
const CLR_KEY_MUTED: u32 = 0x00_DA_E4_EB; // dimmed keycap face
const CLR_KEY_SHADOW: u32 = 0x00_82_90_9A; // #9A9082 keycap bevel shadow
const CLR_HAIRLINE: u32 = 0x00_C0_CF_D8; // #D8CFC0 faint hairline
const CLR_INK: u32 = 0x00_18_1B_1E; // #1E1B18 primary ink
const CLR_INK_MUTED: u32 = 0x00_5C_66_6E; // #6E665C muted ink
const CLR_RIBBON_RED: u32 = 0x00_28_34_B4; // #B43428 ribbon red (nav pointer, EN ONLY, dirty APPLY)
const CLR_STAMP_GREEN: u32 = 0x00_3E_5A_2C; // #2C5A3E stamped green
const CLR_METER_AMBER: u32 = 0x00_14_69_B4; // #B46914 amber for 200-400 MB meter

static SETTINGS_HWND: AtomicIsize = AtomicIsize::new(0);
static SETTINGS_CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);

pub struct SettingsLaunchContext {
    pub hud_hwnd: HWND,
    pub config: AppConfig,
    pub model_loaded: Arc<AtomicBool>,
    pub asr_busy: Arc<AtomicBool>,
    pub idle_unload_secs: Arc<AtomicU64>,
    pub last_activity_unix_ms: Arc<AtomicU64>,
    pub live_rms_bits: Arc<AtomicU32>,
    pub mix_format: String,
    pub asr_engine_label: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    EngineRam = 0,
    AudioVad = 1,
    ControlsSafety = 2,
    WordsRules = 3,
    History = 4,
    Scratchpad = 5,
    Diagnostics = 6,
}

#[derive(Clone)]
enum HitAction {
    SelectTab(Tab),
    SetRamTier(&'static str),
    OpenModelMenu(RECT),
    SelectModel(String),
    OpenLanguageMenu(RECT),
    SelectLanguage(String),
    SetBeam(usize),
    DownloadModel(&'static str),
    CancelDownload,
    DeleteModel(&'static str),
    SetIdleUnload(u64),
    OpenMicMenu(RECT),
    ToggleWarmMic,
    StepHoldPause(i32),
    StepTogglePause(i32),
    RunJfkTest,
    SetPttKey(&'static str),
    SetRawPttKey(&'static str),
    ToggleDoubleTapLock,
    SetToggleKey(&'static str),
    SetPasteKey(&'static str),
    SetEditModeKey(&'static str),
    ToggleLockFocus,
    ToggleHudVisible,
    ToggleLivePreview,
    SetSendInputMax(usize),
    SetClipboardRestore(u32),
    ToggleStartWithWindows,
    ToggleByokEnabled,
    SaveByokKey,
    ClearByokKey,
    ToggleStripFillers,
    ToggleCollapseStutters,
    ToggleStripTags,
    ToggleSpokenPunctuation,
    OpenCrabbFolder,
    RefreshHistory,
    ClearHistory,
    CopyHistoryEntry(usize),
    CopyScratchpad,
    ClearScratchpad,
    InsertLastToScratchpad,
    ToggleDiagEnabled,
    OpenDiagFolder,
    ClearDiagDumps,
    CopyPcSpecs,
    ResetDefaultsClick,
    UnloadNow,
    ApplyChanges,
}

struct HitRect {
    rect: RECT,
    action: HitAction,
    disabled: bool,
}

struct PaperGrain {
    hbm: HBITMAP,
    br: isize,
}

impl PaperGrain {
    unsafe fn create() -> Self {
        const TILE: i32 = 128;
        let mut pixels = vec![0u32; (TILE * TILE) as usize];
        let mut seed: u32 = 0x9E37_79B9;
        for px in &mut pixels {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let jitter = ((seed % 7) as i32) - 3; // ±3 luminance jitter
            let r = (0xF3i32 + jitter).clamp(0, 255) as u32;
            let g = (0xEDi32 + jitter).clamp(0, 255) as u32;
            let b = (0xE0i32 + jitter).clamp(0, 255) as u32;
            *px = 0xFF00_0000 | (r << 16) | (g << 8) | b;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: TILE,
                biHeight: -TILE,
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
        let hbm = CreateDIBSection(0, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0);
        if hbm != 0 && !bits.is_null() {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u32, pixels.len());
        }
        let br = if hbm != 0 {
            CreatePatternBrush(hbm)
        } else {
            CreateSolidBrush(CLR_PAPER)
        };
        Self { hbm, br }
    }

    unsafe fn destroy(&mut self) {
        if self.br != 0 {
            DeleteObject(self.br);
            self.br = 0;
        }
        if self.hbm != 0 {
            DeleteObject(self.hbm);
            self.hbm = 0;
        }
    }
}

struct WindowIcons {
    big: HICON,
    small: HICON,
}

impl WindowIcons {
    unsafe fn load_or_create() -> Self {
        let mut ico_path: Option<PathBuf> = None;
        let mut search_dirs: Vec<PathBuf> = Vec::new();
        if let Some(d) = crabb_data_dir() {
            search_dirs.push(d);
        }
        search_dirs.extend(candidate_roots());
        for root in search_dirs {
            for rel in ["crabb.ico", "assets\\crabb.ico", "native\\assets\\crabb.ico", "assets\\icon.ico"] {
                let p = root.join(rel);
                if p.is_file() {
                    ico_path = Some(p);
                    break;
                }
            }
            if ico_path.is_some() {
                break;
            }
        }

        let (big, small) = if let Some(p) = ico_path {
            let pw = wide(&p.to_string_lossy());
            let b = LoadImageW(0, pw.as_ptr(), IMAGE_ICON, 32, 32, LR_LOADFROMFILE);
            let s = LoadImageW(0, pw.as_ptr(), IMAGE_ICON, 16, 16, LR_LOADFROMFILE);
            (
                if b != 0 { b } else { create_crabb_icon(32) },
                if s != 0 { s } else { create_crabb_icon(16) },
            )
        } else {
            (create_crabb_icon(32), create_crabb_icon(16))
        };
        Self { big, small }
    }

    unsafe fn destroy(&mut self) {
        if self.big != 0 {
            DestroyIcon(self.big);
            self.big = 0;
        }
        if self.small != 0 {
            DestroyIcon(self.small);
            self.small = 0;
        }
    }
}

struct LoadedFonts {
    handles: Vec<HANDLE>,
    display_face: String,
    body_face: String,
}

impl LoadedFonts {
    unsafe fn load() -> Self {
        let mut handles = Vec::new();
        let mut has_special_elite = false;
        let mut has_courier_prime = false;

        let mut roots: Vec<PathBuf> = Vec::new();
        if let Some(d) = crabb_data_dir() {
            roots.push(d);
        }
        roots.extend(candidate_roots());

        let mut try_load_ttf = |path: &PathBuf| -> bool {
            if !path.is_file() {
                return false;
            }
            let Ok(mut bytes) = std::fs::read(path) else {
                return false;
            };
            let mut count: DWORD = 0;
            let h = AddFontMemResourceEx(
                bytes.as_mut_ptr() as *mut c_void,
                bytes.len() as DWORD,
                null_mut(),
                &mut count,
            );
            if h != 0 && count > 0 {
                handles.push(h);
                true
            } else {
                false
            }
        };

        for root in roots {
            for sub in ["", "assets", "assets\\fonts", "fonts", "native\\assets", "native\\assets\\fonts"] {
                let dir = if sub.is_empty() {
                    root.clone()
                } else {
                    root.join(sub)
                };
                if !dir.is_dir() {
                    continue;
                }
                if !has_special_elite {
                    for name in ["SpecialElite-Regular.ttf", "SpecialElite.ttf", "Special Elite.ttf"] {
                        if try_load_ttf(&dir.join(name)) {
                            has_special_elite = true;
                            break;
                        }
                    }
                }
                if !has_courier_prime {
                    for name in ["CourierPrime-Regular.ttf", "CourierPrime.ttf", "Courier Prime.ttf"] {
                        if try_load_ttf(&dir.join(name)) {
                            has_courier_prime = true;
                        }
                    }
                    for name in ["CourierPrime-Bold.ttf", "Courier Prime Bold.ttf"] {
                        let _ = try_load_ttf(&dir.join(name));
                    }
                }
            }
            if has_special_elite && has_courier_prime {
                break;
            }
        }

        let body_face = if has_courier_prime {
            "Courier Prime".to_string()
        } else {
            "Courier New".to_string()
        };
        let display_face = if has_special_elite {
            "Special Elite".to_string()
        } else {
            body_face.clone()
        };

        Self {
            handles,
            display_face,
            body_face,
        }
    }

    unsafe fn unload(&mut self) {
        for h in self.handles.drain(..) {
            if h != 0 {
                RemoveFontMemResourceEx(h);
            }
        }
    }
}

struct GdiCache {
    fonts_mem: LoadedFonts,
    br_rail: isize,
    br_rail_active: isize,
    br_rail_hover: isize,
    br_paper_solid: isize,
    br_paper_card: isize,
    br_key_face: isize,
    br_key_hover: isize,
    br_key_muted: isize,
    br_key_shadow: isize,
    br_hairline: isize,
    br_ink: isize,
    br_ribbon_red: isize,
    br_stamp_green: isize,
    br_meter_amber: isize,
    pen_rail_border: isize,
    pen_hairline: isize,
    pen_dot: isize,
    pen_ink: isize,
    pen_muted: isize,
    pen_red: isize,
    pen_green: isize,
    pen_amber: isize,
    font_title: isize,
    font_nav: isize,
    font_nav_bold: isize,
    font_label: isize,
    font_key: isize,
    font_body: isize,
    font_small: isize,
    font_stamp: isize,
    font_mono: isize,
}

impl GdiCache {
    unsafe fn new(s: f32) -> Self {
        let fonts_mem = LoadedFonts::load();
        let mk_font = |face: &str, px: i32, weight: i32| -> isize {
            let f = wide(face);
            CreateFontW(
                -(px as f32 * s).round() as i32,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                1,
                0,
                0,
                5, // CLEARTYPE_QUALITY
                0,
                f.as_ptr(),
            )
        };
        let disp = fonts_mem.display_face.as_str();
        let body = fonts_mem.body_face.as_str();

        Self {
            br_rail: CreateSolidBrush(CLR_RAIL),
            br_rail_active: CreateSolidBrush(CLR_RAIL_ACTIVE),
            br_rail_hover: CreateSolidBrush(CLR_RAIL_HOVER),
            br_paper_solid: CreateSolidBrush(CLR_PAPER),
            br_paper_card: CreateSolidBrush(CLR_PAPER_CARD),
            br_key_face: CreateSolidBrush(CLR_KEY_FACE),
            br_key_hover: CreateSolidBrush(CLR_KEY_HOVER),
            br_key_muted: CreateSolidBrush(CLR_KEY_MUTED),
            br_key_shadow: CreateSolidBrush(CLR_KEY_SHADOW),
            br_hairline: CreateSolidBrush(CLR_HAIRLINE),
            br_ink: CreateSolidBrush(CLR_INK),
            br_ribbon_red: CreateSolidBrush(CLR_RIBBON_RED),
            br_stamp_green: CreateSolidBrush(CLR_STAMP_GREEN),
            br_meter_amber: CreateSolidBrush(CLR_METER_AMBER),
            pen_rail_border: CreatePen(PS_SOLID, 1, CLR_RAIL_BORDER),
            pen_hairline: CreatePen(PS_SOLID, 1, CLR_HAIRLINE),
            pen_dot: CreatePen(PS_DOT, 1, CLR_KEY_SHADOW),
            pen_ink: CreatePen(PS_SOLID, 1, CLR_INK),
            pen_muted: CreatePen(PS_SOLID, 1, CLR_KEY_SHADOW),
            pen_red: CreatePen(PS_SOLID, 1, CLR_RIBBON_RED),
            pen_green: CreatePen(PS_SOLID, 1, CLR_STAMP_GREEN),
            pen_amber: CreatePen(PS_SOLID, 1, CLR_METER_AMBER),
            font_title: mk_font(disp, 17, 700),
            font_nav: mk_font(body, 13, 400),
            font_nav_bold: mk_font(body, 13, 700),
            font_label: mk_font(body, 12, 700),
            font_key: mk_font(body, 11, 700),
            font_body: mk_font(body, 12, 400),
            font_small: mk_font(body, 11, 400),
            font_stamp: mk_font(body, 10, 700),
            font_mono: mk_font(body, 11, 400),
            fonts_mem,
        }
    }

    unsafe fn destroy(&mut self) {
        for h in [
            self.br_rail,
            self.br_rail_active,
            self.br_rail_hover,
            self.br_paper_solid,
            self.br_paper_card,
            self.br_key_face,
            self.br_key_hover,
            self.br_key_muted,
            self.br_key_shadow,
            self.br_hairline,
            self.br_ink,
            self.br_ribbon_red,
            self.br_stamp_green,
            self.br_meter_amber,
            self.pen_rail_border,
            self.pen_hairline,
            self.pen_dot,
            self.pen_ink,
            self.pen_muted,
            self.pen_red,
            self.pen_green,
            self.pen_amber,
            self.font_title,
            self.font_nav,
            self.font_nav_bold,
            self.font_label,
            self.font_key,
            self.font_body,
            self.font_small,
            self.font_stamp,
            self.font_mono,
        ] {
            if h != 0 {
                DeleteObject(h);
            }
        }
        self.fonts_mem.unload();
    }
}

struct SettingsState {
    hwnd: HWND,
    hud_hwnd: HWND,
    dpi_scale: f32,
    tab: Tab,
    scroll_y: i32,
    max_scroll_y: i32,
    saved_cfg: AppConfig,
    draft_cfg: AppConfig,
    vocab_saved: String,
    dict_saved: String,
    snippets_saved: String,
    scratchpad_saved: String,
    scratchpad_base_text: String,
    scratchpad_target_text: String,
    scratchpad_revealed_chars: usize,
    scratchpad_type_started: std::time::Instant,
    scratchpad_typing_live: bool,
    edit_vocab: HWND,
    edit_dict: HWND,
    edit_snippets: HWND,
    edit_hist_search: HWND,
    edit_scratchpad: HWND,
    edit_byok_endpoint: HWND,
    edit_byok_key: HWND,
    hist_search_query: String,
    history_entries: Vec<HistoryEntry>,
    byok_key_present: bool,
    byok_status: String,
    model_dl_status: String,
    models: Vec<DiscoveredModel>,
    mic_devices: Vec<AudioDeviceInfo>,
    model_loaded: Arc<AtomicBool>,
    asr_busy: Arc<AtomicBool>,
    idle_unload_secs: Arc<AtomicU64>,
    last_activity_unix_ms: Arc<AtomicU64>,
    live_rms_bits: Arc<AtomicU32>,
    mix_format: String,
    asr_engine_label: String,
    jfk_status: String,
    diag_status: String,
    apply_feedback: Option<(bool, String)>,
    reset_armed: bool,
    pc_specs: crate::speccheck::PcSpecs,
    words_edit_rects: [RECT; 3],
    hist_search_rect: RECT,
    scratchpad_rect: RECT,
    byok_endpoint_rect: RECT,
    byok_key_rect: RECT,
    gdi: GdiCache,
    hits: Vec<HitRect>,
    hover_idx: Option<usize>,
    rules_dirty: bool,
}

impl SettingsState {
    fn is_dirty(&self) -> bool {
        self.draft_cfg != self.saved_cfg || self.rules_dirty
    }

    fn save_scratchpad_if_changed(&mut self) {
        let cur = unsafe { read_hwnd_text(self.edit_scratchpad) };
        if cur != self.scratchpad_saved {
            if save_rule_text_file("scratchpad.md", &cur).is_ok() {
                self.scratchpad_saved = cur;
            }
        }
    }

    fn mark_rules_dirty(&mut self) {
        let v = unsafe { read_hwnd_text(self.edit_vocab) };
        let d = unsafe { read_hwnd_text(self.edit_dict) };
        let s = unsafe { read_hwnd_text(self.edit_snippets) };
        self.rules_dirty = v != self.vocab_saved || d != self.dict_saved || s != self.snippets_saved;
    }

    fn apply_and_save(&mut self) -> Result<(), String> {
        let v = unsafe { read_hwnd_text(self.edit_vocab) };
        let d = unsafe { read_hwnd_text(self.edit_dict) };
        let s = unsafe { read_hwnd_text(self.edit_snippets) };
        let ep = unsafe { read_hwnd_text(self.edit_byok_endpoint) };
        if !ep.trim().is_empty() {
            self.draft_cfg.byok_endpoint = ep.trim().to_string();
        }
        self.save_scratchpad_if_changed();

        if v != self.vocab_saved {
            save_rule_text_file("vocab.txt", &v)?;
            self.vocab_saved = v;
        }
        if d != self.dict_saved {
            save_rule_text_file("dictionary.txt", &d)?;
            self.dict_saved = d;
        }
        if s != self.snippets_saved {
            save_rule_text_file("snippets.txt", &s)?;
            self.snippets_saved = s;
        }
        self.rules_dirty = false;

        if self.draft_cfg.start_with_windows != self.saved_cfg.start_with_windows {
            let _ = sync_windows_startup(self.draft_cfg.start_with_windows);
        }

        self.draft_cfg.save()?;
        self.saved_cfg = self.draft_cfg.clone();

        if let Ok(mut g) = PENDING_APPLIED_CONFIG.lock() {
            *g = Some(self.saved_cfg.clone());
        }
        unsafe {
            PostMessageW(self.hud_hwnd, WM_APP_APPLY_CONFIG, 0, 0);
        }
        Ok(())
    }
}

static PENDING_APPLIED_CONFIG: std::sync::Mutex<Option<AppConfig>> = std::sync::Mutex::new(None);
static PENDING_JFK_RESULT: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
static PENDING_SCRATCHPAD_TEXT: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn is_scratchpad_target(target_hwnd: HWND) -> bool {
    let sh = SETTINGS_HWND.load(Ordering::Acquire);
    if sh == 0 || unsafe { IsWindow(sh) } == 0 {
        return false;
    }
    with_settings(|st| {
        st.tab == Tab::Scratchpad
            && (target_hwnd == sh || target_hwnd == st.edit_scratchpad)
    })
    .unwrap_or(false)
}

pub fn post_scratchpad_live_text(text: String) {
    let hwnd = SETTINGS_HWND.load(Ordering::Acquire);
    if hwnd == 0 {
        return;
    }
    if let Ok(mut g) = PENDING_SCRATCHPAD_TEXT.lock() {
        *g = Some(text);
    }
    unsafe {
        PostMessageW(hwnd, WM_SETTINGS_SCRATCHPAD_LIVE, 0, 0);
    }
}

pub fn post_scratchpad_final_text(text: String) {
    let hwnd = SETTINGS_HWND.load(Ordering::Acquire);
    if hwnd == 0 {
        return;
    }
    if let Ok(mut g) = PENDING_SCRATCHPAD_TEXT.lock() {
        *g = Some(text);
    }
    unsafe {
        PostMessageW(hwnd, WM_SETTINGS_SCRATCHPAD_FINAL, 0, 0);
    }
}

pub fn take_pending_applied_config() -> Option<AppConfig> {
    PENDING_APPLIED_CONFIG.lock().ok().and_then(|mut g| g.take())
}

pub fn post_jfk_result_to_settings(msg: String) {
    let hwnd = SETTINGS_HWND.load(Ordering::Acquire);
    if hwnd == 0 {
        return;
    }
    if let Ok(mut g) = PENDING_JFK_RESULT.lock() {
        *g = Some(msg);
    }
    unsafe {
        PostMessageW(hwnd, WM_SETTINGS_JFK_RESULT, 0, 0);
    }
}

pub fn post_download_update_to_settings() {
    let hwnd = SETTINGS_HWND.load(Ordering::Acquire);
    if hwnd != 0 {
        unsafe {
            PostMessageW(hwnd, WM_SETTINGS_DOWNLOAD_UPDATE, 0, 0);
        }
    }
}

thread_local! {
    static SETTINGS_STATE: RefCell<Option<SettingsState>> = const { RefCell::new(None) };
    static PAPER_GRAIN: RefCell<Option<PaperGrain>> = const { RefCell::new(None) };
    static WINDOW_ICONS: RefCell<Option<WindowIcons>> = const { RefCell::new(None) };
}

fn with_settings<F: FnOnce(&mut SettingsState) -> R, R>(f: F) -> Option<R> {
    SETTINGS_STATE.with(|cell| cell.borrow_mut().as_mut().map(f))
}

fn resolved_model_name(cfg: &AppConfig, models: &[DiscoveredModel]) -> String {
    if cfg.model.eq_ignore_ascii_case("auto") {
        select_auto_model(cfg.effective_ram_tier(), models)
            .unwrap_or_else(|| "en-es-it-pt.tzf".to_string())
    } else {
        cfg.model.clone()
    }
}

fn active_pack_langs(cfg: &AppConfig, models: &[DiscoveredModel]) -> Vec<String> {
    let target = resolved_model_name(cfg, models);
    if let Some(m) = models.iter().find(|m| m.name.eq_ignore_ascii_case(&target)) {
        if !m.langs.is_empty() {
            return m.langs.clone();
        }
    }
    let custom = PathBuf::from(&target);
    if custom.is_file() {
        let langs = read_tzf_langs(&custom);
        if !langs.is_empty() {
            return langs;
        }
    }
    vec!["en".to_string()]
}

fn sync_lang_for_active_pack(cfg: &mut AppConfig, models: &[DiscoveredModel]) {
    let langs = active_pack_langs(cfg, models);
    if langs.is_empty() {
        return;
    }
    let supported = langs
        .iter()
        .any(|c| crate::asr::resolve_pack_language(&[c.as_str()], &cfg.language) == *c && c.split(['-', '_']).next().unwrap_or(c).eq_ignore_ascii_case(cfg.language.split(['-', '_']).next().unwrap_or(&cfg.language)));
    if !supported {
        cfg.language = langs[0].clone();
    }
}

unsafe fn set_typewriter_window_chrome(hwnd: HWND) {
    let dark: BOOL = 0; // Off for light cotton paper titlebar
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
    let border = CLR_RAIL_BORDER;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_BORDER_COLOR,
        &border as *const u32 as *const c_void,
        std::mem::size_of::<u32>() as u32,
    );
}

pub fn open_or_focus_settings(ctx: SettingsLaunchContext) {
    let existing = SETTINGS_HWND.load(Ordering::Acquire);
    if existing != 0 {
        if unsafe { IsWindow(existing) != 0 } {
            unsafe {
                ShowWindow(existing, SW_RESTORE);
                SetForegroundWindow(existing);
            }
            return;
        }
        SETTINGS_HWND.store(0, Ordering::Release);
    }

    unsafe {
        let h_inst = GetModuleHandleW(null());
        let cls_name = wide("CrabbControlDeckClass");
        if !SETTINGS_CLASS_REGISTERED.swap(true, Ordering::AcqRel) {
            let arrow = LoadCursorW(0, 32512 as *const u16);
            let app_icon = create_tray_icon();
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: Some(settings_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: h_inst,
                hIcon: app_icon,
                hCursor: arrow,
                hbrBackground: 0,
                lpszMenuName: null(),
                lpszClassName: cls_name.as_ptr(),
                hIconSm: app_icon,
            };
            RegisterClassExW(&wc);
        }

        let title = wide("Crabb — Control Deck");
        let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
        let hwnd = CreateWindowExW(
            0,
            cls_name.as_ptr(),
            title.as_ptr(),
            style,
            100,
            100,
            820,
            564,
            0,
            0,
            h_inst,
            null_mut(),
        );
        if hwnd == 0 {
            return;
        }
        SETTINGS_HWND.store(hwnd, Ordering::Release);

        let dpi = GetDpiForWindow(hwnd);
        let s = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };
        let w = (820.0 * s).round() as i32;
        let h = (564.0 * s).round() as i32;

        let mut wa = RECT::default();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut wa as *mut RECT as *mut c_void, 0);
        let x = wa.left + ((wa.right - wa.left) - w) / 2;
        let y = wa.top + ((wa.bottom - wa.top) - h) / 2;
        SetWindowPos(hwnd, 0, x, y, w, h, 0);
        set_typewriter_window_chrome(hwnd);

        let gdi = GdiCache::new(s);
        let edit_cls = wide("EDIT");
        let mk_edit = |id: isize, initial: &str, extra_style: u32| -> HWND {
            let txt = wide(&initial.replace('\n', "\r\n"));
            let eh = CreateWindowExW(
                0,
                edit_cls.as_ptr(),
                txt.as_ptr(),
                WS_CHILD | WS_TABSTOP | ES_LEFT | extra_style,
                0,
                0,
                100,
                80,
                hwnd,
                id,
                h_inst,
                null_mut(),
            );
            SendMessageW(eh, WM_SETFONT, gdi.font_mono as usize, 1);
            eh
        };

        let multi_style = WS_VSCROLL | ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN;
        let single_style = ES_AUTOHSCROLL;

        let vocab_txt = load_rule_text_file("vocab.txt");
        let dict_txt = load_rule_text_file("dictionary.txt");
        let snippets_txt = load_rule_text_file("snippets.txt");
        let scratch_txt = load_rule_text_file("scratchpad.md");

        let edit_vocab = mk_edit(ID_EDIT_VOCAB, &vocab_txt, multi_style);
        let edit_dict = mk_edit(ID_EDIT_DICT, &dict_txt, multi_style);
        let edit_snippets = mk_edit(ID_EDIT_SNIPPETS, &snippets_txt, multi_style);
        let edit_hist_search = mk_edit(ID_EDIT_HIST_SEARCH, "", single_style);
        let edit_scratchpad = mk_edit(ID_EDIT_SCRATCHPAD, &scratch_txt, multi_style);
        let edit_byok_endpoint = mk_edit(ID_EDIT_BYOK_ENDPOINT, &ctx.config.byok_endpoint, single_style);
        let edit_byok_key = mk_edit(ID_EDIT_BYOK_KEY, "", single_style | ES_PASSWORD as u32);

        let models = discover_models();
        let mic_devices = enumerate_capture_devices();
        let history_entries = load_history();
        let byok_key_present = has_byok_api_key();

        SETTINGS_STATE.with(|cell| {
            *cell.borrow_mut() = Some(SettingsState {
                hwnd,
                hud_hwnd: ctx.hud_hwnd,
                dpi_scale: s,
                tab: Tab::EngineRam,
                scroll_y: 0,
                max_scroll_y: 0,
                saved_cfg: ctx.config.clone(),
                draft_cfg: ctx.config,
                vocab_saved: vocab_txt,
                dict_saved: dict_txt,
                snippets_saved: snippets_txt,
                scratchpad_saved: scratch_txt,
                scratchpad_base_text: String::new(),
                scratchpad_target_text: String::new(),
                scratchpad_revealed_chars: 0,
                scratchpad_type_started: std::time::Instant::now(),
                scratchpad_typing_live: false,
                edit_vocab,
                edit_dict,
                edit_snippets,
                edit_hist_search,
                edit_scratchpad,
                edit_byok_endpoint,
                edit_byok_key,
                hist_search_query: String::new(),
                history_entries,
                byok_key_present,
                byok_status: String::new(),
                model_dl_status: String::new(),
                models,
                mic_devices,
                model_loaded: ctx.model_loaded,
                asr_busy: ctx.asr_busy,
                idle_unload_secs: ctx.idle_unload_secs,
                last_activity_unix_ms: ctx.last_activity_unix_ms,
                live_rms_bits: ctx.live_rms_bits,
                mix_format: ctx.mix_format,
                asr_engine_label: ctx.asr_engine_label,
                jfk_status: String::new(),
                diag_status: String::new(),
                apply_feedback: None,
                reset_armed: false,
                pc_specs: crate::speccheck::PcSpecs::collect(),
                words_edit_rects: [RECT::default(); 3],
                hist_search_rect: RECT::default(),
                scratchpad_rect: RECT::default(),
                byok_endpoint_rect: RECT::default(),
                byok_key_rect: RECT::default(),
                gdi,
                hits: Vec::new(),
                hover_idx: None,
                rules_dirty: false,
            });
        });

        SetTimer(hwnd, TIMER_TELEMETRY, 1000, null());
        SetTimer(hwnd, TIMER_RMS, 100, null());
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe fn read_hwnd_text(hwnd: HWND) -> String {
    if hwnd == 0 {
        return String::new();
    }
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if copied <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..copied as usize]).replace("\r\n", "\n")
}

unsafe fn set_hwnd_text(hwnd: HWND, text: &str) {
    if hwnd != 0 {
        let normalized = text.replace('\n', "\r\n");
        let w = wide(&normalized);
        SetWindowTextW(hwnd, w.as_ptr());
    }
}

#[derive(Clone, Copy)]
struct EditPlacement {
    tab: Tab,
    dpi_scale: f32,
    words: [(HWND, RECT); 3],
    hist_search: (HWND, RECT),
    scratchpad: (HWND, RECT),
    byok_endpoint: (HWND, RECT),
    byok_key: (HWND, RECT),
}

impl SettingsState {
    fn edit_placement(&self) -> EditPlacement {
        EditPlacement {
            tab: self.tab,
            dpi_scale: self.dpi_scale,
            words: [
                (self.edit_vocab, self.words_edit_rects[0]),
                (self.edit_dict, self.words_edit_rects[1]),
                (self.edit_snippets, self.words_edit_rects[2]),
            ],
            hist_search: (self.edit_hist_search, self.hist_search_rect),
            scratchpad: (self.edit_scratchpad, self.scratchpad_rect),
            byok_endpoint: (self.edit_byok_endpoint, self.byok_endpoint_rect),
            byok_key: (self.edit_byok_key, self.byok_key_rect),
        }
    }
}

/// Synchronizes child EDIT control bounds and visibility *outside* `SETTINGS_STATE.borrow_mut()`
/// so synchronous Win32 notifications (`WM_CTLCOLOREDIT`, `WM_SHOWWINDOW`) never re-enter `RefCell`.
fn sync_edit_children_visibility_raw(p: EditPlacement, rc: &RECT) {
    let s = p.dpi_scale;
    let footer_h = (52.0 * s).round() as i32;
    let content_bottom = rc.bottom - footer_h;
    let min_visible_h = (16.0 * s).round() as i32;

    let place_one = |eh: HWND, r: RECT, active: bool| unsafe {
        if eh == 0 {
            return;
        }
        if !active || r.right <= r.left {
            ShowWindow(eh, SW_HIDE);
            return;
        }
        let top = r.top.max(0);
        let bottom = r.bottom.min(content_bottom - 1);
        if bottom - top < min_visible_h {
            ShowWindow(eh, SW_HIDE);
        } else {
            SetWindowPos(
                eh,
                0,
                r.left,
                top,
                r.right - r.left,
                bottom - top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            ShowWindow(eh, SW_SHOW);
        }
    };

    for (eh, r) in p.words {
        place_one(eh, r, p.tab == Tab::WordsRules);
    }
    place_one(p.hist_search.0, p.hist_search.1, p.tab == Tab::History);
    place_one(p.scratchpad.0, p.scratchpad.1, p.tab == Tab::Scratchpad);
    place_one(
        p.byok_endpoint.0,
        p.byok_endpoint.1,
        p.tab == Tab::ControlsSafety,
    );
    place_one(
        p.byok_key.0,
        p.byok_key.1,
        p.tab == Tab::ControlsSafety,
    );
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: UINT,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let grain = PaperGrain::create();
            PAPER_GRAIN.with(|c| *c.borrow_mut() = Some(grain));

            let icons = WindowIcons::load_or_create();
            SendMessageW(hwnd, WM_SETICON, ICON_BIG, icons.big);
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL, icons.small);
            WINDOW_ICONS.with(|c| *c.borrow_mut() = Some(icons));
            0
        }
        WM_ERASEBKGND => 1,
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            let hdc = wparam as HDC;
            let mut br = 0isize;
            with_settings(|st| {
                SetTextColor(hdc, CLR_INK);
                SetBkColor(hdc, CLR_PAPER_CARD);
                br = st.gdi.br_paper_card;
            });
            if br != 0 {
                return br;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_COMMAND => {
            let id = (wparam & 0xFFFF) as isize;
            let code = ((wparam >> 16) & 0xFFFF) as u32;
            if code == 0x0300 {
                if matches!(id, ID_EDIT_VOCAB | ID_EDIT_DICT | ID_EDIT_SNIPPETS) {
                    with_settings(|st| {
                        st.mark_rules_dirty();
                    });
                    InvalidateRect(hwnd, null(), 0);
                } else if id == ID_EDIT_HIST_SEARCH {
                    let q = read_hwnd_text(
                        with_settings(|st| st.edit_hist_search).unwrap_or(0),
                    );
                    with_settings(|st| {
                        st.hist_search_query = q;
                        st.scroll_y = 0;
                    });
                    InvalidateRect(hwnd, null(), 0);
                } else if id == ID_EDIT_BYOK_ENDPOINT {
                    let ep = read_hwnd_text(
                        with_settings(|st| st.edit_byok_endpoint).unwrap_or(0),
                    );
                    with_settings(|st| {
                        st.draft_cfg.byok_endpoint = ep.trim().to_string();
                    });
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            0
        }
        WM_TIMER => {
            if wparam == TIMER_TELEMETRY {
                InvalidateRect(hwnd, null(), 0);
            } else if wparam == TIMER_RMS {
                let on_audio = with_settings(|st| st.tab == Tab::AudioVad).unwrap_or(false);
                if on_audio {
                    InvalidateRect(hwnd, null(), 0);
                }
            } else if wparam == TIMER_FEEDBACK {
                KillTimer(hwnd, TIMER_FEEDBACK);
                with_settings(|st| {
                    if matches!(&st.apply_feedback, Some((false, _))) {
                        st.apply_feedback = None;
                    }
                });
                InvalidateRect(hwnd, null(), 0);
            } else if wparam == TIMER_RESET_ARM {
                KillTimer(hwnd, TIMER_RESET_ARM);
                with_settings(|st| {
                    st.reset_armed = false;
                });
                InvalidateRect(hwnd, null(), 0);
            } else if wparam == TIMER_SCRATCHPAD_TYPE {
                let tick = with_settings(|st| {
                    let total = st.scratchpad_target_text.chars().count();
                    let still_typing = st.scratchpad_revealed_chars < total;
                    if still_typing {
                        let remaining = total - st.scratchpad_revealed_chars;
                        let step = if remaining > 16 {
                            3
                        } else if remaining > 6 {
                            2
                        } else {
                            1
                        };
                        st.scratchpad_revealed_chars =
                            (st.scratchpad_revealed_chars + step).min(total);
                    }
                    let done = !st.scratchpad_typing_live && st.scratchpad_revealed_chars >= total;
                    let mut rendered = st.scratchpad_base_text.clone();
                    let revealed: String = st
                        .scratchpad_target_text
                        .chars()
                        .take(st.scratchpad_revealed_chars)
                        .collect();
                    rendered.push_str(&revealed);
                    if !done {
                        let blink_on =
                            (st.scratchpad_type_started.elapsed().as_millis() / 360) % 2 == 0;
                        if blink_on || st.scratchpad_revealed_chars < total {
                            rendered.push('_');
                        }
                    }
                    (st.edit_scratchpad, rendered, done)
                });

                if let Some((eh, rendered, done)) = tick {
                    set_hwnd_text(eh, &rendered);
                    let len = rendered.encode_utf16().count();
                    SendMessageW(eh, 0x00B1, len, len as isize); // EM_SETSEL
                    SendMessageW(eh, 0x00B7, 0, 0); // EM_SCROLLCARET
                    if done {
                        KillTimer(hwnd, TIMER_SCRATCHPAD_TYPE);
                        with_settings(|st| {
                            st.scratchpad_base_text.clear();
                            st.scratchpad_target_text.clear();
                            st.scratchpad_revealed_chars = 0;
                            st.save_scratchpad_if_changed();
                        });
                        InvalidateRect(hwnd, null(), 0);
                    }
                } else {
                    KillTimer(hwnd, TIMER_SCRATCHPAD_TYPE);
                }
            }
            0
        }
        WM_SETTINGS_SCRATCHPAD_LIVE => {
            if let Some(txt) = PENDING_SCRATCHPAD_TEXT.lock().ok().and_then(|mut g| g.take()) {
                with_settings(|st| {
                    if !st.scratchpad_typing_live && st.scratchpad_target_text.is_empty() {
                        let cur = unsafe { read_hwnd_text(st.edit_scratchpad) };
                        let sep = if cur.trim().is_empty() || cur.ends_with('\n') {
                            ""
                        } else {
                            "\n"
                        };
                        st.scratchpad_base_text = format!("{cur}{sep}");
                        st.scratchpad_revealed_chars = 0;
                        st.scratchpad_type_started = std::time::Instant::now();
                    } else {
                        let prefix = common_char_prefix(&st.scratchpad_target_text, &txt);
                        st.scratchpad_revealed_chars = st.scratchpad_revealed_chars.min(prefix);
                    }
                    st.scratchpad_typing_live = true;
                    st.scratchpad_target_text = txt;
                });
                SetTimer(hwnd, TIMER_SCRATCHPAD_TYPE, 14, null());
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_SETTINGS_SCRATCHPAD_FINAL => {
            if let Some(txt) = PENDING_SCRATCHPAD_TEXT.lock().ok().and_then(|mut g| g.take()) {
                let is_empty_flush = txt.is_empty();
                with_settings(|st| {
                    if is_empty_flush {
                        st.scratchpad_typing_live = false;
                        if st.scratchpad_target_text.is_empty() {
                            return;
                        }
                    } else if !st.scratchpad_typing_live && st.scratchpad_target_text.is_empty() {
                        let cur = unsafe { read_hwnd_text(st.edit_scratchpad) };
                        let sep = if cur.trim().is_empty() || cur.ends_with('\n') {
                            ""
                        } else {
                            "\n"
                        };
                        st.scratchpad_base_text = format!("{cur}{sep}");
                        st.scratchpad_revealed_chars = 0;
                        st.scratchpad_type_started = std::time::Instant::now();
                        st.scratchpad_target_text = txt;
                    } else {
                        let prefix = common_char_prefix(&st.scratchpad_target_text, &txt);
                        st.scratchpad_revealed_chars = st.scratchpad_revealed_chars.min(prefix);
                        st.scratchpad_target_text = txt;
                    }
                    st.scratchpad_typing_live = false;
                });
                SetTimer(hwnd, TIMER_SCRATCHPAD_TYPE, 14, null());
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_SETTINGS_JFK_RESULT => {
            if let Some(msg_txt) = PENDING_JFK_RESULT.lock().ok().and_then(|mut g| g.take()) {
                with_settings(|st| {
                    st.jfk_status = msg_txt;
                });
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_SETTINGS_DOWNLOAD_UPDATE => {
            with_settings(|st| {
                if matches!(current_download_state(), DownloadState::Completed(_)) {
                    st.models = discover_models();
                }
            });
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) & 0xFFFF) as i16 as i32;
            let mut rc = RECT::default();
            GetClientRect(hwnd, &mut rc);
            let placement = with_settings(|st| {
                st.scroll_y = (st.scroll_y - (delta / 3)).clamp(0, st.max_scroll_y);
                st.edit_placement()
            });
            if let Some(p) = placement {
                sync_edit_children_visibility_raw(p, &rc);
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_MOUSEMOVE => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let changed = with_settings(|st| {
                let next = st.hits.iter().position(|h| {
                    !h.disabled
                        && x >= h.rect.left
                        && x < h.rect.right
                        && y >= h.rect.top
                        && y < h.rect.bottom
                });
                if next != st.hover_idx {
                    st.hover_idx = next;
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
            if changed {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let action = with_settings(|st| {
                st.hits
                    .iter()
                    .find(|h| {
                        !h.disabled
                            && x >= h.rect.left
                            && x < h.rect.right
                            && y >= h.rect.top
                            && y < h.rect.bottom
                    })
                    .map(|h| h.action.clone())
            })
            .flatten();

            if let Some(act) = action {
                handle_hit_action(hwnd, act);
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_PAINT => {
            let mut ps = std::mem::zeroed::<PAINTSTRUCT>();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            GetClientRect(hwnd, &mut rc);
            let w = (rc.right - rc.left).max(1);
            let h = (rc.bottom - rc.top).max(1);

            let mem_dc = CreateCompatibleDC(hdc);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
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
            if mem_dc != 0 && hbm != 0 {
                let old_bm = SelectObject(mem_dc, hbm);
                let placement = with_settings(|st| {
                    paint_settings(mem_dc, &rc, st);
                    st.edit_placement()
                });
                BitBlt(hdc, 0, 0, w, h, mem_dc, 0, 0, SRCCOPY);
                SelectObject(mem_dc, old_bm);
                DeleteObject(hbm);
                DeleteDC(mem_dc);
                if let Some(p) = placement {
                    sync_edit_children_visibility_raw(p, &rc);
                }
            } else {
                if hbm != 0 {
                    DeleteObject(hbm);
                }
                if mem_dc != 0 {
                    DeleteDC(mem_dc);
                }
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_CLOSE => {
            with_settings(|st| st.save_scratchpad_if_changed());
            let dirty = with_settings(|st| st.is_dirty()).unwrap_or(false);
            if dirty {
                let msg_w = wide("You have unsaved configuration changes.\n\nSave changes before closing?");
                let cap_w = wide("Crabb — Control Deck");
                let res = MessageBoxW(
                    hwnd,
                    msg_w.as_ptr(),
                    cap_w.as_ptr(),
                    MB_YESNOCANCEL | MB_ICONQUESTION,
                );
                if res == IDCANCEL {
                    return 0;
                }
                if res == IDYES {
                    let _ = with_settings(|st| st.apply_and_save());
                }
            }
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_TELEMETRY);
            KillTimer(hwnd, TIMER_RMS);
            KillTimer(hwnd, TIMER_FEEDBACK);
            KillTimer(hwnd, TIMER_RESET_ARM);
            SETTINGS_HWND.store(0, Ordering::Release);
            SETTINGS_STATE.with(|cell| {
                if let Some(mut st) = cell.borrow_mut().take() {
                    st.gdi.destroy();
                }
            });
            PAPER_GRAIN.with(|c| {
                if let Some(mut g) = c.borrow_mut().take() {
                    g.destroy();
                }
            });
            WINDOW_ICONS.with(|c| {
                if let Some(mut ic) = c.borrow_mut().take() {
                    ic.destroy();
                }
            });
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn show_model_popup_menu(hwnd: HWND, anchor_rc: RECT) {
    let menu = CreatePopupMenu();
    if menu == 0 {
        return;
    }

    let mut items: Vec<String> = Vec::new();
    with_settings(|st| {
        let auto_resolved = select_auto_model(st.draft_cfg.effective_ram_tier(), &st.models)
            .unwrap_or_else(|| "en-es-it-pt.tzf".to_string());
        let auto_lbl = format!("Auto  ({auto_resolved})");
        let auto_w = wide(&auto_lbl);
        let auto_flags = if st.draft_cfg.model.eq_ignore_ascii_case("auto") {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        AppendMenuW(menu, auto_flags, 1, auto_w.as_ptr());
        items.push("auto".to_string());

        if !st.models.is_empty() {
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
        }

        for (idx, m) in st.models.iter().enumerate() {
            let langs_tag = if m.langs.is_empty() {
                String::new()
            } else {
                format!(" [{}]", m.langs.join(", "))
            };
            let lbl = format!("{}  ({:.1} MiB disk · ~{} MB RAM){}", m.name, m.disk_mb, m.est_ram_mb, langs_tag);
            let lbl_w = wide(&lbl);
            let flags = if st.draft_cfg.model.eq_ignore_ascii_case(&m.name) {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING
            };
            AppendMenuW(menu, flags, idx + 2, lbl_w.as_ptr());
            items.push(m.name.clone());
        }
    });

    let mut pt = POINT {
        x: anchor_rc.left,
        y: anchor_rc.bottom,
    };
    ClientToScreen(hwnd, &mut pt);
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD,
        pt.x,
        pt.y,
        0,
        hwnd,
        null(),
    ) as usize;
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);

    if cmd >= 1 && cmd <= items.len() {
        let chosen = items[cmd - 1].clone();
        with_settings(|st| {
            st.draft_cfg.model = chosen;
            sync_lang_for_active_pack(&mut st.draft_cfg, &st.models);
        });
    }
}

unsafe fn show_language_popup_menu(hwnd: HWND, anchor_rc: RECT) {
    let menu = CreatePopupMenu();
    if menu == 0 {
        return;
    }

    let mut items: Vec<String> = Vec::new();
    with_settings(|st| {
        let langs = active_pack_langs(&st.draft_cfg, &st.models);
        for (idx, lang) in langs.iter().enumerate() {
            let lbl_w = wide(lang);
            let flags = if st.draft_cfg.language.eq_ignore_ascii_case(lang) {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING
            };
            AppendMenuW(menu, flags, idx + 1, lbl_w.as_ptr());
            items.push(lang.clone());
        }
    });

    let mut pt = POINT {
        x: anchor_rc.left,
        y: anchor_rc.bottom,
    };
    ClientToScreen(hwnd, &mut pt);
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD,
        pt.x,
        pt.y,
        0,
        hwnd,
        null(),
    ) as usize;
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);

    if cmd >= 1 && cmd <= items.len() {
        let chosen = items[cmd - 1].clone();
        with_settings(|st| {
            st.draft_cfg.language = chosen;
        });
    }
}

unsafe fn show_mic_popup_menu(hwnd: HWND, anchor_rc: RECT) {
    let menu = CreatePopupMenu();
    if menu == 0 {
        return;
    }

    let mut items: Vec<String> = Vec::new();
    with_settings(|st| {
        let def_w = wide("Default (System Active Mic)");
        let def_flags = if st.draft_cfg.mic_device.eq_ignore_ascii_case("default") {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        AppendMenuW(menu, def_flags, 1, def_w.as_ptr());
        items.push("default".to_string());

        if !st.mic_devices.is_empty() {
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
        }

        for (idx, d) in st.mic_devices.iter().enumerate() {
            let lbl_w = wide(&d.name);
            let flags = if st.draft_cfg.mic_device.eq_ignore_ascii_case(&d.name) {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING
            };
            AppendMenuW(menu, flags, idx + 2, lbl_w.as_ptr());
            items.push(d.name.clone());
        }
    });

    let mut pt = POINT {
        x: anchor_rc.left,
        y: anchor_rc.bottom,
    };
    ClientToScreen(hwnd, &mut pt);
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD,
        pt.x,
        pt.y,
        0,
        hwnd,
        null(),
    ) as usize;
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);

    if cmd >= 1 && cmd <= items.len() {
        let chosen = items[cmd - 1].clone();
        with_settings(|st| {
            st.draft_cfg.mic_device = chosen;
        });
    }
}

fn handle_hit_action(hwnd: HWND, act: HitAction) {
    match act {
        HitAction::OpenModelMenu(rc) => {
            unsafe { show_model_popup_menu(hwnd, rc); }
            return;
        }
        HitAction::OpenLanguageMenu(rc) => {
            unsafe { show_language_popup_menu(hwnd, rc); }
            return;
        }
        HitAction::OpenMicMenu(rc) => {
            unsafe { show_mic_popup_menu(hwnd, rc); }
            return;
        }
        _ => {}
    }

    let mut pending_clear_edits: Option<[HWND; 3]> = None;
    let mut pending_clear_scratch: Option<HWND> = None;
    let mut pending_copy_scratch: Option<HWND> = None;
    let mut pending_save_byok_key: Option<HWND> = None;
    let mut pending_refresh_dl = false;

    with_settings(|st| {
        if !matches!(act, HitAction::ResetDefaultsClick) {
            st.reset_armed = false;
        }
        match act {
            HitAction::SelectTab(t) => {
                if st.tab != t {
                    if st.tab == Tab::Scratchpad {
                        st.save_scratchpad_if_changed();
                    }
                    st.tab = t;
                    if t == Tab::History {
                        st.history_entries = load_history();
                    }
                    st.scroll_y = 0;
                    st.hover_idx = None;
                    st.reset_armed = false;
                    unsafe {
                        KillTimer(hwnd, TIMER_RESET_ARM);
                    }
                }
            }
            HitAction::SetRamTier(v) => st.draft_cfg.ram_tier = v.to_string(),
            HitAction::SelectModel(id) => {
                st.draft_cfg.model = id;
                sync_lang_for_active_pack(&mut st.draft_cfg, &st.models);
            }
            HitAction::SelectLanguage(lang) => {
                st.draft_cfg.language = lang;
            }
            HitAction::SetBeam(beam) => {
                st.draft_cfg.beam = if beam <= 1 { 1 } else { beam.clamp(1, 8) };
            }
            HitAction::DownloadModel(id) => {
                if start_model_download(id, st.hud_hwnd, crate::WM_DOWNLOAD_UPDATE) {
                    st.model_dl_status = format!("Starting download for {id}...");
                } else {
                    st.model_dl_status = "A download is already in progress".to_string();
                }
                pending_refresh_dl = true;
            }
            HitAction::CancelDownload => {
                cancel_active_download();
                st.model_dl_status = "Cancelling download...".to_string();
            }
            HitAction::DeleteModel(id) => match delete_installed_model(id) {
                Ok(()) => {
                    st.models = discover_models();
                    st.model_dl_status = format!("Deleted {id} from AppData\\Crabb\\models");
                }
                Err(e) => st.model_dl_status = e,
            },
            HitAction::SetIdleUnload(v) => st.draft_cfg.idle_unload_secs = v,
            HitAction::ToggleWarmMic => st.draft_cfg.warm_mic = !st.draft_cfg.warm_mic,
            HitAction::StepHoldPause(delta) => {
                let next = (st.draft_cfg.hold_pause_ms as i32 + delta).clamp(200, 10_000) as u32;
                st.draft_cfg.hold_pause_ms = next;
            }
            HitAction::StepTogglePause(delta) => {
                let next = (st.draft_cfg.toggle_pause_ms as i32 + delta).clamp(200, 10_000) as u32;
                st.draft_cfg.toggle_pause_ms = next;
            }
            HitAction::RunJfkTest => {
                st.jfk_status = "Running jfk.wav...".to_string();
                unsafe {
                    PostMessageW(st.hud_hwnd, WM_APP_RUN_JFK_TEST, 0, 0);
                }
            }
            HitAction::SetPttKey(k) => st.draft_cfg.ptt_key = k.to_string(),
            HitAction::SetRawPttKey(k) => st.draft_cfg.raw_ptt_key = k.to_string(),
            HitAction::ToggleDoubleTapLock => {
                st.draft_cfg.double_tap_lock = !st.draft_cfg.double_tap_lock
            }
            HitAction::SetToggleKey(k) => st.draft_cfg.toggle_key = k.to_string(),
            HitAction::SetPasteKey(k) => st.draft_cfg.paste_again_key = k.to_string(),
            HitAction::SetEditModeKey(k) => st.draft_cfg.edit_mode_key = k.to_string(),
            HitAction::ToggleLockFocus => st.draft_cfg.lock_focus = !st.draft_cfg.lock_focus,
            HitAction::ToggleHudVisible => st.draft_cfg.hud_visible = !st.draft_cfg.hud_visible,
            HitAction::ToggleLivePreview => {
                st.draft_cfg.show_live_preview = !st.draft_cfg.show_live_preview
            }
            HitAction::SetSendInputMax(v) => st.draft_cfg.sendinput_max_chars = v,
            HitAction::SetClipboardRestore(v) => st.draft_cfg.clipboard_restore_ms = v,
            HitAction::ToggleStartWithWindows => {
                st.draft_cfg.start_with_windows = !st.draft_cfg.start_with_windows
            }
            HitAction::ToggleByokEnabled => st.draft_cfg.byok_enabled = !st.draft_cfg.byok_enabled,
            HitAction::SaveByokKey => {
                pending_save_byok_key = Some(st.edit_byok_key);
            }
            HitAction::ClearByokKey => {
                let _ = delete_byok_api_key();
                st.byok_key_present = false;
                st.byok_status = "API key removed from Windows Credential Manager".to_string();
            }
            HitAction::ToggleStripFillers => st.draft_cfg.strip_fillers = !st.draft_cfg.strip_fillers,
            HitAction::ToggleCollapseStutters => {
                st.draft_cfg.collapse_stutters = !st.draft_cfg.collapse_stutters
            }
            HitAction::ToggleStripTags => st.draft_cfg.strip_tags = !st.draft_cfg.strip_tags,
            HitAction::ToggleSpokenPunctuation => {
                st.draft_cfg.spoken_punctuation = !st.draft_cfg.spoken_punctuation
            }
            HitAction::OpenCrabbFolder => {
                if let Some(dir) = crabb_data_dir() {
                    let _ = std::fs::create_dir_all(&dir);
                    open_shell_folder(&dir.to_string_lossy());
                }
            }
            HitAction::RefreshHistory => {
                st.history_entries = load_history();
            }
            HitAction::ClearHistory => {
                let _ = clear_history();
                st.history_entries.clear();
            }
            HitAction::CopyHistoryEntry(idx) => {
                let filtered = filter_history(&st.history_entries, &st.hist_search_query);
                if let Some(entry) = filtered.get(idx) {
                    let _ = injector::copy_text(&entry.text);
                }
            }
            HitAction::CopyScratchpad => {
                pending_copy_scratch = Some(st.edit_scratchpad);
            }
            HitAction::ClearScratchpad => {
                st.scratchpad_base_text.clear();
                st.scratchpad_target_text.clear();
                st.scratchpad_revealed_chars = 0;
                st.scratchpad_typing_live = false;
                unsafe {
                    KillTimer(hwnd, TIMER_SCRATCHPAD_TYPE);
                }
                pending_clear_scratch = Some(st.edit_scratchpad);
                st.scratchpad_saved.clear();
                let _ = save_rule_text_file("scratchpad.md", "");
            }
            HitAction::InsertLastToScratchpad => {
                let latest = load_history()
                    .into_iter()
                    .rev()
                    .find(|e| !e.text.trim().is_empty())
                    .map(|e| e.text);
                if let Some(txt) = latest {
                    let cur = if st.scratchpad_target_text.is_empty() {
                        unsafe { read_hwnd_text(st.edit_scratchpad) }
                    } else {
                        format!("{}{}", st.scratchpad_base_text, st.scratchpad_target_text)
                    };
                    let sep = if cur.trim().is_empty() || cur.ends_with('\n') {
                        ""
                    } else {
                        "\n"
                    };
                    st.scratchpad_base_text = format!("{cur}{sep}");
                    st.scratchpad_target_text = txt;
                    st.scratchpad_revealed_chars = 0;
                    st.scratchpad_typing_live = false;
                    st.scratchpad_type_started = std::time::Instant::now();
                    unsafe {
                        SetTimer(hwnd, TIMER_SCRATCHPAD_TYPE, 14, null());
                    }
                }
            }
            HitAction::ToggleDiagEnabled => st.draft_cfg.diag_enabled = !st.draft_cfg.diag_enabled,
            HitAction::OpenDiagFolder => {
                if let Some(dir) = diag_dir_path() {
                    let _ = std::fs::create_dir_all(&dir);
                    open_shell_folder(&dir.to_string_lossy());
                }
            }
            HitAction::ClearDiagDumps => match clear_diag_dumps() {
                Ok(n) => st.diag_status = format!("Cleared {n} file(s) from diag/"),
                Err(e) => st.diag_status = e,
            },
            HitAction::CopyPcSpecs => {
                let model = resolved_model_name(&st.draft_cfg, &st.models);
                let loaded = st.model_loaded.load(Ordering::Acquire);
                let vad = st.asr_engine_label.contains("VAD") || st.asr_engine_label.contains("Silero");
                let report = st.pc_specs.format_report(&model, loaded, vad);
                let _ = injector::copy_text(&report);
                st.diag_status = "Copied PC specs to clipboard".to_string();
            }
            HitAction::ResetDefaultsClick => {
                if !st.reset_armed {
                    st.reset_armed = true;
                    unsafe {
                        SetTimer(hwnd, TIMER_RESET_ARM, 4000, null());
                    }
                } else {
                    st.reset_armed = false;
                    unsafe {
                        KillTimer(hwnd, TIMER_RESET_ARM);
                    }
                    let mut def = AppConfig::default_for_ram_mb(total_physical_ram_mb());
                    def.overrides = st.draft_cfg.overrides.clone();
                    def.apply_env_overrides(|k| std::env::var(k).ok());
                    st.draft_cfg = def;
                    pending_clear_edits = Some([st.edit_vocab, st.edit_dict, st.edit_snippets]);
                    st.mark_rules_dirty();
                    st.diag_status =
                        "Reset config & rules to defaults (click APPLY to save)".to_string();
                }
            }
            HitAction::UnloadNow => unsafe {
                PostMessageW(st.hud_hwnd, WM_APP_UNLOAD_NOW, 0, 0);
            },
            HitAction::ApplyChanges => match st.apply_and_save() {
                Ok(()) => {
                    st.apply_feedback = Some((false, "SAVED".to_string()));
                    unsafe {
                        SetTimer(hwnd, TIMER_FEEDBACK, 2500, null());
                    }
                }
                Err(e) => {
                    st.apply_feedback = Some((true, format!("SAVE ERR: {e}")));
                }
            },
            HitAction::OpenModelMenu(_)
            | HitAction::OpenLanguageMenu(_)
            | HitAction::OpenMicMenu(_) => {}
        }
    });

    if let Some(eh) = pending_save_byok_key {
        let key = unsafe { read_hwnd_text(eh) };
        let res = save_byok_api_key(&key);
        unsafe { set_hwnd_text(eh, ""); }
        with_settings(|st| match res {
            Ok(()) => {
                st.byok_key_present = has_byok_api_key();
                st.byok_status = if st.byok_key_present {
                    "Key stored securely in Windows Credential Manager".to_string()
                } else {
                    "Key cleared".to_string()
                };
            }
            Err(e) => st.byok_status = e,
        });
    }
    if let Some(eh) = pending_copy_scratch {
        let txt = unsafe { read_hwnd_text(eh) };
        let _ = injector::copy_text(&txt);
    }
    if let Some(eh) = pending_clear_scratch {
        unsafe { set_hwnd_text(eh, ""); }
    }
    if let Some([ev, ed, es]) = pending_clear_edits {
        unsafe {
            set_hwnd_text(ev, "");
            set_hwnd_text(ed, "");
            set_hwnd_text(es, "");
        }
    }
    let _ = pending_refresh_dl;
}

fn open_shell_folder(path: &str) {
    let op = wide("open");
    let p = wide(path);
    unsafe {
        ShellExecuteW(0, op.as_ptr(), p.as_ptr(), null(), null(), SW_SHOW);
    }
}

unsafe fn measure_text_w(hdc: HDC, font: isize, text: &str) -> i32 {
    SelectObject(hdc, font);
    let w: Vec<u16> = text.encode_utf16().collect();
    if w.is_empty() {
        return 0;
    }
    let mut sz = SIZE::default();
    GetTextExtentPoint32W(hdc, w.as_ptr(), w.len() as i32, &mut sz);
    sz.cx
}

unsafe fn draw_txt(
    hdc: HDC,
    font: isize,
    color: u32,
    text: &str,
    mut rc: RECT,
    flags: u32,
) {
    SelectObject(hdc, font);
    SetTextColor(hdc, color);
    SetBkMode(hdc, TRANSPARENT_BK);
    let mut w: Vec<u16> = text.encode_utf16().collect();
    DrawTextW(hdc, w.as_mut_ptr(), w.len() as i32, &mut rc, flags | DT_NOPREFIX);
}

#[derive(Clone, Copy)]
enum KeycapStyle {
    Normal,
    Selected,
    DirtyRed,
    Muted,
}

unsafe fn draw_keycap(
    hdc: HDC,
    gdi: &GdiCache,
    rc: RECT,
    label: &str,
    style: KeycapStyle,
    hovered: bool,
    s: f32,
) {
    let sc = |v: f32| -> i32 { (v * s).round() as i32 };
    let rim = sc(2.0).max(2);
    let shift = sc(1.0).max(1);

    let (face_rc, face_br, border_br, text_clr, draw_rim) = match style {
        KeycapStyle::Normal => (
            RECT {
                left: rc.left,
                top: rc.top,
                right: rc.right,
                bottom: rc.bottom - rim,
            },
            if hovered { gdi.br_key_hover } else { gdi.br_key_face },
            gdi.br_ink,
            CLR_INK,
            true,
        ),
        KeycapStyle::Selected => (
            RECT {
                left: rc.left,
                top: rc.top + shift,
                right: rc.right,
                bottom: rc.bottom - rim + shift,
            },
            gdi.br_ink,
            gdi.br_ink,
            CLR_PAPER,
            false,
        ),
        KeycapStyle::DirtyRed => (
            RECT {
                left: rc.left,
                top: rc.top,
                right: rc.right,
                bottom: rc.bottom - rim,
            },
            gdi.br_ribbon_red,
            gdi.br_ink,
            CLR_PAPER,
            true,
        ),
        KeycapStyle::Muted => (
            RECT {
                left: rc.left,
                top: rc.top,
                right: rc.right,
                bottom: rc.bottom - rim,
            },
            gdi.br_key_muted,
            gdi.br_key_shadow,
            CLR_INK_MUTED,
            false,
        ),
    };

    if draw_rim {
        let rim_rc = RECT {
            left: rc.left,
            top: face_rc.bottom - 1,
            right: rc.right,
            bottom: rc.bottom,
        };
        FillRect(hdc, &rim_rc, gdi.br_key_shadow);
    }
    FillRect(hdc, &face_rc, face_br);
    FrameRect(hdc, &face_rc, border_br);

    draw_txt(
        hdc,
        gdi.font_key,
        text_clr,
        label,
        face_rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
}

unsafe fn draw_ink_stamp(
    hdc: HDC,
    gdi: &GdiCache,
    rc: RECT,
    text: &str,
    text_clr: u32,
    border_br: isize,
) {
    FillRect(hdc, &rc, gdi.br_paper_card);
    FrameRect(hdc, &rc, border_br);
    draw_txt(
        hdc,
        gdi.font_stamp,
        text_clr,
        text,
        rc,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
}

unsafe fn paint_settings(hdc: HDC, client: &RECT, st: &mut SettingsState) {
    let prev_hover = st.hover_idx;
    st.hits.clear();
    let s = st.dpi_scale;
    let sc = |v: f32| -> i32 { (v * s).round() as i32 };

    let rail_w = sc(196.0);
    let footer_h = sc(52.0);
    let content_top = 0;
    let content_bottom = client.bottom - footer_h;

    // 1. Fill cotton paper stock across right pane + footer using 128x128 grain tile
    let paper_br = PAPER_GRAIN
        .with(|c| c.borrow().as_ref().map(|g| g.br))
        .unwrap_or(st.gdi.br_paper_solid);
    FillRect(hdc, client, paper_br);

    // 2. Left Enamel Navigation Rail (#1F1D1B + #35302B right border)
    let rail_rc = RECT {
        left: 0,
        top: 0,
        right: rail_w,
        bottom: content_bottom,
    };
    FillRect(hdc, &rail_rc, st.gdi.br_rail);
    SelectObject(hdc, st.gdi.pen_rail_border);
    MoveToEx(hdc, rail_w - 1, 0, null_mut());
    LineTo(hdc, rail_w - 1, content_bottom);

    draw_txt(
        hdc,
        st.gdi.font_title,
        CLR_PAPER,
        "crabb.",
        RECT {
            left: sc(18.0),
            top: sc(18.0),
            right: rail_w - sc(12.0),
            bottom: sc(40.0),
        },
        DT_LEFT | DT_SINGLELINE,
    );
    draw_txt(
        hdc,
        st.gdi.font_stamp,
        CLR_RAIL_INACTIVE,
        "CONTROL DECK",
        RECT {
            left: sc(18.0),
            top: sc(42.0),
            right: rail_w - sc(12.0),
            bottom: sc(58.0),
        },
        DT_LEFT | DT_SINGLELINE,
    );
    SelectObject(hdc, st.gdi.pen_rail_border);
    MoveToEx(hdc, sc(18.0), sc(64.0), null_mut());
    LineTo(hdc, rail_w - sc(18.0), sc(64.0));

    let tabs = [
        (Tab::EngineRam, "engine & ram"),
        (Tab::AudioVad, "audio & vad"),
        (Tab::ControlsSafety, "controls & safety"),
        (Tab::WordsRules, "words & rules"),
        (Tab::History, "history"),
        (Tab::Scratchpad, "scratchpad"),
        (Tab::Diagnostics, "diagnostics"),
    ];
    for (i, (tab, label)) in tabs.iter().enumerate() {
        let y = sc(76.0) + (i as i32) * sc(34.0);
        let item_rc = RECT {
            left: sc(10.0),
            top: y,
            right: rail_w - sc(8.0),
            bottom: y + sc(30.0),
        };
        let active = st.tab == *tab;
        let hovered = prev_hover == Some(st.hits.len());
        if active {
            FillRect(hdc, &item_rc, st.gdi.br_rail_active);
            let accent = RECT {
                left: item_rc.left,
                top: item_rc.top + sc(4.0),
                right: item_rc.left + sc(3.0).max(3),
                bottom: item_rc.bottom - sc(4.0),
            };
            FillRect(hdc, &accent, st.gdi.br_ribbon_red);
            draw_txt(
                hdc,
                st.gdi.font_nav_bold,
                CLR_RIBBON_RED,
                "▸",
                RECT {
                    left: item_rc.left + sc(7.0),
                    top: item_rc.top,
                    right: item_rc.left + sc(20.0),
                    bottom: item_rc.bottom,
                },
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
        } else if hovered {
            FillRect(hdc, &item_rc, st.gdi.br_rail_hover);
        }
        draw_txt(
            hdc,
            if active { st.gdi.font_nav_bold } else { st.gdi.font_nav },
            if active || hovered { CLR_PAPER } else { CLR_RAIL_INACTIVE },
            label,
            RECT {
                left: item_rc.left + sc(22.0),
                top: item_rc.top,
                right: item_rc.right - sc(6.0),
                bottom: item_rc.bottom,
            },
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        st.hits.push(HitRect {
            rect: item_rc,
            action: HitAction::SelectTab(*tab),
            disabled: false,
        });
    }

    // Bottom serial stamp on left enamel rail
    SelectObject(hdc, st.gdi.pen_rail_border);
    MoveToEx(hdc, sc(18.0), content_bottom - sc(36.0), null_mut());
    LineTo(hdc, rail_w - sc(18.0), content_bottom - sc(36.0));
    draw_txt(
        hdc,
        st.gdi.font_stamp,
        CLR_RAIL_INACTIVE,
        "NO. 001 · LOCAL",
        RECT {
            left: sc(18.0),
            top: content_bottom - sc(28.0),
            right: rail_w - sc(14.0),
            bottom: content_bottom - sc(10.0),
        },
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );

    // 3. Scrollable Dotted Ledger Content Pane
    let cx = rail_w + sc(18.0);
    let cw = (client.right - cx - sc(18.0)).max(sc(220.0));
    let mut y = sc(16.0) - st.scroll_y;

    let mut hits: Vec<HitRect> = Vec::new();
    let base_hit_idx = st.hits.len();
    let is_hovered = |hits_len: usize| -> bool {
        prev_hover == Some(base_hit_idx + hits_len)
    };

    let draw_section_hdr = |title: &str, subtitle: &str, y_cur: &mut i32| {
        if *y_cur + sc(46.0) > content_top && *y_cur < content_bottom {
            draw_txt(
                hdc,
                st.gdi.font_title,
                CLR_INK,
                title,
                RECT {
                    left: cx,
                    top: *y_cur,
                    right: cx + cw,
                    bottom: *y_cur + sc(22.0),
                },
                DT_LEFT | DT_SINGLELINE,
            );
            draw_txt(
                hdc,
                st.gdi.font_small,
                CLR_INK_MUTED,
                subtitle,
                RECT {
                    left: cx,
                    top: *y_cur + sc(23.0),
                    right: cx + cw,
                    bottom: *y_cur + sc(39.0),
                },
                DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            SelectObject(hdc, st.gdi.pen_ink);
            MoveToEx(hdc, cx, *y_cur + sc(42.0), null_mut());
            LineTo(hdc, cx + cw, *y_cur + sc(42.0));
            SelectObject(hdc, st.gdi.pen_hairline);
            MoveToEx(hdc, cx, *y_cur + sc(45.0), null_mut());
            LineTo(hdc, cx + cw, *y_cur + sc(45.0));
        }
        *y_cur += sc(52.0);
    };

    let draw_hairline = |y_bottom: i32| {
        SelectObject(hdc, st.gdi.pen_hairline);
        MoveToEx(hdc, cx, y_bottom - 1, null_mut());
        LineTo(hdc, cx + cw, y_bottom - 1);
    };

    let draw_leader = |start_x: i32, end_x: i32, line_y: i32| {
        if end_x - start_x >= sc(14.0) {
            SetBkMode(hdc, TRANSPARENT_BK);
            SelectObject(hdc, st.gdi.pen_dot);
            MoveToEx(hdc, start_x, line_y, null_mut());
            LineTo(hdc, end_x, line_y);
        }
    };

    // Ledger row with right-aligned segmented mechanical keycaps
    let draw_ledger_keys = |hits: &mut Vec<HitRect>,
                            label: &str,
                            subtitle: &str,
                            env_overridden: bool,
                            stamp_en_only: bool,
                            options: &[(&str, HitAction, bool)],
                            y_cur: &mut i32| {
        let key_h = sc(25.0);
        let gap = sc(5.0);
        let mut widths: Vec<i32> = Vec::with_capacity(options.len());
        let mut total_ctrl_w = 0i32;
        for (idx, (opt_lbl, _, _)) in options.iter().enumerate() {
            let tw = measure_text_w(hdc, st.gdi.font_key, opt_lbl);
            let kw = (tw + sc(16.0)).max(sc(34.0));
            widths.push(kw);
            total_ctrl_w += kw + if idx > 0 { gap } else { 0 };
        }

        let lbl_w = measure_text_w(hdc, st.gdi.font_label, label);
        let env_w = if env_overridden && !stamp_en_only { sc(42.0) } else { 0 };
        let stamp_w = if stamp_en_only { sc(64.0) } else { 0 };
        let same_line = lbl_w + env_w + stamp_w + sc(22.0) + total_ctrl_w <= cw;

        let row_h = if same_line { sc(46.0) } else { sc(66.0) };
        if *y_cur + row_h > content_top && *y_cur < content_bottom {
            let lbl_y = *y_cur + sc(6.0);
            let lbl_right = cx + lbl_w + sc(4.0);
            draw_txt(
                hdc,
                st.gdi.font_label,
                if stamp_en_only { CLR_INK_MUTED } else { CLR_INK },
                label,
                RECT {
                    left: cx,
                    top: lbl_y,
                    right: lbl_right,
                    bottom: lbl_y + sc(18.0),
                },
                DT_LEFT | DT_SINGLELINE,
            );

            let mut after_lbl_x = lbl_right + sc(4.0);
            if stamp_en_only {
                let st_rc = RECT {
                    left: after_lbl_x,
                    top: lbl_y + sc(1.0),
                    right: after_lbl_x + sc(56.0),
                    bottom: lbl_y + sc(16.0),
                };
                draw_ink_stamp(hdc, &st.gdi, st_rc, "EN ONLY", CLR_RIBBON_RED, st.gdi.br_ribbon_red);
                after_lbl_x = st_rc.right + sc(6.0);
            } else if env_overridden {
                draw_txt(
                    hdc,
                    st.gdi.font_stamp,
                    CLR_INK_MUTED,
                    "(ENV)",
                    RECT {
                        left: after_lbl_x,
                        top: lbl_y + sc(1.0),
                        right: after_lbl_x + sc(40.0),
                        bottom: lbl_y + sc(16.0),
                    },
                    DT_LEFT | DT_SINGLELINE,
                );
                after_lbl_x += sc(40.0);
            }

            let sub_right = if same_line {
                (cx + cw - total_ctrl_w - sc(10.0)).max(cx + sc(120.0))
            } else {
                cx + cw
            };
            draw_txt(
                hdc,
                st.gdi.font_small,
                CLR_INK_MUTED,
                subtitle,
                RECT {
                    left: cx,
                    top: lbl_y + sc(18.0),
                    right: sub_right,
                    bottom: lbl_y + sc(35.0),
                },
                DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
            );

            let ctrl_start_x = cx + cw - total_ctrl_w;
            let key_y = if same_line {
                *y_cur + (row_h - key_h) / 2
            } else {
                *y_cur + sc(34.0)
            };
            if same_line {
                draw_leader(after_lbl_x + sc(6.0), ctrl_start_x - sc(8.0), lbl_y + sc(9.0));
            }

            let disabled = env_overridden || stamp_en_only;
            let mut px = ctrl_start_x;
            for (idx, (opt_lbl, act, selected)) in options.iter().enumerate() {
                let kw = widths[idx];
                let krc = RECT {
                    left: px,
                    top: key_y,
                    right: px + kw,
                    bottom: key_y + key_h,
                };
                let style = if disabled {
                    KeycapStyle::Muted
                } else if *selected {
                    KeycapStyle::Selected
                } else {
                    KeycapStyle::Normal
                };
                draw_keycap(hdc, &st.gdi, krc, opt_lbl, style, is_hovered(hits.len()), s);
                if krc.bottom <= content_bottom && krc.top >= content_top {
                    hits.push(HitRect {
                        rect: krc,
                        action: act.clone(),
                        disabled,
                    });
                }
                px += kw + gap;
            }
            draw_hairline(*y_cur + row_h);
        }
        *y_cur += row_h + sc(4.0);
    };

    // Ledger row with right-aligned [OFF] [ON] mechanical rocker keycaps
    let draw_toggle_row = |hits: &mut Vec<HitRect>,
                           label: &str,
                           subtitle: &str,
                           value: bool,
                           env_overridden: bool,
                           act: HitAction,
                           y_cur: &mut i32| {
        let row_h = sc(46.0);
        if *y_cur + row_h > content_top && *y_cur < content_bottom {
            let key_w = sc(38.0);
            let key_h = sc(24.0);
            let gap = sc(4.0);
            let ctrl_w = key_w * 2 + gap;
            let ctrl_x = cx + cw - ctrl_w;
            let key_y = *y_cur + (row_h - key_h) / 2;

            let lbl_w = measure_text_w(hdc, st.gdi.font_label, label);
            let lbl_right = (cx + lbl_w + sc(4.0)).min(ctrl_x - sc(16.0));
            let lbl_y = *y_cur + sc(6.0);
            draw_txt(
                hdc,
                st.gdi.font_label,
                CLR_INK,
                label,
                RECT {
                    left: cx,
                    top: lbl_y,
                    right: lbl_right,
                    bottom: lbl_y + sc(18.0),
                },
                DT_LEFT | DT_SINGLELINE,
            );
            let mut after_lbl_x = lbl_right + sc(4.0);
            if env_overridden {
                draw_txt(
                    hdc,
                    st.gdi.font_stamp,
                    CLR_INK_MUTED,
                    "(ENV)",
                    RECT {
                        left: after_lbl_x,
                        top: lbl_y + sc(1.0),
                        right: after_lbl_x + sc(40.0),
                        bottom: lbl_y + sc(16.0),
                    },
                    DT_LEFT | DT_SINGLELINE,
                );
                after_lbl_x += sc(40.0);
            }
            draw_txt(
                hdc,
                st.gdi.font_small,
                CLR_INK_MUTED,
                subtitle,
                RECT {
                    left: cx,
                    top: lbl_y + sc(18.0),
                    right: ctrl_x - sc(10.0),
                    bottom: lbl_y + sc(35.0),
                },
                DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            draw_leader(after_lbl_x + sc(6.0), ctrl_x - sc(8.0), lbl_y + sc(9.0));

            let off_rc = RECT {
                left: ctrl_x,
                top: key_y,
                right: ctrl_x + key_w,
                bottom: key_y + key_h,
            };
            let on_rc = RECT {
                left: ctrl_x + key_w + gap,
                top: key_y,
                right: ctrl_x + ctrl_w,
                bottom: key_y + key_h,
            };
            let hovered = is_hovered(hits.len());
            draw_keycap(
                hdc,
                &st.gdi,
                off_rc,
                "OFF",
                if env_overridden {
                    KeycapStyle::Muted
                } else if !value {
                    KeycapStyle::Selected
                } else {
                    KeycapStyle::Normal
                },
                hovered,
                s,
            );
            draw_keycap(
                hdc,
                &st.gdi,
                on_rc,
                "ON",
                if env_overridden {
                    KeycapStyle::Muted
                } else if value {
                    KeycapStyle::Selected
                } else {
                    KeycapStyle::Normal
                },
                hovered,
                s,
            );

            let full_ctrl_rc = RECT {
                left: off_rc.left,
                top: key_y,
                right: on_rc.right,
                bottom: key_y + key_h,
            };
            if full_ctrl_rc.bottom <= content_bottom && full_ctrl_rc.top >= content_top {
                hits.push(HitRect {
                    rect: full_ctrl_rc,
                    action: act,
                    disabled: env_overridden,
                });
            }
            draw_hairline(*y_cur + row_h);
        }
        *y_cur += row_h + sc(4.0);
    };

    // Ledger row with right-aligned dropdown selector keycap (full short name + ▾, zero ellipsis)
    let draw_dropdown_row = |hits: &mut Vec<HitRect>,
                             label: &str,
                             subtitle: &str,
                             value_str: &str,
                             env_overridden: bool,
                             make_action: fn(RECT) -> HitAction,
                             y_cur: &mut i32| {
        let row_h = sc(48.0);
        if *y_cur + row_h > content_top && *y_cur < content_bottom {
            let display = format!("{value_str} ▾");
            let text_w = measure_text_w(hdc, st.gdi.font_key, &display);
            let max_box_w = (cw - sc(115.0)).max(sc(180.0));
            let box_w = (text_w + sc(22.0)).clamp(sc(140.0), max_box_w);
            let box_h = sc(26.0);
            let box_rc = RECT {
                left: cx + cw - box_w,
                top: *y_cur + (row_h - box_h) / 2,
                right: cx + cw,
                bottom: *y_cur + (row_h + box_h) / 2,
            };

            let lbl_w = measure_text_w(hdc, st.gdi.font_label, label);
            let lbl_right = (cx + lbl_w + sc(4.0)).min(box_rc.left - sc(10.0));
            let lbl_y = *y_cur + sc(6.0);
            draw_txt(
                hdc,
                st.gdi.font_label,
                CLR_INK,
                label,
                RECT {
                    left: cx,
                    top: lbl_y,
                    right: lbl_right,
                    bottom: lbl_y + sc(18.0),
                },
                DT_LEFT | DT_SINGLELINE,
            );
            let mut after_lbl_x = lbl_right + sc(4.0);
            if env_overridden {
                draw_txt(
                    hdc,
                    st.gdi.font_stamp,
                    CLR_INK_MUTED,
                    "(ENV)",
                    RECT {
                        left: after_lbl_x,
                        top: lbl_y + sc(1.0),
                        right: after_lbl_x + sc(40.0),
                        bottom: lbl_y + sc(16.0),
                    },
                    DT_LEFT | DT_SINGLELINE,
                );
                after_lbl_x += sc(40.0);
            }
            draw_txt(
                hdc,
                st.gdi.font_small,
                CLR_INK_MUTED,
                subtitle,
                RECT {
                    left: cx,
                    top: lbl_y + sc(18.0),
                    right: box_rc.left - sc(10.0),
                    bottom: lbl_y + sc(35.0),
                },
                DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            draw_leader(after_lbl_x + sc(6.0), box_rc.left - sc(8.0), lbl_y + sc(9.0));

            draw_keycap(
                hdc,
                &st.gdi,
                box_rc,
                &display,
                if env_overridden {
                    KeycapStyle::Muted
                } else {
                    KeycapStyle::Normal
                },
                is_hovered(hits.len()),
                s,
            );
            if box_rc.bottom <= content_bottom && box_rc.top >= content_top {
                hits.push(HitRect {
                    rect: box_rc,
                    action: make_action(box_rc),
                    disabled: env_overridden,
                });
            }
            draw_hairline(*y_cur + row_h);
        }
        *y_cur += row_h + sc(4.0);
    };

    let y_start = y;
    match st.tab {
        Tab::EngineRam => {
            let sys_ram_gb = (total_physical_ram_mb() as f64 / 1024.0).max(0.1);
            draw_section_hdr(
                "ENGINE & RAM",
                &format!("System RAM: {sys_ram_gb:.1} GB · Idle target <45 MB · Active peak <250 MB"),
                &mut y,
            );
            draw_ledger_keys(
                &mut hits,
                "RAM PROFILE",
                "Controls default idle auto-unload timing (30 s Low / 60 s Pro)",
                st.draft_cfg.overrides.ram_tier,
                false,
                &[
                    ("Auto", HitAction::SetRamTier("auto"), st.draft_cfg.ram_tier == "auto"),
                    ("Low (30 s)", HitAction::SetRamTier("low"), st.draft_cfg.ram_tier == "low"),
                    ("Pro (60 s)", HitAction::SetRamTier("pro"), st.draft_cfg.ram_tier == "pro"),
                ],
                &mut y,
            );

            let pack_langs = active_pack_langs(&st.draft_cfg, &st.models);
            let info_h = sc(44.0);
            if y + info_h > content_top && y < content_bottom {
                let lbl_y = y + sc(6.0);
                draw_txt(
                    hdc,
                    st.gdi.font_label,
                    CLR_INK,
                    "ASR RUNTIME",
                    RECT { left: cx, top: lbl_y, right: cx + sc(160.0), bottom: lbl_y + sc(18.0) },
                    DT_LEFT | DT_SINGLELINE,
                );
                draw_txt(
                    hdc,
                    st.gdi.font_small,
                    CLR_INK_MUTED,
                    "Telegram TinyASR INT4 + pure-Rust Silero VAD (zero external DLLs)",
                    RECT { left: cx, top: lbl_y + sc(18.0), right: cx + cw - sc(115.0), bottom: lbl_y + sc(35.0) },
                    DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                let st_rc = RECT {
                    left: cx + cw - sc(104.0),
                    top: y + sc(11.0),
                    right: cx + cw,
                    bottom: y + sc(31.0),
                };
                let badge = format!("TINYASR · {}L", pack_langs.len().max(1));
                draw_ink_stamp(hdc, &st.gdi, st_rc, &badge, CLR_STAMP_GREEN, st.gdi.br_stamp_green);
                draw_hairline(y + info_h);
            }
            y += info_h + sc(4.0);

            let (model_short, model_sub) = if st.draft_cfg.model.eq_ignore_ascii_case("auto") {
                let res_name = resolved_model_name(&st.draft_cfg, &st.models);
                let info = st
                    .models
                    .iter()
                    .find(|m| m.name.eq_ignore_ascii_case(&res_name))
                    .map(|m| format!("{:.1} MiB disk · ~{} MB RAM · [{}]", m.disk_mb, m.est_ram_mb, m.langs.join(", ")))
                    .unwrap_or_else(|| "Place any uncompressed .tzf pack in models/".to_string());
                (format!("Auto ({res_name})"), info)
            } else if let Some(m) = st.models.iter().find(|m| m.name.eq_ignore_ascii_case(&st.draft_cfg.model)) {
                (
                    m.name.clone(),
                    format!("{:.1} MiB disk · ~{} MB RAM · [{}]", m.disk_mb, m.est_ram_mb, m.langs.join(", ")),
                )
            } else {
                (st.draft_cfg.model.clone(), "Custom .tzf model path".to_string())
            };
            draw_dropdown_row(
                &mut hits,
                "ACTIVE PACK (.TZF)",
                &model_sub,
                &model_short,
                st.draft_cfg.overrides.model,
                HitAction::OpenModelMenu,
                &mut y,
            );

            let active_lang = crate::asr::resolve_pack_language(
                &pack_langs.iter().map(|s| s.as_str()).collect::<Vec<_>>(),
                &st.draft_cfg.language,
            );
            let lang_sub = format!(
                "Explicit selection from active pack ({})",
                pack_langs.join(", ")
            );
            draw_dropdown_row(
                &mut hits,
                "LANGUAGE",
                &lang_sub,
                &active_lang,
                st.draft_cfg.overrides.language,
                HitAction::OpenLanguageMenu,
                &mut y,
            );

            draw_ledger_keys(
                &mut hits,
                "DECODE BEAM",
                "Full-context pass width (Beam 4 accurate default vs Beam 1 greedy fast)",
                st.draft_cfg.overrides.beam,
                false,
                &[
                    ("Beam 4 — Accurate", HitAction::SetBeam(4), st.draft_cfg.beam != 1),
                    ("Beam 1 — Greedy Fast", HitAction::SetBeam(1), st.draft_cfg.beam == 1),
                ],
                &mut y,
            );

            draw_ledger_keys(
                &mut hits,
                "IDLE AUTO-UNLOAD",
                "Drops TinyASR weights back to <45 MB baseline",
                st.draft_cfg.overrides.idle_unload_secs,
                false,
                &[
                    ("Off", HitAction::SetIdleUnload(0), st.draft_cfg.idle_unload_secs == 0),
                    ("15 s", HitAction::SetIdleUnload(15), st.draft_cfg.idle_unload_secs == 15),
                    ("30 s", HitAction::SetIdleUnload(30), st.draft_cfg.idle_unload_secs == 30),
                    ("60 s", HitAction::SetIdleUnload(60), st.draft_cfg.idle_unload_secs == 60),
                    ("180 s", HitAction::SetIdleUnload(180), st.draft_cfg.idle_unload_secs == 180),
                ],
                &mut y,
            );

            // Zero-Crate HTTPS TinyASR Pack Manager (WinHTTP + pure-Rust gunzip)
            y += sc(6.0);
            draw_section_hdr(
                "TINYASR PACK MANAGER",
                "Downloads & unpacks .tzf.gz -> .tzf from TelegramMessenger/TinyASR",
                &mut y,
            );
            let dl_state = current_download_state();
            let resolved_active = resolved_model_name(&st.draft_cfg, &st.models);
            for entry in MODEL_CATALOG {
                let installed = is_model_installed(entry.id);
                let is_active = resolved_active.eq_ignore_ascii_case(entry.id)
                    && !st.draft_cfg.model.eq_ignore_ascii_case("auto");
                let is_dl_this = matches!(&dl_state, DownloadState::Downloading { model_id, .. } if model_id == entry.id);
                let row_h = sc(52.0);
                if y + row_h > content_top && y < content_bottom {
                    let lbl_y = y + sc(6.0);
                    let btn_w = sc(88.0);
                    let btn_h = sc(25.0);
                    let btn_rc = RECT {
                        left: cx + cw - btn_w,
                        top: y + (row_h - btn_h) / 2,
                        right: cx + cw,
                        bottom: y + (row_h + btn_h) / 2,
                    };
                    let use_w = sc(68.0);
                    let use_rc = RECT {
                        left: btn_rc.left - sc(6.0) - use_w,
                        top: btn_rc.top,
                        right: btn_rc.left - sc(6.0),
                        bottom: btn_rc.bottom,
                    };
                    let text_right = if installed && !is_dl_this {
                        use_rc.left - sc(10.0)
                    } else {
                        btn_rc.left - sc(10.0)
                    };
                    draw_txt(
                        hdc,
                        st.gdi.font_label,
                        CLR_INK,
                        entry.display_name,
                        RECT { left: cx, top: lbl_y, right: text_right, bottom: lbl_y + sc(18.0) },
                        DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                    let sub_txt = match &dl_state {
                        DownloadState::Downloading { model_id, file_name, file_idx, total_files, bytes_done, bytes_total } if model_id == entry.id => {
                            if *bytes_total > 0 {
                                let pct = (*bytes_done * 100 / (*bytes_total).max(1)).min(100);
                                format!("Downloading {file_name} ({file_idx}/{total_files}) · {pct}%")
                            } else {
                                format!("Downloading {file_name} ({file_idx}/{total_files})...")
                            }
                        }
                        _ if installed => format!("Installed · ~{} MB disk · ~{} MB RAM", entry.approx_mb, entry.est_ram_mb),
                        _ => format!("Not installed · ~{} MB download · ~{} MB RAM", entry.approx_mb, entry.est_ram_mb),
                    };
                    draw_txt(
                        hdc,
                        st.gdi.font_small,
                        if installed { CLR_STAMP_GREEN } else { CLR_INK_MUTED },
                        &sub_txt,
                        RECT { left: cx, top: lbl_y + sc(18.0), right: text_right, bottom: lbl_y + sc(36.0) },
                        DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );

                    if is_dl_this {
                        draw_keycap(hdc, &st.gdi, btn_rc, "CANCEL", KeycapStyle::DirtyRed, is_hovered(hits.len()), s);
                        if btn_rc.bottom <= content_bottom && btn_rc.top >= content_top {
                            hits.push(HitRect { rect: btn_rc, action: HitAction::CancelDownload, disabled: false });
                        }
                    } else if installed {
                        if is_active {
                            draw_ink_stamp(hdc, &st.gdi, use_rc, "ACTIVE", CLR_STAMP_GREEN, st.gdi.br_stamp_green);
                        } else {
                            draw_keycap(hdc, &st.gdi, use_rc, "USE", KeycapStyle::Selected, is_hovered(hits.len()), s);
                            if use_rc.bottom <= content_bottom && use_rc.top >= content_top {
                                hits.push(HitRect { rect: use_rc, action: HitAction::SelectModel(entry.id.to_string()), disabled: false });
                            }
                        }
                        draw_keycap(hdc, &st.gdi, btn_rc, "DELETE", KeycapStyle::Normal, is_hovered(hits.len()), s);
                        if btn_rc.bottom <= content_bottom && btn_rc.top >= content_top {
                            hits.push(HitRect { rect: btn_rc, action: HitAction::DeleteModel(entry.id), disabled: false });
                        }
                    } else {
                        draw_keycap(hdc, &st.gdi, btn_rc, "DOWNLOAD", KeycapStyle::Selected, is_hovered(hits.len()), s);
                        if btn_rc.bottom <= content_bottom && btn_rc.top >= content_top {
                            hits.push(HitRect { rect: btn_rc, action: HitAction::DownloadModel(entry.id), disabled: false });
                        }
                    }
                    draw_hairline(y + row_h);
                }
                y += row_h + sc(4.0);
            }
            for extra in &st.models {
                if MODEL_CATALOG.iter().any(|c| c.id.eq_ignore_ascii_case(&extra.name)) {
                    continue;
                }
                let is_active = resolved_active.eq_ignore_ascii_case(&extra.name)
                    && !st.draft_cfg.model.eq_ignore_ascii_case("auto");
                let row_h = sc(52.0);
                if y + row_h > content_top && y < content_bottom {
                    let lbl_y = y + sc(6.0);
                    let use_w = sc(88.0);
                    let btn_h = sc(25.0);
                    let use_rc = RECT {
                        left: cx + cw - use_w,
                        top: y + (row_h - btn_h) / 2,
                        right: cx + cw,
                        bottom: y + (row_h + btn_h) / 2,
                    };
                    draw_txt(
                        hdc,
                        st.gdi.font_label,
                        CLR_INK,
                        &extra.name,
                        RECT { left: cx, top: lbl_y, right: use_rc.left - sc(10.0), bottom: lbl_y + sc(18.0) },
                        DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                    let sub_txt = format!("Local asset · {:.0} MB disk · ~{} MB RAM", extra.disk_mb, extra.est_ram_mb);
                    draw_txt(
                        hdc,
                        st.gdi.font_small,
                        CLR_STAMP_GREEN,
                        &sub_txt,
                        RECT { left: cx, top: lbl_y + sc(18.0), right: use_rc.left - sc(10.0), bottom: lbl_y + sc(36.0) },
                        DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                    if is_active {
                        draw_ink_stamp(hdc, &st.gdi, use_rc, "ACTIVE", CLR_STAMP_GREEN, st.gdi.br_stamp_green);
                    } else {
                        draw_keycap(hdc, &st.gdi, use_rc, "USE", KeycapStyle::Selected, is_hovered(hits.len()), s);
                        if use_rc.bottom <= content_bottom && use_rc.top >= content_top {
                            hits.push(HitRect { rect: use_rc, action: HitAction::SelectModel(extra.name.clone()), disabled: false });
                        }
                    }
                    draw_hairline(y + row_h);
                }
                y += row_h + sc(4.0);
            }
            let dl_note = match &dl_state {
                DownloadState::Completed(id) => format!("Downloaded {id} successfully"),
                DownloadState::Failed(err) => err.clone(),
                _ => st.model_dl_status.clone(),
            };
            if !dl_note.is_empty() && y + sc(22.0) > content_top && y < content_bottom {
                draw_txt(
                    hdc,
                    st.gdi.font_small,
                    CLR_METER_AMBER,
                    &dl_note,
                    RECT { left: cx, top: y, right: cx + cw, bottom: y + sc(20.0) },
                    DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                y += sc(22.0);
            }
        }
        Tab::AudioVad => {
            draw_section_hdr(
                "AUDIO & VAD",
                "WASAPI capture, Silero VAD pause splits, and offline jfk.wav benchmark",
                &mut y,
            );
            let mic_short = if st.draft_cfg.mic_device.eq_ignore_ascii_case("default") {
                "Default (System Active)".to_string()
            } else {
                st.draft_cfg.mic_device.clone()
            };
            draw_dropdown_row(
                &mut hits,
                "MICROPHONE",
                "WASAPI capture endpoint",
                &mic_short,
                st.draft_cfg.overrides.mic_device,
                HitAction::OpenMicMenu,
                &mut y,
            );
            draw_toggle_row(
                &mut hits,
                "WARM MIC STANDBY",
                "Keep 320 ms WASAPI pre-roll warm (closes after 300 s idle)",
                st.draft_cfg.warm_mic,
                st.draft_cfg.overrides.warm_mic,
                HitAction::ToggleWarmMic,
                &mut y,
            );

            // Live Mic RMS row
            let rms_h = sc(46.0);
            if y + rms_h > content_top && y < content_bottom {
                let bar_w = sc(210.0);
                let bar_h = sc(10.0);
                let bar_bg = RECT {
                    left: cx + cw - bar_w,
                    top: y + (rms_h - bar_h) / 2,
                    right: cx + cw,
                    bottom: y + (rms_h + bar_h) / 2,
                };
                let lbl = "LIVE MIC RMS";
                let lbl_w = measure_text_w(hdc, st.gdi.font_label, lbl);
                let lbl_y = y + sc(6.0);
                draw_txt(
                    hdc,
                    st.gdi.font_label,
                    CLR_INK,
                    lbl,
                    RECT {
                        left: cx,
                        top: lbl_y,
                        right: cx + lbl_w + sc(4.0),
                        bottom: lbl_y + sc(18.0),
                    },
                    DT_LEFT | DT_SINGLELINE,
                );
                draw_txt(
                    hdc,
                    st.gdi.font_small,
                    CLR_INK_MUTED,
                    "Real-time input level meter",
                    RECT {
                        left: cx,
                        top: lbl_y + sc(18.0),
                        right: bar_bg.left - sc(10.0),
                        bottom: lbl_y + sc(35.0),
                    },
                    DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                draw_leader(cx + lbl_w + sc(10.0), bar_bg.left - sc(8.0), lbl_y + sc(9.0));

                FillRect(hdc, &bar_bg, st.gdi.br_paper_card);
                FrameRect(hdc, &bar_bg, st.gdi.br_ink);
                let rms = f32::from_bits(st.live_rms_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0);
                let inner_w = (bar_bg.right - bar_bg.left - 2).max(0);
                let fill_w = (inner_w as f32 * rms).round() as i32;
                if fill_w > 1 {
                    let bar_fg = RECT {
                        left: bar_bg.left + 1,
                        top: bar_bg.top + 1,
                        right: (bar_bg.left + 1 + fill_w).min(bar_bg.right - 1),
                        bottom: bar_bg.bottom - 1,
                    };
                    FillRect(
                        hdc,
                        &bar_fg,
                        if rms > 0.75 {
                            st.gdi.br_meter_amber
                        } else {
                            st.gdi.br_stamp_green
                        },
                    );
                }
                draw_hairline(y + rms_h);
            }
            y += rms_h + sc(4.0);

            let draw_stepper = |hits: &mut Vec<HitRect>,
                                label: &str,
                                sub: &str,
                                val_ms: u32,
                                env: bool,
                                step_dn: HitAction,
                                step_up: HitAction,
                                y_cur: &mut i32| {
                let rh = sc(46.0);
                if *y_cur + rh > content_top && *y_cur < content_bottom {
                    let btn_w = sc(30.0);
                    let val_w = sc(74.0);
                    let btn_h = sc(25.0);
                    let gap = sc(4.0);
                    let total_w = btn_w * 2 + val_w + gap * 2;
                    let start_x = cx + cw - total_w;
                    let ky = *y_cur + (rh - btn_h) / 2;

                    let dn_rc = RECT { left: start_x, top: ky, right: start_x + btn_w, bottom: ky + btn_h };
                    let val_rc = RECT { left: dn_rc.right + gap, top: ky, right: dn_rc.right + gap + val_w, bottom: ky + btn_h - sc(2.0).max(2) };
                    let up_rc = RECT { left: val_rc.right + gap, top: ky, right: start_x + total_w, bottom: ky + btn_h };

                    let lbl_w = measure_text_w(hdc, st.gdi.font_label, label);
                    let lbl_y = *y_cur + sc(6.0);
                    draw_txt(
                        hdc,
                        st.gdi.font_label,
                        CLR_INK,
                        label,
                        RECT { left: cx, top: lbl_y, right: cx + lbl_w + sc(4.0), bottom: lbl_y + sc(18.0) },
                        DT_LEFT | DT_SINGLELINE,
                    );
                    let mut after_lbl_x = cx + lbl_w + sc(8.0);
                    if env {
                        draw_txt(
                            hdc,
                            st.gdi.font_stamp,
                            CLR_INK_MUTED,
                            "(ENV)",
                            RECT { left: after_lbl_x, top: lbl_y + sc(1.0), right: after_lbl_x + sc(40.0), bottom: lbl_y + sc(16.0) },
                            DT_LEFT | DT_SINGLELINE,
                        );
                        after_lbl_x += sc(40.0);
                    }
                    draw_txt(
                        hdc,
                        st.gdi.font_small,
                        CLR_INK_MUTED,
                        sub,
                        RECT { left: cx, top: lbl_y + sc(18.0), right: start_x - sc(10.0), bottom: lbl_y + sc(35.0) },
                        DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                    draw_leader(after_lbl_x + sc(6.0), start_x - sc(8.0), lbl_y + sc(9.0));

                    let dn_hov = is_hovered(hits.len());
                    draw_keycap(hdc, &st.gdi, dn_rc, "-", if env { KeycapStyle::Muted } else { KeycapStyle::Normal }, dn_hov, s);
                    FillRect(hdc, &val_rc, st.gdi.br_paper_card);
                    FrameRect(hdc, &val_rc, st.gdi.br_hairline);
                    draw_txt(hdc, st.gdi.font_body, CLR_INK, &format!("{val_ms} ms"), val_rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                    let up_hov = is_hovered(hits.len() + 1);
                    draw_keycap(hdc, &st.gdi, up_rc, "+", if env { KeycapStyle::Muted } else { KeycapStyle::Normal }, up_hov, s);

                    if dn_rc.bottom <= content_bottom && dn_rc.top >= content_top {
                        hits.push(HitRect { rect: dn_rc, action: step_dn, disabled: env });
                        hits.push(HitRect { rect: up_rc, action: step_up, disabled: env });
                    }
                    draw_hairline(*y_cur + rh);
                }
                *y_cur += rh + sc(4.0);
            };

            draw_stepper(
                &mut hits,
                "HOLD-MODE PAUSE SPLIT",
                "VAD silence threshold while holding PTT",
                st.draft_cfg.hold_pause_ms,
                st.draft_cfg.overrides.hold_pause_ms,
                HitAction::StepHoldPause(-100),
                HitAction::StepHoldPause(100),
                &mut y,
            );
            draw_stepper(
                &mut hits,
                "TOGGLE-MODE PAUSE SPLIT",
                "VAD silence threshold in hands-free mode",
                st.draft_cfg.toggle_pause_ms,
                st.draft_cfg.overrides.toggle_pause_ms,
                HitAction::StepTogglePause(-100),
                HitAction::StepTogglePause(100),
                &mut y,
            );

            // Offline jfk.wav benchmark row
            let jfk_h = sc(54.0);
            if y + jfk_h > content_top && y < content_bottom {
                let btn_w = sc(146.0);
                let btn_h = sc(28.0);
                let btn = RECT {
                    left: cx + cw - btn_w,
                    top: y + (jfk_h - btn_h) / 2,
                    right: cx + cw,
                    bottom: y + (jfk_h + btn_h) / 2,
                };
                let lbl = "OFFLINE BENCHMARK";
                let lbl_w = measure_text_w(hdc, st.gdi.font_label, lbl);
                let lbl_y = y + sc(6.0);
                draw_txt(
                    hdc,
                    st.gdi.font_label,
                    CLR_INK,
                    lbl,
                    RECT { left: cx, top: lbl_y, right: cx + lbl_w + sc(4.0), bottom: lbl_y + sc(18.0) },
                    DT_LEFT | DT_SINGLELINE,
                );
                let status_str = if st.jfk_status.is_empty() {
                    "Measures local ASR latency & output snippet on jfk.wav"
                } else {
                    st.jfk_status.as_str()
                };
                draw_txt(
                    hdc,
                    st.gdi.font_small,
                    if st.jfk_status.is_empty() { CLR_INK_MUTED } else { CLR_STAMP_GREEN },
                    status_str,
                    RECT { left: cx, top: lbl_y + sc(18.0), right: btn.left - sc(10.0), bottom: y + jfk_h - sc(4.0) },
                    DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS,
                );
                draw_leader(cx + lbl_w + sc(10.0), btn.left - sc(8.0), lbl_y + sc(9.0));
                draw_keycap(hdc, &st.gdi, btn, "RUN JFK.WAV", KeycapStyle::Normal, is_hovered(hits.len()), s);
                if btn.bottom <= content_bottom && btn.top >= content_top {
                    hits.push(HitRect { rect: btn, action: HitAction::RunJfkTest, disabled: false });
                }
                draw_hairline(y + jfk_h);
            }
            y += jfk_h + sc(4.0);
        }
        Tab::ControlsSafety => {
            draw_section_hdr(
                "CONTROLS & SAFETY",
                "Global hotkeys, target-field lock, HUD visibility, and OS injection tuning",
                &mut y,
            );
            draw_ledger_keys(
                &mut hits,
                "HOLD-TO-TALK KEY",
                "Polished dictation · Cancel is always Esc",
                st.draft_cfg.overrides.ptt_key,
                false,
                &[
                    ("RightAlt", HitAction::SetPttKey("RightAlt"), st.draft_cfg.ptt_key == "RightAlt"),
                    ("RightCtrl", HitAction::SetPttKey("RightCtrl"), st.draft_cfg.ptt_key == "RightCtrl"),
                    ("F9", HitAction::SetPttKey("F9"), st.draft_cfg.ptt_key == "F9"),
                ],
                &mut y,
            );
            draw_ledger_keys(
                &mut hits,
                "RAW / VERBATIM KEY",
                "Preserves exact spoken words without filler/punctuation rules",
                st.draft_cfg.overrides.raw_ptt_key,
                false,
                &[
                    ("RightCtrl", HitAction::SetRawPttKey("RightCtrl"), st.draft_cfg.raw_ptt_key == "RightCtrl"),
                    ("F9", HitAction::SetRawPttKey("F9"), st.draft_cfg.raw_ptt_key == "F9"),
                    ("Off", HitAction::SetRawPttKey("Off"), st.draft_cfg.raw_ptt_key.eq_ignore_ascii_case("off")),
                ],
                &mut y,
            );
            draw_toggle_row(
                &mut hits,
                "DOUBLE-TAP LOCK (260 ms)",
                "Double-tap Hold-to-Talk quickly to latch into hands-free mode",
                st.draft_cfg.double_tap_lock,
                st.draft_cfg.overrides.double_tap_lock,
                HitAction::ToggleDoubleTapLock,
                &mut y,
            );
            draw_ledger_keys(
                &mut hits,
                "HANDS-FREE TOGGLE",
                "Press once to start/stop dictation",
                st.draft_cfg.overrides.toggle_key,
                false,
                &[
                    ("Ctrl+Shift+Space", HitAction::SetToggleKey("Ctrl+Shift+Space"), st.draft_cfg.toggle_key == "Ctrl+Shift+Space"),
                    ("F8", HitAction::SetToggleKey("F8"), st.draft_cfg.toggle_key == "F8"),
                ],
                &mut y,
            );
            draw_ledger_keys(
                &mut hits,
                "PASTE AGAIN KEY",
                "Re-injects last transcript on demand",
                st.draft_cfg.overrides.paste_again_key,
                false,
                &[
                    ("Ctrl+Alt+V", HitAction::SetPasteKey("Ctrl+Alt+V"), st.draft_cfg.paste_again_key == "Ctrl+Alt+V"),
                    ("F10", HitAction::SetPasteKey("F10"), st.draft_cfg.paste_again_key == "F10"),
                ],
                &mut y,
            );
            draw_ledger_keys(
                &mut hits,
                "EDIT MODE KEY",
                "Highlight text -> trigger -> speak rewrite command",
                st.draft_cfg.overrides.edit_mode_key,
                false,
                &[
                    ("Ctrl+Alt+E", HitAction::SetEditModeKey("Ctrl+Alt+E"), st.draft_cfg.edit_mode_key == "Ctrl+Alt+E"),
                    ("F9", HitAction::SetEditModeKey("F9"), st.draft_cfg.edit_mode_key == "F9"),
                ],
                &mut y,
            );
            draw_toggle_row(
                &mut hits,
                "ORIGINAL-FIELD LOCK",
                "Hold transcript for Paste Again if focus moves mid-speech",
                st.draft_cfg.lock_focus,
                st.draft_cfg.overrides.lock_focus,
                HitAction::ToggleLockFocus,
                &mut y,
            );
            draw_toggle_row(
                &mut hits,
                "FLOATING HUD VISIBLE",
                "Show translucent command HUD while listening & transcribing",
                st.draft_cfg.hud_visible,
                st.draft_cfg.overrides.hud_visible,
                HitAction::ToggleHudVisible,
                &mut y,
            );
            draw_toggle_row(
                &mut hits,
                "LIVE PREVIEW TEXT",
                "Display partial streaming words on the HUD during speech",
                st.draft_cfg.show_live_preview,
                st.draft_cfg.overrides.show_live_preview,
                HitAction::ToggleLivePreview,
                &mut y,
            );
            draw_ledger_keys(
                &mut hits,
                "SENDINPUT MAX CHARS",
                "Longer text uses atomic Ctrl+V paste",
                st.draft_cfg.overrides.sendinput_max_chars,
                false,
                &[
                    ("40", HitAction::SetSendInputMax(40), st.draft_cfg.sendinput_max_chars == 40),
                    ("80", HitAction::SetSendInputMax(80), st.draft_cfg.sendinput_max_chars == 80),
                    ("160", HitAction::SetSendInputMax(160), st.draft_cfg.sendinput_max_chars == 160),
                    ("0 (Always Paste)", HitAction::SetSendInputMax(0), st.draft_cfg.sendinput_max_chars == 0),
                ],
                &mut y,
            );
            draw_ledger_keys(
                &mut hits,
                "CLIPBOARD RESTORE",
                "Delay before restoring prior clipboard",
                st.draft_cfg.overrides.clipboard_restore_ms,
                false,
                &[
                    ("120 ms", HitAction::SetClipboardRestore(120), st.draft_cfg.clipboard_restore_ms == 120),
                    ("220 ms", HitAction::SetClipboardRestore(220), st.draft_cfg.clipboard_restore_ms == 220),
                    ("400 ms", HitAction::SetClipboardRestore(400), st.draft_cfg.clipboard_restore_ms == 400),
                ],
                &mut y,
            );
            draw_toggle_row(
                &mut hits,
                "LAUNCH AT STARTUP",
                "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\\Crabb",
                st.draft_cfg.start_with_windows,
                st.draft_cfg.overrides.start_with_windows,
                HitAction::ToggleStartWithWindows,
                &mut y,
            );

            // Opt-in BYOK Edit Mode + Windows Credential Manager
            y += sc(6.0);
            draw_section_hdr(
                "EDIT MODE BYOK (OPT-IN)",
                "Off by default — API key stored solely in Windows Credential Manager",
                &mut y,
            );
            draw_toggle_row(
                &mut hits,
                "BYOK CLOUD REWRITE",
                "When ON, Edit Mode calls your OpenAI-compatible endpoint (3 s timeout)",
                st.draft_cfg.byok_enabled,
                st.draft_cfg.overrides.byok_enabled,
                HitAction::ToggleByokEnabled,
                &mut y,
            );

            let ep_h = sc(44.0);
            if y + ep_h > content_top && y < content_bottom {
                draw_txt(
                    hdc,
                    st.gdi.font_label,
                    CLR_INK,
                    "ENDPOINT URL",
                    RECT { left: cx, top: y + sc(2.0), right: cx + cw, bottom: y + sc(18.0) },
                    DT_LEFT | DT_SINGLELINE,
                );
                let box_rc = RECT { left: cx, top: y + sc(20.0), right: cx + cw, bottom: y + sc(42.0) };
                FillRect(hdc, &box_rc, st.gdi.br_paper_card);
                FrameRect(hdc, &box_rc, st.gdi.br_ink);
                st.byok_endpoint_rect = RECT {
                    left: box_rc.left + sc(4.0),
                    top: box_rc.top + sc(2.0),
                    right: box_rc.right - sc(4.0),
                    bottom: box_rc.bottom - sc(2.0),
                };
            }
            y += ep_h + sc(6.0);

            let key_row_h = sc(48.0);
            if y + key_row_h > content_top && y < content_bottom {
                let status_lbl = if st.byok_key_present {
                    "API KEY (CREDENTIAL STORED)"
                } else {
                    "API KEY (NONE STORED)"
                };
                draw_txt(
                    hdc,
                    st.gdi.font_label,
                    if st.byok_key_present { CLR_STAMP_GREEN } else { CLR_INK },
                    status_lbl,
                    RECT { left: cx, top: y + sc(2.0), right: cx + cw, bottom: y + sc(18.0) },
                    DT_LEFT | DT_SINGLELINE,
                );
                let clear_w = sc(64.0);
                let save_w = sc(78.0);
                let gap = sc(6.0);
                let clear_rc = RECT {
                    left: cx + cw - clear_w,
                    top: y + sc(20.0),
                    right: cx + cw,
                    bottom: y + sc(44.0),
                };
                let save_rc = RECT {
                    left: clear_rc.left - gap - save_w,
                    top: y + sc(20.0),
                    right: clear_rc.left - gap,
                    bottom: y + sc(44.0),
                };
                let box_rc = RECT {
                    left: cx,
                    top: y + sc(20.0),
                    right: save_rc.left - gap,
                    bottom: y + sc(44.0),
                };
                FillRect(hdc, &box_rc, st.gdi.br_paper_card);
                FrameRect(hdc, &box_rc, st.gdi.br_ink);
                st.byok_key_rect = RECT {
                    left: box_rc.left + sc(4.0),
                    top: box_rc.top + sc(2.0),
                    right: box_rc.right - sc(4.0),
                    bottom: box_rc.bottom - sc(2.0),
                };
                draw_keycap(hdc, &st.gdi, save_rc, "SAVE KEY", KeycapStyle::Selected, is_hovered(hits.len()), s);
                draw_keycap(
                    hdc,
                    &st.gdi,
                    clear_rc,
                    "CLEAR",
                    if st.byok_key_present { KeycapStyle::Normal } else { KeycapStyle::Muted },
                    is_hovered(hits.len() + 1),
                    s,
                );
                if save_rc.bottom <= content_bottom && save_rc.top >= content_top {
                    hits.push(HitRect { rect: save_rc, action: HitAction::SaveByokKey, disabled: false });
                    hits.push(HitRect { rect: clear_rc, action: HitAction::ClearByokKey, disabled: !st.byok_key_present });
                }
            }
            y += key_row_h + sc(4.0);
            if !st.byok_status.is_empty() && y + sc(20.0) > content_top && y < content_bottom {
                draw_txt(
                    hdc,
                    st.gdi.font_small,
                    CLR_STAMP_GREEN,
                    &st.byok_status,
                    RECT { left: cx, top: y, right: cx + cw, bottom: y + sc(18.0) },
                    DT_LEFT | DT_SINGLELINE,
                );
                y += sc(20.0);
            }
        }
        Tab::WordsRules => {
            draw_section_hdr(
                "WORDS & RULES",
                "Deterministic cleanup & live dictionary/snippets (trigger => replacement)",
                &mut y,
            );
            draw_toggle_row(
                &mut hits,
                "STRIP FILLERS",
                "Removes um, uh, er, ah, hmm while preserving real words",
                st.draft_cfg.strip_fillers,
                st.draft_cfg.overrides.strip_fillers,
                HitAction::ToggleStripFillers,
                &mut y,
            );
            draw_toggle_row(
                &mut hits,
                "COLLAPSE STUTTERS",
                "Collapses immediate repeats ('the, the build' -> 'the build')",
                st.draft_cfg.collapse_stutters,
                st.draft_cfg.overrides.collapse_stutters,
                HitAction::ToggleCollapseStutters,
                &mut y,
            );
            draw_toggle_row(
                &mut hits,
                "STRIP NOISE TAGS",
                "Removes [BLANK_AUDIO], (music), *sighs*, and silence artifacts",
                st.draft_cfg.strip_tags,
                st.draft_cfg.overrides.strip_tags,
                HitAction::ToggleStripTags,
                &mut y,
            );
            draw_toggle_row(
                &mut hits,
                "SPOKEN PUNCTUATION",
                "Converts 'new line', 'period', 'comma', 'question mark' deterministically",
                st.draft_cfg.spoken_punctuation,
                st.draft_cfg.overrides.spoken_punctuation,
                HitAction::ToggleSpokenPunctuation,
                &mut y,
            );

            let box_h = sc(68.0);
            let label_h = sc(18.0);
            let row_gap = sc(10.0);
            for (idx, lbl) in [
                "VOCAB.TXT (live-wired via TinyASR context biasing)",
                "DICTIONARY.TXT (trigger => replacement)",
                "SNIPPETS.TXT (trigger => replacement)",
            ]
            .iter()
            .enumerate()
            {
                if y + label_h > content_top && y < content_bottom {
                    draw_txt(
                        hdc,
                        st.gdi.font_label,
                        CLR_INK,
                        lbl,
                        RECT { left: cx, top: y, right: cx + cw, bottom: y + label_h },
                        DT_LEFT | DT_SINGLELINE,
                    );
                }
                let edit_top = y + label_h + sc(3.0);
                let border_rc = RECT {
                    left: cx,
                    top: edit_top,
                    right: cx + cw,
                    bottom: edit_top + box_h,
                };
                if border_rc.bottom > content_top && border_rc.top < content_bottom {
                    FillRect(hdc, &border_rc, st.gdi.br_paper_card);
                    FrameRect(hdc, &border_rc, st.gdi.br_ink);
                }
                st.words_edit_rects[idx] = RECT {
                    left: border_rc.left + sc(4.0),
                    top: border_rc.top + sc(3.0),
                    right: border_rc.right - sc(4.0),
                    bottom: border_rc.bottom - sc(3.0),
                };
                y = edit_top + box_h + row_gap;
            }

            let btn_h = sc(28.0);
            if y + btn_h > content_top && y < content_bottom {
                let btn = RECT { left: cx, top: y, right: cx + sc(136.0), bottom: y + btn_h };
                draw_keycap(hdc, &st.gdi, btn, "OPEN FOLDER", KeycapStyle::Normal, is_hovered(hits.len()), s);
                if btn.bottom <= content_bottom && btn.top >= content_top {
                    hits.push(HitRect { rect: btn, action: HitAction::OpenCrabbFolder, disabled: false });
                }
            }
            y += btn_h + sc(8.0);
        }
        Tab::History => {
            draw_section_hdr(
                "DICTATION HISTORY",
                "Last 500 local transcriptions in AppData\\Crabb\\history.jsonl",
                &mut y,
            );
            let bar_h = sc(28.0);
            if y + bar_h > content_top && y < content_bottom {
                let clr_w = sc(76.0);
                let ref_w = sc(76.0);
                let gap = sc(6.0);
                let clr_rc = RECT { left: cx + cw - clr_w, top: y, right: cx + cw, bottom: y + bar_h };
                let ref_rc = RECT { left: clr_rc.left - gap - ref_w, top: y, right: clr_rc.left - gap, bottom: y + bar_h };
                let search_box = RECT { left: cx, top: y, right: ref_rc.left - gap, bottom: y + bar_h - sc(2.0) };
                FillRect(hdc, &search_box, st.gdi.br_paper_card);
                FrameRect(hdc, &search_box, st.gdi.br_ink);
                st.hist_search_rect = RECT {
                    left: search_box.left + sc(4.0),
                    top: search_box.top + sc(3.0),
                    right: search_box.right - sc(4.0),
                    bottom: search_box.bottom - sc(3.0),
                };
                draw_keycap(hdc, &st.gdi, ref_rc, "REFRESH", KeycapStyle::Normal, is_hovered(hits.len()), s);
                draw_keycap(hdc, &st.gdi, clr_rc, "CLEAR", KeycapStyle::Normal, is_hovered(hits.len() + 1), s);
                if ref_rc.bottom <= content_bottom && ref_rc.top >= content_top {
                    hits.push(HitRect { rect: ref_rc, action: HitAction::RefreshHistory, disabled: false });
                    hits.push(HitRect { rect: clr_rc, action: HitAction::ClearHistory, disabled: false });
                }
            }
            y += bar_h + sc(10.0);

            let filtered = filter_history(&st.history_entries, &st.hist_search_query);
            if filtered.is_empty() {
                if y + sc(28.0) > content_top && y < content_bottom {
                    draw_txt(
                        hdc,
                        st.gdi.font_body,
                        CLR_INK_MUTED,
                        "No history entries yet. Dictate with Right Alt to populate.",
                        RECT { left: cx, top: y, right: cx + cw, bottom: y + sc(24.0) },
                        DT_LEFT | DT_SINGLELINE,
                    );
                }
                y += sc(28.0);
            } else {
                for (idx, item) in filtered.iter().enumerate() {
                    let row_h = sc(58.0);
                    if y + row_h > content_top && y < content_bottom {
                        let card = RECT { left: cx, top: y, right: cx + cw, bottom: y + row_h - sc(4.0) };
                        FillRect(hdc, &card, st.gdi.br_paper_card);
                        FrameRect(hdc, &card, st.gdi.br_hairline);

                        let copy_w = sc(58.0);
                        let copy_h = sc(24.0);
                        let copy_rc = RECT {
                            left: card.right - sc(8.0) - copy_w,
                            top: card.top + sc(6.0),
                            right: card.right - sc(8.0),
                            bottom: card.top + sc(6.0) + copy_h,
                        };
                        let meta = format!("{} · {} · {}ms", item.formatted_time(), item.mode, item.asr_ms);
                        draw_txt(
                            hdc,
                            st.gdi.font_stamp,
                            CLR_INK_MUTED,
                            &meta,
                            RECT { left: card.left + sc(8.0), top: card.top + sc(5.0), right: copy_rc.left - sc(8.0), bottom: card.top + sc(21.0) },
                            DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
                        );
                        let single_line = item.text.replace('\n', " ↵ ");
                        draw_txt(
                            hdc,
                            st.gdi.font_body,
                            CLR_INK,
                            &single_line,
                            RECT { left: card.left + sc(8.0), top: card.top + sc(24.0), right: copy_rc.left - sc(8.0), bottom: card.bottom - sc(4.0) },
                            DT_LEFT | DT_SINGLELINE | DT_END_ELLIPSIS,
                        );
                        draw_keycap(hdc, &st.gdi, copy_rc, "COPY", KeycapStyle::Normal, is_hovered(hits.len()), s);
                        if copy_rc.bottom <= content_bottom && copy_rc.top >= content_top {
                            hits.push(HitRect { rect: copy_rc, action: HitAction::CopyHistoryEntry(idx), disabled: false });
                        }
                    }
                    y += row_h;
                }
            }
        }
        Tab::Scratchpad => {
            draw_section_hdr(
                "SCRATCHPAD DESK",
                "Distraction-free local pad (AppData\\Crabb\\scratchpad.md) — auto-saved",
                &mut y,
            );
            let btn_h = sc(26.0);
            let pad_bottom = (content_bottom - sc(16.0) - btn_h - sc(8.0)).max(y + sc(120.0));
            let box_rc = RECT { left: cx, top: y, right: cx + cw, bottom: pad_bottom };
            if box_rc.bottom > content_top && box_rc.top < content_bottom {
                FillRect(hdc, &box_rc, st.gdi.br_paper_card);
                // Vintage typewriter sheet red vertical margin line
                let margin_x = box_rc.left + sc(18.0);
                SelectObject(hdc, st.gdi.pen_red);
                MoveToEx(hdc, margin_x, box_rc.top + 1, null_mut());
                LineTo(hdc, margin_x, box_rc.bottom - 1);
                FrameRect(hdc, &box_rc, st.gdi.br_ink);
                st.scratchpad_rect = RECT {
                    left: margin_x + sc(8.0),
                    top: box_rc.top + sc(6.0),
                    right: box_rc.right - sc(6.0),
                    bottom: box_rc.bottom - sc(6.0),
                };
            }
            y = pad_bottom + sc(8.0);
            if y + btn_h > content_top && y < content_bottom {
                let copy_rc = RECT { left: cx, top: y, right: cx + sc(104.0), bottom: y + btn_h };
                let clr_rc = RECT { left: copy_rc.right + sc(8.0), top: y, right: copy_rc.right + sc(8.0) + sc(84.0), bottom: y + btn_h };
                let ins_rc = RECT { left: clr_rc.right + sc(8.0), top: y, right: clr_rc.right + sc(8.0) + sc(124.0), bottom: y + btn_h };
                draw_keycap(hdc, &st.gdi, copy_rc, "COPY ALL", KeycapStyle::Normal, is_hovered(hits.len()), s);
                draw_keycap(hdc, &st.gdi, clr_rc, "CLEAR", KeycapStyle::Normal, is_hovered(hits.len() + 1), s);
                draw_keycap(hdc, &st.gdi, ins_rc, "INSERT LAST", KeycapStyle::Selected, is_hovered(hits.len() + 2), s);
                let is_animating = !st.scratchpad_target_text.is_empty() || st.scratchpad_typing_live;
                let pad_status = if is_animating {
                    "CARRIAGE: TYPING _"
                } else {
                    "HOLD RIGHT ALT TO DICTATE HERE"
                };
                draw_txt(
                    hdc,
                    st.gdi.font_small,
                    if is_animating { CLR_RIBBON_RED } else { CLR_INK_MUTED },
                    pad_status,
                    RECT { left: ins_rc.right + sc(12.0), top: y, right: cx + cw, bottom: y + btn_h },
                    DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                if copy_rc.bottom <= content_bottom && copy_rc.top >= content_top {
                    hits.push(HitRect { rect: copy_rc, action: HitAction::CopyScratchpad, disabled: false });
                    hits.push(HitRect { rect: clr_rc, action: HitAction::ClearScratchpad, disabled: false });
                    hits.push(HitRect { rect: ins_rc, action: HitAction::InsertLastToScratchpad, disabled: false });
                }
            }
            y += btn_h + sc(8.0);
        }
        Tab::Diagnostics => {
            draw_section_hdr(
                "DIAGNOSTICS",
                "Privacy-first telemetry & local WAV dumps (disabled by default)",
                &mut y,
            );
            draw_toggle_row(
                &mut hits,
                "DIAGNOSTIC RECORDING",
                "Off by default — zero disk writes unless enabled (CRABB_DIAG)",
                st.draft_cfg.diag_enabled,
                st.draft_cfg.overrides.diag_enabled,
                HitAction::ToggleDiagEnabled,
                &mut y,
            );

            let btn_h = sc(28.0);
            if y + btn_h > content_top && y < content_bottom {
                let gap = sc(8.0);
                let bw = (cw - gap * 3) / 4;
                let b1 = RECT { left: cx, top: y, right: cx + bw, bottom: y + btn_h };
                let b2 = RECT { left: b1.right + gap, top: y, right: b1.right + gap + bw, bottom: y + btn_h };
                let b3 = RECT { left: b2.right + gap, top: y, right: b2.right + gap + bw, bottom: y + btn_h };
                let b4 = RECT { left: b3.right + gap, top: y, right: cx + cw, bottom: y + btn_h };

                draw_keycap(hdc, &st.gdi, b1, "OPEN DIAG/", KeycapStyle::Normal, is_hovered(hits.len()), s);
                draw_keycap(hdc, &st.gdi, b2, "CLEAR DUMPS", KeycapStyle::Normal, is_hovered(hits.len() + 1), s);
                draw_keycap(hdc, &st.gdi, b3, "COPY SPECS", KeycapStyle::Normal, is_hovered(hits.len() + 2), s);
                let rst_lbl = if st.reset_armed { "CONFIRM RESET?" } else { "RESET DEFAULTS" };
                draw_keycap(
                    hdc,
                    &st.gdi,
                    b4,
                    rst_lbl,
                    if st.reset_armed { KeycapStyle::Selected } else { KeycapStyle::Normal },
                    is_hovered(hits.len() + 3),
                    s,
                );

                if b1.bottom <= content_bottom && b1.top >= content_top {
                    hits.push(HitRect { rect: b1, action: HitAction::OpenDiagFolder, disabled: false });
                    hits.push(HitRect { rect: b2, action: HitAction::ClearDiagDumps, disabled: false });
                    hits.push(HitRect { rect: b3, action: HitAction::CopyPcSpecs, disabled: false });
                    hits.push(HitRect { rect: b4, action: HitAction::ResetDefaultsClick, disabled: false });
                }
            }
            y += btn_h + sc(10.0);

            if !st.diag_status.is_empty() && y + sc(22.0) > content_top && y < content_bottom {
                draw_txt(
                    hdc,
                    st.gdi.font_small,
                    CLR_METER_AMBER,
                    &st.diag_status,
                    RECT { left: cx, top: y, right: cx + cw, bottom: y + sc(20.0) },
                    DT_LEFT | DT_SINGLELINE,
                );
                y += sc(22.0);
            }

            let info_h = sc(124.0);
            if y + info_h > content_top && y < content_bottom {
                let card = RECT { left: cx, top: y, right: cx + cw, bottom: y + info_h };
                FillRect(hdc, &card, st.gdi.br_paper_card);
                FrameRect(hdc, &card, st.gdi.br_ink);
                let cores = physical_core_count();
                let threads = cores.clamp(1, 4);
                let ram_gb = st.pc_specs.total_ram_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                let gpu = st
                    .pc_specs
                    .gpus
                    .first()
                    .map(|g| g.name.as_str())
                    .unwrap_or("Unavailable");
                let info = format!(
                    "OS:  {} {} ({})\nCPU: {} ({}c / {}t · TinyASR threads: {})\nRAM: {:.1} GB total · WASAPI Mix: {}\nGPU: {}",
                    st.pc_specs.os_name,
                    st.pc_specs.os_display_version,
                    st.pc_specs.arch,
                    st.pc_specs.cpu_name,
                    cores,
                    st.pc_specs.logical_threads,
                    threads,
                    ram_gb,
                    st.mix_format,
                    gpu,
                );
                draw_txt(
                    hdc,
                    st.gdi.font_mono,
                    CLR_INK,
                    &info,
                    RECT { left: cx + sc(12.0), top: y + sc(10.0), right: cx + cw - sc(12.0), bottom: y + info_h - sc(8.0) },
                    DT_LEFT | DT_WORDBREAK,
                );
            }
            y += info_h + sc(8.0);
        }
    }

    st.hits.extend(hits);
    let total_content_h = (y - y_start) + sc(20.0);
    st.max_scroll_y = (total_content_h - content_bottom).max(0);
    if st.scroll_y > st.max_scroll_y {
        st.scroll_y = st.max_scroll_y;
    }

    // 4. Carriage-Ruler Footer (|·|·|·| tick scale, RAM + 60x5 meter, COMMIT, boxed ink stamp, keycaps)
    let footer_rc = RECT {
        left: 0,
        top: content_bottom,
        right: client.right,
        bottom: client.bottom,
    };
    FillRect(hdc, &footer_rc, paper_br);

    // Top edge baseline + typewriter ruler tick scale (|·|·|·|)
    SelectObject(hdc, st.gdi.pen_ink);
    MoveToEx(hdc, 0, content_bottom, null_mut());
    LineTo(hdc, client.right, content_bottom);

    let tick_step = sc(10.0).max(8);
    let mut tx = sc(6.0);
    let mut tick_i = 0usize;
    while tx < client.right {
        if tick_i % 4 == 0 {
            SelectObject(hdc, st.gdi.pen_ink);
            MoveToEx(hdc, tx, content_bottom + 1, null_mut());
            LineTo(hdc, tx, content_bottom + sc(6.0).max(5));
        } else {
            SelectObject(hdc, st.gdi.pen_muted);
            MoveToEx(hdc, tx, content_bottom + 1, null_mut());
            LineTo(hdc, tx, content_bottom + sc(3.0).max(2));
        }
        tx += tick_step;
        tick_i += 1;
    }

    // Footer action keycaps on the right
    let key_h = sc(28.0);
    let key_y = content_bottom + sc(14.0);
    let apply_w = sc(84.0);
    let unload_w = sc(84.0);
    let apply_rc = RECT {
        left: client.right - sc(14.0) - apply_w,
        top: key_y,
        right: client.right - sc(14.0),
        bottom: key_y + key_h,
    };
    let unload_rc = RECT {
        left: apply_rc.left - sc(8.0) - unload_w,
        top: key_y,
        right: apply_rc.left - sc(8.0),
        bottom: key_y + key_h,
    };

    let mem = process_mem_stats();
    let ws_mb = mem.working_set_bytes as f64 / (1024.0 * 1024.0);
    let commit_mb = mem.commit_bytes as f64 / (1024.0 * 1024.0);
    let loaded = st.model_loaded.load(Ordering::Acquire);
    let busy = st.asr_busy.load(Ordering::Acquire);

    // RAM <ws> MB
    let mut fx = sc(14.0);
    let fy_top = content_bottom + sc(12.0);
    let fy_bot = client.bottom - sc(4.0);

    let ram_txt = format!("RAM {ws_mb:.1} MB");
    let ram_w = measure_text_w(hdc, st.gdi.font_body, &ram_txt) + sc(2.0);
    draw_txt(
        hdc,
        st.gdi.font_body,
        CLR_INK,
        &ram_txt,
        RECT { left: fx, top: fy_top, right: fx + ram_w, bottom: fy_bot },
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );
    fx += ram_w + sc(8.0);

    // Compact 60x5 px block meter (green <=200 MB, amber 200-400 MB, red >400 MB)
    let meter_w = sc(60.0);
    let meter_h = sc(5.0).max(5);
    let meter_y = fy_top + ((fy_bot - fy_top) - meter_h) / 2;
    let meter_rc = RECT {
        left: fx,
        top: meter_y,
        right: fx + meter_w,
        bottom: meter_y + meter_h,
    };
    FillRect(hdc, &meter_rc, st.gdi.br_paper_card);
    FrameRect(hdc, &meter_rc, st.gdi.br_ink);
    let meter_br = if ws_mb <= 200.0 {
        st.gdi.br_stamp_green
    } else if ws_mb <= 400.0 {
        st.gdi.br_meter_amber
    } else {
        st.gdi.br_ribbon_red
    };
    let inner_w = (meter_w - 2).max(1);
    let fill_w = ((ws_mb / 500.0).clamp(0.05, 1.0) * inner_w as f64).round() as i32;
    FillRect(
        hdc,
        &RECT {
            left: meter_rc.left + 1,
            top: meter_rc.top + 1,
            right: (meter_rc.left + 1 + fill_w).min(meter_rc.right - 1),
            bottom: meter_rc.bottom - 1,
        },
        meter_br,
    );
    fx += meter_w + sc(10.0);

    // COMMIT <c> MB
    let commit_txt = format!("COMMIT {commit_mb:.1} MB");
    let commit_w = measure_text_w(hdc, st.gdi.font_body, &commit_txt) + sc(2.0);
    draw_txt(
        hdc,
        st.gdi.font_body,
        CLR_INK_MUTED,
        &commit_txt,
        RECT { left: fx, top: fy_top, right: fx + commit_w, bottom: fy_bot },
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );
    fx += commit_w + sc(10.0);

    // Untruncated boxed ink stamp: [UNLOADED], [LOADED · 42s], or [LOADING]
    let (stamp_txt, stamp_clr, stamp_br) = if loaded {
        let limit = st.idle_unload_secs.load(Ordering::Acquire);
        let txt = if limit > 0 {
            let last = st.last_activity_unix_ms.load(Ordering::Acquire);
            let elapsed = now_unix_ms().saturating_sub(last) / 1000;
            let rem = limit.saturating_sub(elapsed);
            format!("[LOADED · {rem}s]")
        } else {
            "[LOADED]".to_string()
        };
        (txt, CLR_STAMP_GREEN, st.gdi.br_stamp_green)
    } else if busy {
        ("[LOADING]".to_string(), CLR_METER_AMBER, st.gdi.br_meter_amber)
    } else {
        ("[UNLOADED]".to_string(), CLR_INK_MUTED, st.gdi.br_key_shadow)
    };
    let stamp_w = measure_text_w(hdc, st.gdi.font_stamp, &stamp_txt) + sc(14.0);
    let stamp_h = sc(20.0);
    let stamp_y = fy_top + ((fy_bot - fy_top) - stamp_h) / 2;
    let stamp_rc = RECT {
        left: fx,
        top: stamp_y,
        right: (fx + stamp_w).min(unload_rc.left - sc(8.0)),
        bottom: stamp_y + stamp_h,
    };
    draw_ink_stamp(hdc, &st.gdi, stamp_rc, &stamp_txt, stamp_clr, stamp_br);

    if let Some((is_err, msg)) = &st.apply_feedback {
        let fb_left = stamp_rc.right + sc(8.0);
        if unload_rc.left - fb_left > sc(40.0) {
            draw_txt(
                hdc,
                st.gdi.font_stamp,
                if *is_err { CLR_METER_AMBER } else { CLR_STAMP_GREEN },
                msg,
                RECT { left: fb_left, top: fy_top, right: unload_rc.left - sc(6.0), bottom: fy_bot },
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }
    }

    // Footer buttons: UNLOAD (muted when !loaded), APPLY (red when dirty)
    let unload_idx = st.hits.len();
    draw_keycap(
        hdc,
        &st.gdi,
        unload_rc,
        "UNLOAD",
        if loaded { KeycapStyle::Normal } else { KeycapStyle::Muted },
        prev_hover == Some(unload_idx),
        s,
    );
    st.hits.push(HitRect {
        rect: unload_rc,
        action: HitAction::UnloadNow,
        disabled: !loaded,
    });

    let dirty = st.is_dirty();
    let apply_idx = st.hits.len();
    draw_keycap(
        hdc,
        &st.gdi,
        apply_rc,
        "APPLY",
        if dirty { KeycapStyle::DirtyRed } else { KeycapStyle::Muted },
        prev_hover == Some(apply_idx),
        s,
    );
    st.hits.push(HitRect {
        rect: apply_rc,
        action: HitAction::ApplyChanges,
        disabled: !dirty,
    });
}
