#![allow(dead_code)]

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::win32::{
    total_physical_ram_mb, wide, GetModuleFileNameW, MoveFileExW, RegCloseKey, RegDeleteValueW,
    RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE,
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, REG_SZ,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EffectiveRamTier {
    Low,
    Pro,
}

impl EffectiveRamTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Pro => "pro",
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct EnvOverrides {
    pub ram_tier: bool,
    pub model: bool,
    pub language: bool,
    pub beam: bool,
    pub idle_unload_secs: bool,
    pub mic_device: bool,
    pub warm_mic: bool,
    pub hold_pause_ms: bool,
    pub toggle_pause_ms: bool,
    pub ptt_key: bool,
    pub raw_ptt_key: bool,
    pub toggle_key: bool,
    pub paste_again_key: bool,
    pub edit_mode_key: bool,
    pub double_tap_lock: bool,
    pub double_tap_window_ms: bool,
    pub lock_focus: bool,
    pub hud_visible: bool,
    pub show_live_preview: bool,
    pub sendinput_max_chars: bool,
    pub clipboard_restore_ms: bool,
    pub start_with_windows: bool,
    pub strip_fillers: bool,
    pub collapse_stutters: bool,
    pub strip_tags: bool,
    pub spoken_punctuation: bool,
    pub diag_enabled: bool,
    pub byok_enabled: bool,
    pub byok_endpoint: bool,
    pub byok_model: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AppConfig {
    // [engine]
    pub ram_tier: String,
    pub model: String,
    pub language: String,
    pub beam: usize,
    pub idle_unload_secs: u64,

    // [audio]
    pub mic_device: String,
    pub warm_mic: bool,
    pub hold_pause_ms: u32,
    pub toggle_pause_ms: u32,

    // [controls]
    pub ptt_key: String,
    pub raw_ptt_key: String,
    pub toggle_key: String,
    pub paste_again_key: String,
    pub edit_mode_key: String,
    pub double_tap_lock: bool,
    pub double_tap_window_ms: u32,
    pub lock_focus: bool,
    pub hud_visible: bool,
    pub show_live_preview: bool,
    pub sendinput_max_chars: usize,
    pub clipboard_restore_ms: u32,
    pub start_with_windows: bool,

    // [cleanup]
    pub strip_fillers: bool,
    pub collapse_stutters: bool,
    pub strip_tags: bool,
    pub spoken_punctuation: bool,

    // [diag]
    pub diag_enabled: bool,

    // [byok]
    pub byok_enabled: bool,
    pub byok_endpoint: String,
    pub byok_model: String,

    pub overrides: EnvOverrides,
}

impl AppConfig {
    pub fn default_for_ram_mb(ram_mb: u64) -> Self {
        let low = ram_mb <= 4096;
        Self {
            ram_tier: "auto".to_string(),
            model: "auto".to_string(),
            language: "en".to_string(),
            beam: 4,
            idle_unload_secs: if low { 30 } else { 60 },
            mic_device: "default".to_string(),
            warm_mic: false,
            hold_pause_ms: 1600,
            toggle_pause_ms: 1080,
            ptt_key: "RightAlt".to_string(),
            raw_ptt_key: "RightCtrl".to_string(),
            toggle_key: "Ctrl+Shift+Space".to_string(),
            paste_again_key: "Ctrl+Alt+V".to_string(),
            edit_mode_key: "Ctrl+Alt+E".to_string(),
            double_tap_lock: true,
            double_tap_window_ms: 260,
            lock_focus: false,
            hud_visible: true,
            show_live_preview: true,
            sendinput_max_chars: 80,
            clipboard_restore_ms: 220,
            start_with_windows: false,
            strip_fillers: true,
            collapse_stutters: true,
            strip_tags: true,
            spoken_punctuation: true,
            diag_enabled: false,
            byok_enabled: false,
            byok_endpoint: "https://api.openai.com/v1/chat/completions".to_string(),
            byok_model: "gpt-4o-mini".to_string(),
            overrides: EnvOverrides::default(),
        }
    }

    pub fn effective_ram_tier_with_mb(&self, ram_mb: u64) -> EffectiveRamTier {
        match self.ram_tier.trim().to_ascii_lowercase().as_str() {
            "low" => EffectiveRamTier::Low,
            "pro" => EffectiveRamTier::Pro,
            _ => {
                if ram_mb <= 4096 {
                    EffectiveRamTier::Low
                } else {
                    EffectiveRamTier::Pro
                }
            }
        }
    }

    pub fn effective_ram_tier(&self) -> EffectiveRamTier {
        self.effective_ram_tier_with_mb(total_physical_ram_mb())
    }

    pub fn load() -> Self {
        let ram_mb = total_physical_ram_mb();
        let path = config_file_path();
        Self::load_with_env_from(path.as_deref(), ram_mb, |k| std::env::var(k).ok())
    }

    pub fn load_with_env_from<F>(path: Option<&Path>, ram_mb: u64, env_fn: F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let mut cfg = Self::default_for_ram_mb(ram_mb);
        let mut explicit_idle_unload = false;

        if let Some(p) = path {
            if let Ok(content) = fs::read_to_string(p) {
                cfg.apply_ini_str(&content, &mut explicit_idle_unload);
            }
        }

        if !explicit_idle_unload {
            cfg.idle_unload_secs = match cfg.effective_ram_tier_with_mb(ram_mb) {
                EffectiveRamTier::Low => 30,
                EffectiveRamTier::Pro => 60,
            };
        }

        cfg.apply_env_overrides(env_fn);
        cfg
    }

    fn apply_ini_str(&mut self, content: &str, explicit_idle_unload: &mut bool) {
        let mut section = String::new();
        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if line.starts_with('[') {
                if let Some(end) = line.find(']') {
                    section = line[1..end].trim().to_ascii_lowercase();
                }
                continue;
            }
            let Some((k_raw, v_raw)) = line.split_once('=') else {
                continue;
            };
            let key = k_raw.trim().to_ascii_lowercase();
            let val = strip_inline_comment(v_raw).trim();
            if val.is_empty() {
                continue;
            }

            match (section.as_str(), key.as_str()) {
                ("engine", "ram_tier") => {
                    let norm = val.to_ascii_lowercase();
                    if matches!(norm.as_str(), "auto" | "low" | "pro") {
                        self.ram_tier = norm;
                    }
                }
                ("engine", "model") => {
                    // Upgrade legacy Moonshine model defaults cleanly to TinyASR auto-selection
                    let lower = val.to_ascii_lowercase();
                    if lower.starts_with("moonshine-") || lower.ends_with(".bin") {
                        self.model = "auto".to_string();
                    } else {
                        self.model = val.to_string();
                    }
                }
                ("engine", "language") => self.language = val.to_ascii_lowercase(),
                ("engine", "beam") => {
                    if let Ok(n) = val.parse::<usize>() {
                        self.beam = if n <= 1 { 1 } else { n.clamp(1, 8) };
                    }
                }
                ("engine", "idle_unload_secs") => {
                    if let Ok(n) = val.parse::<u64>() {
                        self.idle_unload_secs = n.min(86_400);
                        *explicit_idle_unload = true;
                    }
                }
                ("audio", "mic_device") => self.mic_device = val.to_string(),
                ("audio", "warm_mic") => {
                    if let Some(b) = parse_bool(val) {
                        self.warm_mic = b;
                    }
                }
                ("audio", "hold_pause_ms") => {
                    if let Ok(n) = val.parse::<u32>() {
                        self.hold_pause_ms = n.clamp(200, 10_000);
                    }
                }
                ("audio", "toggle_pause_ms") => {
                    if let Ok(n) = val.parse::<u32>() {
                        self.toggle_pause_ms = n.clamp(200, 10_000);
                    }
                }
                ("controls", "ptt_key") => self.ptt_key = val.to_string(),
                ("controls", "raw_ptt_key") => self.raw_ptt_key = val.to_string(),
                ("controls", "toggle_key") => self.toggle_key = val.to_string(),
                ("controls", "paste_again_key") => self.paste_again_key = val.to_string(),
                ("controls", "edit_mode_key") => self.edit_mode_key = val.to_string(),
                ("controls", "double_tap_lock") => {
                    if let Some(b) = parse_bool(val) {
                        self.double_tap_lock = b;
                    }
                }
                ("controls", "double_tap_window_ms") => {
                    if let Ok(n) = val.parse::<u32>() {
                        self.double_tap_window_ms = n.clamp(120, 600);
                    }
                }
                ("controls", "lock_focus") => {
                    if let Some(b) = parse_bool(val) {
                        self.lock_focus = b;
                    }
                }
                ("controls", "hud_visible") => {
                    if let Some(b) = parse_bool(val) {
                        self.hud_visible = b;
                    }
                }
                ("controls", "show_live_preview") => {
                    if let Some(b) = parse_bool(val) {
                        self.show_live_preview = b;
                    }
                }
                ("controls", "sendinput_max_chars") => {
                    if let Ok(n) = val.parse::<usize>() {
                        self.sendinput_max_chars = n.clamp(0, 2000);
                    }
                }
                ("controls", "clipboard_restore_ms") => {
                    if let Ok(n) = val.parse::<u32>() {
                        self.clipboard_restore_ms = n.clamp(50, 5000);
                    }
                }
                ("controls", "start_with_windows") => {
                    if let Some(b) = parse_bool(val) {
                        self.start_with_windows = b;
                    }
                }
                ("cleanup", "strip_fillers") => {
                    if let Some(b) = parse_bool(val) {
                        self.strip_fillers = b;
                    }
                }
                ("cleanup", "collapse_stutters") => {
                    if let Some(b) = parse_bool(val) {
                        self.collapse_stutters = b;
                    }
                }
                ("cleanup", "strip_tags") => {
                    if let Some(b) = parse_bool(val) {
                        self.strip_tags = b;
                    }
                }
                ("cleanup", "spoken_punctuation") => {
                    if let Some(b) = parse_bool(val) {
                        self.spoken_punctuation = b;
                    }
                }
                ("diag", "enabled") => {
                    if let Some(b) = parse_bool(val) {
                        self.diag_enabled = b;
                    }
                }
                ("byok", "enabled") => {
                    if let Some(b) = parse_bool(val) {
                        self.byok_enabled = b;
                    }
                }
                ("byok", "endpoint") => self.byok_endpoint = val.to_string(),
                ("byok", "model") => self.byok_model = val.to_string(),
                _ => {}
            }
        }
    }

    pub fn apply_env_overrides<F>(&mut self, env_fn: F)
    where
        F: Fn(&str) -> Option<String>,
    {
        if let Some(v) = env_fn("CRABB_RAM_TIER") {
            let norm = v.trim().to_ascii_lowercase();
            if matches!(norm.as_str(), "auto" | "low" | "pro") {
                self.ram_tier = norm;
                self.overrides.ram_tier = true;
            }
        }
        if let Some(v) = env_fn("CRABB_MODEL") {
            let t = v.trim();
            if !t.is_empty() {
                self.model = t.to_string();
                self.overrides.model = true;
            }
        }
        if let Some(v) = env_fn("CRABB_LANGUAGE") {
            let norm = v.trim().to_ascii_lowercase();
            if !norm.is_empty() {
                self.language = norm;
                self.overrides.language = true;
            }
        }
        if let Some(v) = env_fn("CRABB_BEAM") {
            if let Ok(n) = v.trim().parse::<usize>() {
                self.beam = if n <= 1 { 1 } else { n.clamp(1, 8) };
                self.overrides.beam = true;
            }
        }
        if let Some(v) = env_fn("CRABB_IDLE_UNLOAD_SECS") {
            if let Ok(n) = v.trim().parse::<u64>() {
                self.idle_unload_secs = n.min(86_400);
                self.overrides.idle_unload_secs = true;
            }
        }
        if let Some(v) = env_fn("CRABB_MIC_DEVICE") {
            let t = v.trim();
            if !t.is_empty() {
                self.mic_device = t.to_string();
                self.overrides.mic_device = true;
            }
        }
        if let Some(v) = env_fn("CRABB_WARM_MIC") {
            if let Some(b) = parse_bool(&v) {
                self.warm_mic = b;
                self.overrides.warm_mic = true;
            }
        }
        if let Some(v) = env_fn("CRABB_HOLD_PAUSE_MS") {
            if let Ok(n) = v.trim().parse::<u32>() {
                self.hold_pause_ms = n.clamp(200, 10_000);
                self.overrides.hold_pause_ms = true;
            }
        }
        if let Some(v) = env_fn("CRABB_TOGGLE_PAUSE_MS") {
            if let Ok(n) = v.trim().parse::<u32>() {
                self.toggle_pause_ms = n.clamp(200, 10_000);
                self.overrides.toggle_pause_ms = true;
            }
        }
        if let Some(v) = env_fn("CRABB_PTT_KEY") {
            let t = v.trim();
            if !t.is_empty() {
                self.ptt_key = t.to_string();
                self.overrides.ptt_key = true;
            }
        }
        if let Some(v) = env_fn("CRABB_RAW_PTT_KEY") {
            let t = v.trim();
            if !t.is_empty() {
                self.raw_ptt_key = t.to_string();
                self.overrides.raw_ptt_key = true;
            }
        }
        if let Some(v) = env_fn("CRABB_TOGGLE_KEY") {
            let t = v.trim();
            if !t.is_empty() {
                self.toggle_key = t.to_string();
                self.overrides.toggle_key = true;
            }
        }
        if let Some(v) = env_fn("CRABB_PASTE_AGAIN_KEY") {
            let t = v.trim();
            if !t.is_empty() {
                self.paste_again_key = t.to_string();
                self.overrides.paste_again_key = true;
            }
        }
        if let Some(v) = env_fn("CRABB_EDIT_MODE_KEY") {
            let t = v.trim();
            if !t.is_empty() {
                self.edit_mode_key = t.to_string();
                self.overrides.edit_mode_key = true;
            }
        }
        if let Some(v) = env_fn("CRABB_DOUBLE_TAP_LOCK") {
            if let Some(b) = parse_bool(&v) {
                self.double_tap_lock = b;
                self.overrides.double_tap_lock = true;
            }
        }
        if let Some(v) = env_fn("CRABB_DOUBLE_TAP_WINDOW_MS") {
            if let Ok(n) = v.trim().parse::<u32>() {
                self.double_tap_window_ms = n.clamp(120, 600);
                self.overrides.double_tap_window_ms = true;
            }
        }
        if let Some(v) = env_fn("CRABB_LOCK_FOCUS") {
            if let Some(b) = parse_bool(&v) {
                self.lock_focus = b;
                self.overrides.lock_focus = true;
            }
        }
        if let Some(v) = env_fn("CRABB_HUD_VISIBLE") {
            if let Some(b) = parse_bool(&v) {
                self.hud_visible = b;
                self.overrides.hud_visible = true;
            }
        }
        if let Some(v) = env_fn("CRABB_SHOW_LIVE_PREVIEW") {
            if let Some(b) = parse_bool(&v) {
                self.show_live_preview = b;
                self.overrides.show_live_preview = true;
            }
        }
        if let Some(v) = env_fn("CRABB_SENDINPUT_MAX_CHARS") {
            if let Ok(n) = v.trim().parse::<usize>() {
                self.sendinput_max_chars = n.clamp(0, 2000);
                self.overrides.sendinput_max_chars = true;
            }
        }
        if let Some(v) = env_fn("CRABB_CLIPBOARD_RESTORE_MS") {
            if let Ok(n) = v.trim().parse::<u32>() {
                self.clipboard_restore_ms = n.clamp(50, 5000);
                self.overrides.clipboard_restore_ms = true;
            }
        }
        if let Some(v) = env_fn("CRABB_START_WITH_WINDOWS") {
            if let Some(b) = parse_bool(&v) {
                self.start_with_windows = b;
                self.overrides.start_with_windows = true;
            }
        }
        if let Some(v) = env_fn("CRABB_STRIP_FILLERS") {
            if let Some(b) = parse_bool(&v) {
                self.strip_fillers = b;
                self.overrides.strip_fillers = true;
            }
        }
        if let Some(v) = env_fn("CRABB_COLLAPSE_STUTTERS") {
            if let Some(b) = parse_bool(&v) {
                self.collapse_stutters = b;
                self.overrides.collapse_stutters = true;
            }
        }
        if let Some(v) = env_fn("CRABB_STRIP_TAGS") {
            if let Some(b) = parse_bool(&v) {
                self.strip_tags = b;
                self.overrides.strip_tags = true;
            }
        }
        if let Some(v) = env_fn("CRABB_SPOKEN_PUNCTUATION") {
            if let Some(b) = parse_bool(&v) {
                self.spoken_punctuation = b;
                self.overrides.spoken_punctuation = true;
            }
        }
        if let Some(v) = env_fn("CRABB_DIAG") {
            if let Some(b) = parse_bool(&v) {
                self.diag_enabled = b;
                self.overrides.diag_enabled = true;
            }
        }
        if let Some(v) = env_fn("CRABB_BYOK_ENABLED") {
            if let Some(b) = parse_bool(&v) {
                self.byok_enabled = b;
                self.overrides.byok_enabled = true;
            }
        }
        if let Some(v) = env_fn("CRABB_BYOK_ENDPOINT") {
            let t = v.trim();
            if !t.is_empty() {
                self.byok_endpoint = t.to_string();
                self.overrides.byok_endpoint = true;
            }
        }
        if let Some(v) = env_fn("CRABB_BYOK_MODEL") {
            let t = v.trim();
            if !t.is_empty() {
                self.byok_model = t.to_string();
                self.overrides.byok_model = true;
            }
        }
    }

    pub fn to_ini_string(&self) -> String {
        format!(
            "# Crabb configuration\n\
             [engine]\n\
             ram_tier = {}\n\
             model = {}\n\
             language = {}\n\
             beam = {}\n\
             idle_unload_secs = {}\n\n\
             [audio]\n\
             mic_device = {}\n\
             warm_mic = {}\n\
             hold_pause_ms = {}\n\
             toggle_pause_ms = {}\n\n\
             [controls]\n\
             ptt_key = {}\n\
             raw_ptt_key = {}\n\
             toggle_key = {}\n\
             paste_again_key = {}\n\
             edit_mode_key = {}\n\
             double_tap_lock = {}\n\
             double_tap_window_ms = {}\n\
             lock_focus = {}\n\
             hud_visible = {}\n\
             show_live_preview = {}\n\
             sendinput_max_chars = {}\n\
             clipboard_restore_ms = {}\n\
             start_with_windows = {}\n\n\
             [cleanup]\n\
             strip_fillers = {}\n\
             collapse_stutters = {}\n\
             strip_tags = {}\n\
             spoken_punctuation = {}\n\n\
             [diag]\n\
             enabled = {}\n\n\
             [byok]\n\
             enabled = {}\n\
             endpoint = {}\n\
             model = {}\n",
            self.ram_tier,
            self.model,
            self.language,
            self.beam,
            self.idle_unload_secs,
            self.mic_device,
            self.warm_mic,
            self.hold_pause_ms,
            self.toggle_pause_ms,
            self.ptt_key,
            self.raw_ptt_key,
            self.toggle_key,
            self.paste_again_key,
            self.edit_mode_key,
            self.double_tap_lock,
            self.double_tap_window_ms,
            self.lock_focus,
            self.hud_visible,
            self.show_live_preview,
            self.sendinput_max_chars,
            self.clipboard_restore_ms,
            self.start_with_windows,
            self.strip_fillers,
            self.collapse_stutters,
            self.strip_tags,
            self.spoken_punctuation,
            self.diag_enabled,
            self.byok_enabled,
            self.byok_endpoint,
            self.byok_model,
        )
    }

    pub fn save(&self) -> Result<(), String> {
        let path = config_file_path().ok_or_else(|| "LOCALAPPDATA not set".to_string())?;
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed creating config directory: {e}"))?;
        }
        let tmp = path.with_extension("ini.tmp");
        let content = self.to_ini_string();
        {
            let mut file = File::create(&tmp)
                .map_err(|e| format!("Failed creating {}: {e}", tmp.display()))?;
            file.write_all(content.as_bytes())
                .map_err(|e| format!("Failed writing {}: {e}", tmp.display()))?;
            file.sync_all()
                .map_err(|e| format!("Failed flushing {}: {e}", tmp.display()))?;
        }
        atomic_replace_file(&tmp, path)
    }
}

fn strip_inline_comment(s: &str) -> &str {
    // Only treat '#' preceded by whitespace as inline comment so paths/values stay intact.
    if let Some(idx) = s.find(" #") {
        &s[..idx]
    } else if let Some(idx) = s.find("\t#") {
        &s[..idx]
    } else {
        s
    }
}

pub fn parse_bool(s: &str) -> Option<bool> {
    let t = s.trim();
    if t == "1" || t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("yes") || t.eq_ignore_ascii_case("on") {
        Some(true)
    } else if t == "0" || t.eq_ignore_ascii_case("false") || t.eq_ignore_ascii_case("no") || t.eq_ignore_ascii_case("off") {
        Some(false)
    } else {
        None
    }
}

pub fn atomic_replace_file(src_tmp: &Path, dst: &Path) -> Result<(), String> {
    let src_w = wide(&src_tmp.to_string_lossy());
    let dst_w = wide(&dst.to_string_lossy());
    let ok = unsafe {
        MoveFileExW(
            src_w.as_ptr(),
            dst_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok == 0 {
        return Err(format!(
            "MoveFileExW failed replacing {} with {}",
            dst.display(),
            src_tmp.display()
        ));
    }
    Ok(())
}

pub fn crabb_data_dir() -> Option<PathBuf> {
    std::env::var("LOCALAPPDATA")
        .ok()
        .map(|base| PathBuf::from(base).join("Crabb"))
}

pub fn config_file_path() -> Option<PathBuf> {
    crabb_data_dir().map(|d| d.join("config.ini"))
}

pub fn load_rule_text_file(filename: &str) -> String {
    let Some(dir) = crabb_data_dir() else {
        return String::new();
    };
    fs::read_to_string(dir.join(filename)).unwrap_or_default()
}

pub fn save_rule_text_file(filename: &str, content: &str) -> Result<(), String> {
    let dir = crabb_data_dir().ok_or_else(|| "LOCALAPPDATA not set".to_string())?;
    fs::create_dir_all(&dir).map_err(|e| format!("Failed creating {}: {e}", dir.display()))?;
    let path = dir.join(filename);
    let tmp = dir.join(format!("{filename}.tmp"));
    {
        let mut f = File::create(&tmp).map_err(|e| format!("Failed creating {}: {e}", tmp.display()))?;
        f.write_all(content.as_bytes())
            .map_err(|e| format!("Failed writing {}: {e}", tmp.display()))?;
        let _ = f.sync_all();
    }
    atomic_replace_file(&tmp, &path)
}

#[derive(Clone, Debug)]
pub struct DiscoveredModel {
    pub name: String,
    pub path: PathBuf,
    pub disk_mb: f64,
    pub est_ram_mb: u32,
    pub langs: Vec<String>,
}

pub fn candidate_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut push_ancestors = |start: PathBuf| {
        roots.push(start.clone());
        let mut cur = start.as_path();
        for _ in 0..8 {
            if let Some(parent) = cur.parent() {
                roots.push(parent.to_path_buf());
                cur = parent;
            }
        }
    };
    if let Some(dir) = exe_dir() {
        push_ancestors(dir);
    }
    if let Ok(cwd) = std::env::current_dir() {
        push_ancestors(cwd);
    }
    roots
}

fn exe_dir() -> Option<PathBuf> {
    let mut buf = vec![0u16; 1024];
    let len = unsafe { GetModuleFileNameW(0, buf.as_mut_ptr(), buf.len() as u32) };
    if len == 0 {
        return None;
    }
    let s = String::from_utf16_lossy(&buf[..len as usize]);
    Path::new(&s).parent().map(|p| p.to_path_buf())
}

pub fn find_model_asset(rel: &str) -> Option<PathBuf> {
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        let p = Path::new(&local_app).join("Crabb").join("models").join(rel);
        if p.exists() {
            return Some(p);
        }
    }
    for root in candidate_roots() {
        for base in [root.clone(), root.join("models")] {
            let p = base.join(rel);
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}

/// Reads language codes directly from a `.tzf` pack header without allocating model weights.
pub fn read_tzf_langs(path: &Path) -> Vec<String> {
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let mut r = BufReader::with_capacity(4096, file);
    let mut magic = [0u8; 4];
    if r.read_exact(&mut magic).is_err() {
        return Vec::new();
    }
    let has_text = match &magic {
        b"TZF1" | b"TZF2" => false,
        b"TZF3" | b"TZF4" | b"TZF5" | b"TZF6" | b"TZF7" => true,
        _ => return Vec::new(),
    };
    let read_u32 = |r: &mut BufReader<File>| -> Option<u32> {
        let mut b = [0u8; 4];
        r.read_exact(&mut b).ok()?;
        Some(u32::from_le_bytes(b))
    };
    let read_i32 = |r: &mut BufReader<File>| -> Option<i32> {
        let mut b = [0u8; 4];
        r.read_exact(&mut b).ok()?;
        Some(i32::from_le_bytes(b))
    };
    let read_str = |r: &mut BufReader<File>| -> Option<String> {
        let mut b = [0u8; 2];
        r.read_exact(&mut b).ok()?;
        let n = u16::from_le_bytes(b) as usize;
        let mut buf = vec![0u8; n];
        r.read_exact(&mut buf).ok()?;
        String::from_utf8(buf).ok()
    };

    let Some(cfg_n) = read_u32(&mut r) else {
        return Vec::new();
    };
    if cfg_n > 4096 {
        return Vec::new();
    }
    let mut cfg = BTreeMap::new();
    for _ in 0..cfg_n {
        let Some(k) = read_str(&mut r) else { return Vec::new(); };
        let Some(v) = read_i32(&mut r) else { return Vec::new(); };
        cfg.insert(k, v);
    }

    let mut text = BTreeMap::new();
    if has_text {
        let Some(text_n) = read_u32(&mut r) else {
            return Vec::new();
        };
        if text_n > 16_384 {
            return Vec::new();
        }
        for _ in 0..text_n {
            let Some(k) = read_str(&mut r) else { return Vec::new(); };
            let Some(v) = read_str(&mut r) else { return Vec::new(); };
            text.insert(k, v);
        }
    }

    let n_langs = cfg.get("n_langs").copied().unwrap_or(0).clamp(0, 256) as usize;
    if n_langs == 0 {
        return Vec::new();
    }
    let mut langs = Vec::with_capacity(n_langs);
    if !text.is_empty() {
        for k in 0..n_langs {
            if let Some(code) = text.get(&format!("lang.{k}")).filter(|s| !s.is_empty()) {
                langs.push(code.clone());
            }
        }
    } else {
        const V2: [&str; 9] = ["en", "ru", "uk", "es", "it", "pt", "uz", "fa", "km"];
        if cfg.contains_key("lang.0") {
            for k in 0..n_langs {
                if let Some(&idx) = cfg.get(&format!("lang.{k}")) {
                    if let Some(code) = V2.get(idx.max(0) as usize) {
                        langs.push((*code).to_string());
                    }
                }
            }
        } else if n_langs == 3 {
            langs.extend(["en", "ru", "uk"].into_iter().map(String::from));
        } else if n_langs == 4 {
            langs.extend(["en", "es", "it", "pt"].into_iter().map(String::from));
        }
    }
    langs
}

pub fn discover_models() -> Vec<DiscoveredModel> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(d) = crabb_data_dir() {
        roots.push(d.join("models"));
    }
    for r in candidate_roots() {
        roots.push(r.join("models"));
    }

    for dir in roots {
        if !dir.is_dir() {
            continue;
        }
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
                if !ext.eq_ignore_ascii_case("tzf") {
                    continue;
                }
                let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let key = fname.to_ascii_lowercase();
                let bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
                if bytes < 1024 * 1024 {
                    continue;
                }
                if seen.insert(key) {
                    let disk_mb = bytes as f64 / (1024.0 * 1024.0);
                    let est_ram_mb = ((disk_mb * 1.6).round() as u32 + 55).max(85);
                    let langs = read_tzf_langs(&p);
                    out.push(DiscoveredModel {
                        name: fname.to_string(),
                        path: p,
                        disk_mb,
                        est_ram_mb,
                        langs,
                    });
                }
            }
        }
    }
    out.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
    out
}

pub fn select_auto_model(_tier: EffectiveRamTier, models: &[DiscoveredModel]) -> Option<String> {
    let find_named = |target: &str| {
        models
            .iter()
            .find(|m| m.name.eq_ignore_ascii_case(target))
            .map(|m| m.name.clone())
    };
    for candidate in ["en-es-it-pt.tzf", "en-ru-uk.tzf", "hi-mr-ur.tzf"] {
        if let Some(found) = find_named(candidate) {
            return Some(found);
        }
    }
    models.first().map(|m| m.name.clone())
}

pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

pub fn json_unescape_quoted(bytes: &[u8], start_after_quote: usize) -> Option<String> {
    let mut pos = start_after_quote;
    let mut out = String::new();
    while pos < bytes.len() {
        let b = bytes[pos];
        pos += 1;
        if b == b'"' {
            return Some(out);
        }
        if b == b'\\' && pos < bytes.len() {
            let esc = bytes[pos];
            pos += 1;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'/' => out.push('/'),
                other => out.push(other as char),
            }
        } else {
            let start = pos - 1;
            let width = if b < 0x80 {
                1
            } else if b & 0xE0 == 0xC0 {
                2
            } else if b & 0xF0 == 0xE0 {
                3
            } else {
                4
            };
            let end = (start + width).min(bytes.len());
            if let Ok(s) = std::str::from_utf8(&bytes[start..end]) {
                out.push_str(s);
            }
            pos = end;
        }
    }
    None
}

pub fn current_exe_quoted() -> Option<String> {
    let mut buf = vec![0u16; 1024];
    let len = unsafe { GetModuleFileNameW(0, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if len == 0 {
        return None;
    }
    let path = String::from_utf16_lossy(&buf[..len]);
    Some(format!("\"{path}\""))
}

pub fn sync_windows_startup(enable: bool) -> Result<(), String> {
    let subkey = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let val_name = wide("Crabb");
    let mut hkey: isize = 0;
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_WRITE, &mut hkey) };
    if rc != 0 {
        return Err(format!("RegOpenKeyExW failed ({rc})"));
    }

    let res = if enable {
        let Some(cmd) = current_exe_quoted() else {
            unsafe {
                RegCloseKey(hkey);
            }
            return Err("Could not resolve current executable path".to_string());
        };
        let cmd_w = wide(&cmd);
        let bytes = unsafe {
            std::slice::from_raw_parts(cmd_w.as_ptr() as *const u8, cmd_w.len() * 2)
        };
        let wrc = unsafe {
            RegSetValueExW(
                hkey,
                val_name.as_ptr(),
                0,
                REG_SZ,
                bytes.as_ptr(),
                bytes.len() as u32,
            )
        };
        if wrc == 0 {
            Ok(())
        } else {
            Err(format!("RegSetValueExW failed ({wrc})"))
        }
    } else {
        let drc = unsafe { RegDeleteValueW(hkey, val_name.as_ptr()) };
        if drc == 0 || drc == 2 {
            Ok(())
        } else {
            Err(format!("RegDeleteValueW failed ({drc})"))
        }
    };

    unsafe {
        RegCloseKey(hkey);
    }
    res
}

pub fn is_windows_startup_enabled() -> bool {
    let subkey = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let val_name = wide("Crabb");
    let mut hkey: isize = 0;
    let rc = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) };
    if rc != 0 {
        return false;
    }
    let mut ty: u32 = 0;
    let mut cb: u32 = 0;
    let qrc = unsafe {
        RegQueryValueExW(
            hkey,
            val_name.as_ptr(),
            std::ptr::null_mut(),
            &mut ty,
            std::ptr::null_mut(),
            &mut cb,
        )
    };
    unsafe {
        RegCloseKey(hkey);
    }
    qrc == 0 && cb > 2
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_ini_path(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir()
            .join(format!("crabb_cfg_test_{tag}_{nanos}"))
            .join("config.ini")
    }

    #[test]
    fn missing_file_uses_ram_tier_defaults() {
        let missing = temp_ini_path("missing");
        let low = AppConfig::load_with_env_from(Some(&missing), 4096, |_| None);
        assert_eq!(low.effective_ram_tier_with_mb(4096), EffectiveRamTier::Low);
        assert_eq!(low.idle_unload_secs, 30);
        assert!(!low.diag_enabled);
        assert!(!low.warm_mic);

        let pro = AppConfig::load_with_env_from(Some(&missing), 16384, |_| None);
        assert_eq!(pro.effective_ram_tier_with_mb(16384), EffectiveRamTier::Pro);
        assert_eq!(pro.idle_unload_secs, 60);
        assert_eq!(pro.ptt_key, "RightAlt");
        assert_eq!(pro.sendinput_max_chars, 80);
        assert_eq!(pro.clipboard_restore_ms, 220);
    }

    #[test]
    fn malformed_ini_lines_are_ignored_safely() {
        let path = temp_ini_path("malformed");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let bad = "
            this line has no equals sign
            [unclosed_section
            [engine]
            ram_tier = bogus_tier
            idle_unload_secs = not_a_number
            language = hi # inline comment
            [unknown]
            foo = bar
            [cleanup]
            strip_fillers = false
            collapse_stutters = invalid_bool
        ";
        fs::write(&path, bad).unwrap();

        let cfg = AppConfig::load_with_env_from(Some(&path), 16384, |_| None);
        assert_eq!(cfg.ram_tier, "auto");
        assert_eq!(cfg.idle_unload_secs, 60);
        assert_eq!(cfg.language, "hi");
        assert!(!cfg.strip_fillers);
        assert!(cfg.collapse_stutters);

        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn atomic_round_trip_save_and_load() {
        let path = temp_ini_path("roundtrip");
        let mut cfg = AppConfig::default_for_ram_mb(16384);
        cfg.ram_tier = "low".to_string();
        cfg.model = "en-es-it-pt.tzf".to_string();
        cfg.language = "en".to_string();
        cfg.beam = 1;
        cfg.idle_unload_secs = 45;
        cfg.mic_device = "USB Mic".to_string();
        cfg.warm_mic = true;
        cfg.hold_pause_ms = 1800;
        cfg.toggle_pause_ms = 1200;
        cfg.ptt_key = "F9".to_string();
        cfg.lock_focus = true;
        cfg.hud_visible = false;
        cfg.show_live_preview = false;
        cfg.sendinput_max_chars = 120;
        cfg.clipboard_restore_ms = 300;
        cfg.strip_fillers = false;
        cfg.collapse_stutters = false;
        cfg.strip_tags = false;
        cfg.diag_enabled = true;

        cfg.save_to(&path).expect("atomic save should succeed");
        let loaded = AppConfig::load_with_env_from(Some(&path), 16384, |_| None);
        assert_eq!(loaded, cfg);

        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn env_var_precedence_and_overrides_flags() {
        let path = temp_ini_path("env");
        let mut file_cfg = AppConfig::default_for_ram_mb(16384);
        file_cfg.warm_mic = false;
        file_cfg.diag_enabled = false;
        file_cfg.save_to(&path).unwrap();

        let mut env = HashMap::new();
        env.insert("CRABB_MODEL", "hi-mr-ur.tzf");
        env.insert("CRABB_BEAM", "1");
        env.insert("CRABB_WARM_MIC", "1");
        env.insert("CRABB_DIAG", "true");
        env.insert("CRABB_IDLE_UNLOAD_SECS", "15");

        let loaded = AppConfig::load_with_env_from(Some(&path), 16384, |k| {
            env.get(k).map(|s| (*s).to_string())
        });
        assert_eq!(loaded.model, "hi-mr-ur.tzf");
        assert_eq!(loaded.beam, 1);
        assert!(loaded.warm_mic);
        assert!(loaded.diag_enabled);
        assert_eq!(loaded.idle_unload_secs, 15);
        assert!(loaded.overrides.model);
        assert!(loaded.overrides.beam);
        assert!(loaded.overrides.warm_mic);
        assert!(loaded.overrides.diag_enabled);
        assert!(loaded.overrides.idle_unload_secs);
        assert!(!loaded.overrides.ptt_key);

        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn auto_model_selection_prefers_starter_tzf_packs() {
        let models = vec![
            DiscoveredModel {
                name: "hi-mr-ur.tzf".to_string(),
                path: PathBuf::from("hi-mr-ur.tzf"),
                disk_mb: 35.0,
                est_ram_mb: 111,
                langs: vec!["hi".to_string(), "mr".to_string(), "ur".to_string()],
            },
            DiscoveredModel {
                name: "en-es-it-pt.tzf".to_string(),
                path: PathBuf::from("en-es-it-pt.tzf"),
                disk_mb: 35.2,
                est_ram_mb: 111,
                langs: vec!["en".to_string(), "es".to_string(), "it".to_string(), "pt".to_string()],
            },
        ];
        assert_eq!(
            select_auto_model(EffectiveRamTier::Low, &models).as_deref(),
            Some("en-es-it-pt.tzf")
        );
        assert_eq!(
            select_auto_model(EffectiveRamTier::Pro, &models).as_deref(),
            Some("en-es-it-pt.tzf")
        );
    }
}
