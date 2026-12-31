#![allow(dead_code)]

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::cleanup::{CleanupOptions, RulePostProcessor};
use crate::config::{AppConfig, EffectiveRamTier};
use crate::diag::{dump_utterance_diag, is_diag_enabled, set_diag_enabled, DiagUtteranceRecord};
use crate::ort::{cstr_lit, find_model_asset, find_onnxruntime_dll_path, shared_ort_runtime, OrtRuntime, OrtSession, OrtValueGuard};
use crate::pipeline::{
    AbortFlags, AsrEngine, AudioEvent, DictationMode, TranscriptEvent, UtteranceAudioStats,
};
use crate::vad::{find_silero_vad_onnx_path, MOONSHINE_CHUNK_SAMPLES};
use crate::win32::{physical_core_count, PostMessageW, HWND};

const DEFAULT_IDLE_UNLOAD_SECS: u64 = 30;
const STREAM_BATCH_FEED_SAMPLES: usize = 2560; // 4 * 640 = 160 ms chunks for offline transcribe
const STREAM_ENCODER_MIN_NEW_FRAMES: usize = 16; // 320 ms incremental encoder batches to shrink release flush tail

#[derive(Clone, Debug)]
pub struct StreamingConfig {
    pub encoder_dim: usize,
    pub decoder_dim: usize,
    pub depth: usize,
    pub nheads: usize,
    pub head_dim: usize,
    pub vocab_size: usize,
    pub bos_id: i64,
    pub eos_id: i64,
    pub frame_len: usize,
    pub total_lookahead: usize,
    pub d_model_frontend: usize,
    pub c1: usize,
    pub c2: usize,
    pub total_left_context: usize,
    pub max_position_embeddings: usize,
}

fn json_extract_int(json: &str, key: &str) -> Option<i64> {
    let needle = format!("\"{key}\"");
    let idx = json.find(&needle)?;
    let rest = &json[idx + needle.len()..];
    let colon = rest.find(':')?;
    let mut chars = rest[colon + 1..].trim_start().chars().peekable();
    let mut neg = false;
    if matches!(chars.peek(), Some('-')) {
        neg = true;
        chars.next();
    }
    let mut digits = String::new();
    while let Some(&c) = chars.peek() {
        if c.is_ascii_digit() {
            digits.push(c);
            chars.next();
        } else {
            break;
        }
    }
    if digits.is_empty() {
        return None;
    }
    let val: i64 = digits.parse().ok()?;
    Some(if neg { -val } else { val })
}

fn parse_streaming_config(json: &str) -> Result<StreamingConfig, String> {
    let get = |k: &str, default_val: i64| -> usize {
        json_extract_int(json, k).unwrap_or(default_val).max(0) as usize
    };
    let cfg = StreamingConfig {
        encoder_dim: get("encoder_dim", 620),
        decoder_dim: get("decoder_dim", 512),
        depth: get("depth", 10),
        nheads: get("nheads", 8),
        head_dim: get("head_dim", 64),
        vocab_size: get("vocab_size", 32768),
        bos_id: json_extract_int(json, "bos_id").unwrap_or(1),
        eos_id: json_extract_int(json, "eos_id").unwrap_or(2),
        frame_len: get("frame_len", 80),
        total_lookahead: get("total_lookahead", 16),
        d_model_frontend: get("d_model_frontend", 620),
        c1: get("c1", 1240),
        c2: get("c2", 620),
        total_left_context: get("total_left_context", 160),
        max_position_embeddings: get("max_position_embeddings", 4096),
    };
    if cfg.depth == 0 || cfg.decoder_dim == 0 || cfg.vocab_size == 0 {
        return Err("Invalid streaming_config.json dimensions".to_string());
    }
    Ok(cfg)
}

fn parse_json_string(bytes: &[u8], pos: &mut usize) -> Result<String, String> {
    if *pos >= bytes.len() || bytes[*pos] != b'"' {
        return Err("Expected JSON string quote".to_string());
    }
    *pos += 1;
    let mut out = String::new();
    while *pos < bytes.len() {
        let b = bytes[*pos];
        *pos += 1;
        if b == b'"' {
            return Ok(out);
        }
        if b == b'\\' {
            if *pos >= bytes.len() {
                return Err("Unterminated escape".to_string());
            }
            let esc = bytes[*pos];
            *pos += 1;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'b' => out.push('\x08'),
                b'f' => out.push('\x0c'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'u' => {
                    if *pos + 4 > bytes.len() {
                        return Err("Truncated \\u escape".to_string());
                    }
                    let hex_s = std::str::from_utf8(&bytes[*pos..*pos + 4])
                        .map_err(|_| "Bad hex escape".to_string())?;
                    let code =
                        u16::from_str_radix(hex_s, 16).map_err(|_| "Invalid hex".to_string())?;
                    *pos += 4;
                    if (0xD800..=0xDBFF).contains(&code)
                        && *pos + 6 <= bytes.len()
                        && &bytes[*pos..*pos + 2] == b"\\u"
                    {
                        let lo_s = std::str::from_utf8(&bytes[*pos + 2..*pos + 6])
                            .map_err(|_| "Bad surrogate".to_string())?;
                        if let Ok(lo) = u16::from_str_radix(lo_s, 16) {
                            if (0xDC00..=0xDFFF).contains(&lo) {
                                *pos += 6;
                                let cp = 0x10000
                                    + (((code as u32 - 0xD800) << 10) | (lo as u32 - 0xDC00));
                                if let Some(ch) = char::from_u32(cp) {
                                    out.push(ch);
                                    continue;
                                }
                            }
                        }
                    }
                    if let Some(ch) = char::from_u32(code as u32) {
                        out.push(ch);
                    }
                }
                other => out.push(other as char),
            }
        } else {
            let start = *pos - 1;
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
            let s = std::str::from_utf8(&bytes[start..end]).unwrap_or("");
            out.push_str(s);
            *pos = end;
        }
    }
    Err("Unterminated JSON string".to_string())
}

#[inline]
fn skip_ws(bytes: &[u8], pos: &mut usize) {
    while *pos < bytes.len() && matches!(bytes[*pos], b' ' | b'\t' | b'\n' | b'\r') {
        *pos += 1;
    }
}

fn parse_json_int(bytes: &[u8], pos: &mut usize) -> Option<usize> {
    skip_ws(bytes, pos);
    let start = *pos;
    while *pos < bytes.len() && bytes[*pos].is_ascii_digit() {
        *pos += 1;
    }
    if *pos == start {
        return None;
    }
    std::str::from_utf8(&bytes[start..*pos]).ok()?.parse().ok()
}

pub struct TokenizerTable {
    id_to_piece: Vec<Option<String>>,
    is_special: Vec<bool>,
}

impl TokenizerTable {
    /// Parses `tokenizer.json` directly (`model.vocab` + `added_tokens`) with zero external crates.
    pub fn from_json_str(json: &str, vocab_size: usize) -> Result<Self, String> {
        let mut id_to_piece = vec![None; vocab_size.max(32768)];
        let mut is_special = vec![false; id_to_piece.len()];
        is_special[0] = true; // <unk>
        if is_special.len() > 1 {
            is_special[1] = true; // <s>
        }
        if is_special.len() > 2 {
            is_special[2] = true; // </s>
        }

        // Locate "vocab": { ... } cleanly inside tokenizer.json
        let vocab_key = "\"vocab\"";
        let vocab_idx = json
            .rfind(vocab_key)
            .ok_or_else(|| "tokenizer.json missing vocab object".to_string())?;
        let bytes = json.as_bytes();
        let mut pos = vocab_idx + vocab_key.len();
        skip_ws(bytes, &mut pos);
        if pos >= bytes.len() || bytes[pos] != b':' {
            return Err("Malformed vocab colon in tokenizer.json".to_string());
        }
        pos += 1;
        skip_ws(bytes, &mut pos);
        if pos >= bytes.len() || bytes[pos] != b'{' {
            return Err("Malformed vocab brace in tokenizer.json".to_string());
        }
        pos += 1;

        while pos < bytes.len() {
            skip_ws(bytes, &mut pos);
            if pos < bytes.len() && bytes[pos] == b'}' {
                break;
            }
            if pos < bytes.len() && bytes[pos] == b',' {
                pos += 1;
                continue;
            }
            let piece = parse_json_string(bytes, &mut pos)?;
            skip_ws(bytes, &mut pos);
            if pos < bytes.len() && bytes[pos] == b':' {
                pos += 1;
            }
            let id = parse_json_int(bytes, &mut pos)
                .ok_or_else(|| "Expected integer token ID in tokenizer.json".to_string())?;
            if id < id_to_piece.len() {
                let special = id < 3
                    || piece.starts_with("<<ST_")
                    || piece == "<unk>"
                    || piece == "<s>"
                    || piece == "</s>";
                is_special[id] = special;
                id_to_piece[id] = Some(piece);
            }
        }

        // Also mark any added_tokens IDs (`<<ST_*>>` / `[...]`) as special so control tokens never leak
        if let Some(at_idx) = json.find("\"added_tokens\"") {
            let slice = &json[at_idx..];
            if let Some(arr_start) = slice.find('[') {
                let mut depth = 0usize;
                let mut end = slice.len();
                for (i, ch) in slice[arr_start..].char_indices() {
                    match ch {
                        '[' => depth += 1,
                        ']' => {
                            depth -= 1;
                            if depth == 0 {
                                end = arr_start + i + 1;
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                let arr_str = &slice[arr_start..end];
                let mut scan = arr_str;
                while let Some(id_pos) = scan.find("\"id\"") {
                    let after_id = &scan[id_pos + 4..];
                    if let Some(id) = json_extract_int(&scan[id_pos..], "id") {
                        let id = id.max(0) as usize;
                        if id < is_special.len() {
                            is_special[id] = true;
                        }
                    }
                    scan = after_id;
                }
            }
        }

        Ok(Self {
            id_to_piece,
            is_special,
        })
    }

    pub fn tokens_to_text(&self, tokens: &[i64]) -> String {
        let mut raw_bytes: Vec<u8> = Vec::with_capacity(tokens.len() * 6);
        for &tok in tokens {
            if tok < 0 {
                continue;
            }
            let id = tok as usize;
            if id >= self.id_to_piece.len() || self.is_special[id] {
                continue;
            }
            let Some(ref piece) = self.id_to_piece[id] else {
                continue;
            };
            if piece.len() == 6 && piece.starts_with("<0x") && piece.ends_with('>') {
                if let Ok(b) = u8::from_str_radix(&piece[3..5], 16) {
                    raw_bytes.push(b);
                    continue;
                }
            }
            for ch in piece.chars() {
                if ch == '\u{2581}' {
                    raw_bytes.push(b' ');
                } else {
                    let mut buf = [0u8; 4];
                    raw_bytes.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
            }
        }
        String::from_utf8_lossy(&raw_bytes).trim_start().to_string()
    }
}

struct MoonshineState {
    sample_buffer: Vec<f32>,
    sample_len: [i64; 1],
    conv1_buffer: Vec<f32>,
    conv2_buffer: Vec<f32>,
    frame_count: [i64; 1],
    accumulated_features: Vec<f32>,
    accumulated_feature_count: usize,
    encoder_frames_emitted: usize,
    adapter_pos_offset: i64,
    memory: Vec<f32>,
    memory_len: usize,
    k_cross: Vec<f32>,
    v_cross: Vec<f32>,
    cross_len: usize,
    cross_kv_valid: bool,
    k_self: Vec<f32>,
    v_self: Vec<f32>,
    cache_seq_len: usize,
    frontend_ns: u64,
    encoder_ns: u64,
    adapter_ns: u64,
    cross_kv_ns: u64,
    decoder_ns: u64,
    encoder_calls: u32,
    decoder_calls: u32,
}

impl MoonshineState {
    fn new(cfg: &StreamingConfig) -> Self {
        Self {
            sample_buffer: vec![0.0f32; 79],
            sample_len: [0],
            conv1_buffer: vec![0.0f32; cfg.d_model_frontend * 4],
            conv2_buffer: vec![0.0f32; cfg.c1 * 4],
            frame_count: [0],
            accumulated_features: Vec::with_capacity(cfg.encoder_dim * 256),
            accumulated_feature_count: 0,
            encoder_frames_emitted: 0,
            adapter_pos_offset: 0,
            memory: Vec::with_capacity(cfg.decoder_dim * 256),
            memory_len: 0,
            k_cross: Vec::new(),
            v_cross: Vec::new(),
            cross_len: 0,
            cross_kv_valid: false,
            k_self: Vec::new(),
            v_self: Vec::new(),
            cache_seq_len: 0,
            frontend_ns: 0,
            encoder_ns: 0,
            adapter_ns: 0,
            cross_kv_ns: 0,
            decoder_ns: 0,
            encoder_calls: 0,
            decoder_calls: 0,
        }
    }

    fn reset(&mut self, cfg: &StreamingConfig) {
        self.sample_buffer.fill(0.0);
        self.sample_len[0] = 0;
        self.conv1_buffer.resize(cfg.d_model_frontend * 4, 0.0);
        self.conv1_buffer.fill(0.0);
        self.conv2_buffer.resize(cfg.c1 * 4, 0.0);
        self.conv2_buffer.fill(0.0);
        self.frame_count[0] = 0;

        self.accumulated_features.clear();
        self.accumulated_feature_count = 0;
        self.encoder_frames_emitted = 0;
        self.adapter_pos_offset = 0;

        self.memory.clear();
        self.memory_len = 0;

        self.k_cross.clear();
        self.v_cross.clear();
        self.cross_len = 0;
        self.cross_kv_valid = false;

        self.k_self.clear();
        self.v_self.clear();
        self.cache_seq_len = 0;
        self.frontend_ns = 0;
        self.encoder_ns = 0;
        self.adapter_ns = 0;
        self.cross_kv_ns = 0;
        self.decoder_ns = 0;
        self.encoder_calls = 0;
        self.decoder_calls = 0;
    }
}

fn is_valid_moonshine_dir(dir: &Path) -> bool {
    let required = [
        "frontend.onnx",
        "encoder_int8.onnx",
        "adapter_int8.onnx",
        "cross_kv_int8.onnx",
        "decoder_kv_int8.onnx",
        "streaming_config.json",
        "tokenizer.json",
    ];
    dir.is_dir() && required.iter().all(|f| dir.join(f).is_file())
}

pub fn find_moonshine_model_dir() -> Option<PathBuf> {
    let dir = find_model_asset("moonshine-v2-small")?;
    if is_valid_moonshine_dir(&dir) {
        Some(dir)
    } else {
        None
    }
}

pub fn find_moonshine_model_dir_for(cfg: &AppConfig) -> Option<(String, PathBuf)> {
    let order: [&str; 3] = if !cfg.model.eq_ignore_ascii_case("auto") {
        let lower = cfg.model.to_ascii_lowercase();
        if lower.contains("tiny") {
            ["moonshine-v2-tiny", "moonshine-v2-small", "moonshine-v2-medium"]
        } else if lower.contains("medium") {
            ["moonshine-v2-medium", "moonshine-v2-small", "moonshine-v2-tiny"]
        } else {
            ["moonshine-v2-small", "moonshine-v2-medium", "moonshine-v2-tiny"]
        }
    } else {
        match cfg.effective_ram_tier() {
            EffectiveRamTier::Low => ["moonshine-v2-tiny", "moonshine-v2-small", "moonshine-v2-medium"],
            EffectiveRamTier::Pro => ["moonshine-v2-small", "moonshine-v2-medium", "moonshine-v2-tiny"],
        }
    };

    for folder in order {
        if let Some(dir) = find_model_asset(folder) {
            if is_valid_moonshine_dir(&dir) {
                return Some((folder.to_string(), dir));
            }
        }
    }
    None
}

/// Hardcoded 5-graph incremental streaming Moonshine v2 (Tiny / Small INT8 ONNX) backend.
pub struct MoonshineEngine {
    model_name: String,
    rt: Arc<OrtRuntime>,
    frontend: OrtSession,
    encoder: OrtSession,
    adapter: OrtSession,
    cross_kv: OrtSession,
    decoder_kv: OrtSession,
    config: StreamingConfig,
    tokenizer: TokenizerTable,
    state: MoonshineState,
}

unsafe impl Send for MoonshineEngine {}

impl MoonshineEngine {
    pub fn load_default() -> Result<Self, String> {
        let model_dir = find_moonshine_model_dir().ok_or_else(|| {
            "MOONSHINE v2 SMALL MISSING (models/moonshine-v2-small/)".to_string()
        })?;
        Self::load_from_dir("moonshine-v2-small", &model_dir)
    }

    pub fn load_for_config(cfg: &AppConfig) -> Result<Self, String> {
        let (name, dir) = find_moonshine_model_dir_for(cfg).ok_or_else(|| {
            "MOONSHINE v2 MODEL MISSING (models/moonshine-v2-small/ or tiny/)".to_string()
        })?;
        Self::load_from_dir(&name, &dir)
    }

    pub fn load_from_dir(model_name: &str, model_dir: &Path) -> Result<Self, String> {
        let cfg_str = fs::read_to_string(model_dir.join("streaming_config.json"))
            .map_err(|e| format!("Failed reading streaming_config.json: {e}"))?;
        let config = parse_streaming_config(&cfg_str)?;
        let tok_str = fs::read_to_string(model_dir.join("tokenizer.json"))
            .map_err(|e| format!("Failed reading tokenizer.json: {e}"))?;
        let tokenizer = TokenizerTable::from_json_str(&tok_str, config.vocab_size)?;

        let rt = shared_ort_runtime()?;
        // Cap intra-op threads to min(4, physical_cores), inter_op = 1, arenas disabled.
        let phys = physical_core_count();
        let intra = phys.clamp(1, 4) as i32;

        let frontend = rt.create_session(&model_dir.join("frontend.onnx"), intra)?;
        let encoder = rt.create_session(&model_dir.join("encoder_int8.onnx"), intra)?;
        let adapter = rt.create_session(&model_dir.join("adapter_int8.onnx"), intra)?;
        let cross_kv = rt.create_session(&model_dir.join("cross_kv_int8.onnx"), intra)?;
        let decoder_kv = rt.create_session(&model_dir.join("decoder_kv_int8.onnx"), intra)?;

        let state = MoonshineState::new(&config);
        Ok(Self {
            model_name: format!("{model_name}-int8"),
            rt,
            frontend,
            encoder,
            adapter,
            cross_kv,
            decoder_kv,
            config,
            tokenizer,
            state,
        })
    }

    fn run_frontend(&mut self, chunk_640: &[f32]) -> Result<(), String> {
        if chunk_640.is_empty() {
            return Ok(());
        }
        let audio_dims = [1i64, chunk_640.len() as i64];
        let sb_dims = [1i64, 79];
        let sl_dims = [1i64];
        let c1_dims = [1i64, self.config.d_model_frontend as i64, 4];
        let c2_dims = [1i64, self.config.c1 as i64, 4];
        let fc_dims = [1i64];

        let t_audio = OrtValueGuard::from_f32_slice(&self.rt, &audio_dims, chunk_640)?;
        let t_sb = OrtValueGuard::from_f32_slice(&self.rt, &sb_dims, &self.state.sample_buffer)?;
        let t_sl = OrtValueGuard::from_i64_slice(&self.rt, &sl_dims, &self.state.sample_len)?;
        let t_c1 = OrtValueGuard::from_f32_slice(&self.rt, &c1_dims, &self.state.conv1_buffer)?;
        let t_c2 = OrtValueGuard::from_f32_slice(&self.rt, &c2_dims, &self.state.conv2_buffer)?;
        let t_fc = OrtValueGuard::from_i64_slice(&self.rt, &fc_dims, &self.state.frame_count)?;

        let in_names = [
            cstr_lit(b"audio_chunk\0"),
            cstr_lit(b"sample_buffer\0"),
            cstr_lit(b"sample_len\0"),
            cstr_lit(b"conv1_buffer\0"),
            cstr_lit(b"conv2_buffer\0"),
            cstr_lit(b"frame_count\0"),
        ];
        let out_names = [
            cstr_lit(b"features\0"),
            cstr_lit(b"sample_buffer_out\0"),
            cstr_lit(b"sample_len_out\0"),
            cstr_lit(b"conv1_buffer_out\0"),
            cstr_lit(b"conv2_buffer_out\0"),
            cstr_lit(b"frame_count_out\0"),
        ];
        let tf0 = Instant::now();
        let outs = self.frontend.run(
            &in_names,
            &[&t_audio, &t_sb, &t_sl, &t_c1, &t_c2, &t_fc],
            &out_names,
        )?;
        self.state.frontend_ns += tf0.elapsed().as_nanos() as u64;

        let feat_dims = outs[0].dims()?;
        let num_feats = feat_dims.get(1).copied().unwrap_or(0).max(0) as usize;
        if num_feats > 0 {
            let feats = outs[0].as_f32_slice()?;
            let expected = num_feats * self.config.encoder_dim;
            if feats.len() >= expected {
                self.state
                    .accumulated_features
                    .extend_from_slice(&feats[..expected]);
                self.state.accumulated_feature_count += num_feats;
            }
        }

        let sb_out = outs[1].as_f32_slice()?;
        if sb_out.len() >= 79 {
            self.state.sample_buffer.copy_from_slice(&sb_out[..79]);
        }
        let sl_out = outs[2].as_i64_slice()?;
        if let Some(&v) = sl_out.first() {
            self.state.sample_len[0] = v;
        }
        let c1_out = outs[3].as_f32_slice()?;
        let c1_len = self.state.conv1_buffer.len();
        if c1_out.len() >= c1_len {
            self.state.conv1_buffer.copy_from_slice(&c1_out[..c1_len]);
        }
        let c2_out = outs[4].as_f32_slice()?;
        let c2_len = self.state.conv2_buffer.len();
        if c2_out.len() >= c2_len {
            self.state.conv2_buffer.copy_from_slice(&c2_out[..c2_len]);
        }
        let fc_out = outs[5].as_i64_slice()?;
        if let Some(&v) = fc_out.first() {
            self.state.frame_count[0] = v;
        }
        Ok(())
    }

    fn run_encoder_adapter(&mut self, is_final: bool) -> Result<(), String> {
        let total_features = self.state.accumulated_feature_count;
        if total_features == 0 {
            return Ok(());
        }
        let stable_count = if is_final {
            total_features
        } else {
            total_features.saturating_sub(self.config.total_lookahead)
        };
        let mut new_frames = stable_count.saturating_sub(self.state.encoder_frames_emitted);
        let pos_room = self
            .config
            .max_position_embeddings
            .saturating_sub(self.state.adapter_pos_offset.max(0) as usize);
        if new_frames > pos_room {
            new_frames = pos_room;
        }
        if new_frames == 0 || (!is_final && new_frames < STREAM_ENCODER_MIN_NEW_FRAMES) {
            return Ok(());
        }

        let window_start = self
            .state
            .encoder_frames_emitted
            .saturating_sub(self.config.total_left_context);
        let window_size = total_features - window_start;
        let enc_dim = self.config.encoder_dim;

        let feat_slice = &self.state.accumulated_features[window_start * enc_dim..];
        let feat_dims = [1i64, window_size as i64, enc_dim as i64];
        let t_feats = OrtValueGuard::from_f32_slice(&self.rt, &feat_dims, feat_slice)?;
        let t_enc = Instant::now();
        let enc_outs = self.encoder.run(
            &[cstr_lit(b"features\0")],
            &[&t_feats],
            &[cstr_lit(b"encoded\0")],
        )?;
        self.state.encoder_ns += t_enc.elapsed().as_nanos() as u64;
        self.state.encoder_calls += 1;

        let enc_data = enc_outs[0].as_f32_slice()?;
        let start_idx = self.state.encoder_frames_emitted - window_start;
        let slice_start = start_idx * enc_dim;
        let slice_end = slice_start + new_frames * enc_dim;
        if slice_end > enc_data.len() {
            return Err("Encoder window output shorter than new_frames".to_string());
        }
        let new_encoded = &enc_data[slice_start..slice_end];

        let slice_dims = [1i64, new_frames as i64, enc_dim as i64];
        let pos_dims = [1i64];
        let pos_data = [self.state.adapter_pos_offset];
        let t_enc_slice = OrtValueGuard::from_f32_slice(&self.rt, &slice_dims, new_encoded)?;
        let t_pos = OrtValueGuard::from_i64_slice(&self.rt, &pos_dims, &pos_data)?;
        let t_adp = Instant::now();
        let adp_outs = self.adapter.run(
            &[cstr_lit(b"encoded\0"), cstr_lit(b"pos_offset\0")],
            &[&t_enc_slice, &t_pos],
            &[cstr_lit(b"memory\0")],
        )?;
        self.state.adapter_ns += t_adp.elapsed().as_nanos() as u64;

        let mem_out = adp_outs[0].as_f32_slice()?;
        let expected_mem = new_frames * self.config.decoder_dim;
        if mem_out.len() >= expected_mem {
            self.state.memory.extend_from_slice(&mem_out[..expected_mem]);
            self.state.memory_len += new_frames;
            self.state.cross_kv_valid = false;
        }

        self.state.encoder_frames_emitted = stable_count;
        self.state.adapter_pos_offset += new_frames as i64;
        Ok(())
    }

    fn ensure_cross_kv(&mut self) -> Result<(), String> {
        if self.state.cross_kv_valid || self.state.memory_len == 0 {
            return Ok(());
        }
        let mem_dims = [1i64, self.state.memory_len as i64, self.config.decoder_dim as i64];
        let t_mem = OrtValueGuard::from_f32_slice(&self.rt, &mem_dims, &self.state.memory)?;
        let t_ckv = Instant::now();
        let outs = self.cross_kv.run(
            &[cstr_lit(b"memory\0")],
            &[&t_mem],
            &[cstr_lit(b"k_cross\0"), cstr_lit(b"v_cross\0")],
        )?;
        self.state.cross_kv_ns += t_ckv.elapsed().as_nanos() as u64;
        let k_dims = outs[0].dims()?;
        let cross_len = k_dims.get(3).copied().unwrap_or(0).max(0) as usize;
        let expected =
            self.config.depth * self.config.nheads * cross_len * self.config.head_dim;
        let k_data = outs[0].as_f32_slice()?;
        let v_data = outs[1].as_f32_slice()?;
        if k_data.len() < expected || v_data.len() < expected {
            return Err("Cross KV output truncated".to_string());
        }
        self.state.k_cross.clear();
        self.state.k_cross.extend_from_slice(&k_data[..expected]);
        self.state.v_cross.clear();
        self.state.v_cross.extend_from_slice(&v_data[..expected]);
        self.state.cross_len = cross_len;
        self.state.cross_kv_valid = true;
        Ok(())
    }

    fn decoder_step(&mut self, token: i64) -> Result<i64, String> {
        let tok_dims = [1i64, 1i64];
        let tok_data = [token];
        let kv_self_dims = [
            self.config.depth as i64,
            1,
            self.config.nheads as i64,
            self.state.cache_seq_len as i64,
            self.config.head_dim as i64,
        ];
        let kv_cross_dims = [
            self.config.depth as i64,
            1,
            self.config.nheads as i64,
            self.state.cross_len as i64,
            self.config.head_dim as i64,
        ];

        let t_tok = OrtValueGuard::from_i64_slice(&self.rt, &tok_dims, &tok_data)?;
        let t_ks = OrtValueGuard::from_f32_slice(&self.rt, &kv_self_dims, &self.state.k_self)?;
        let t_vs = OrtValueGuard::from_f32_slice(&self.rt, &kv_self_dims, &self.state.v_self)?;
        let t_kc = OrtValueGuard::from_f32_slice(&self.rt, &kv_cross_dims, &self.state.k_cross)?;
        let t_vc = OrtValueGuard::from_f32_slice(&self.rt, &kv_cross_dims, &self.state.v_cross)?;

        let t_dec = Instant::now();
        let outs = self.decoder_kv.run(
            &[
                cstr_lit(b"token\0"),
                cstr_lit(b"k_self\0"),
                cstr_lit(b"v_self\0"),
                cstr_lit(b"out_k_cross\0"),
                cstr_lit(b"out_v_cross\0"),
            ],
            &[&t_tok, &t_ks, &t_vs, &t_kc, &t_vc],
            &[
                cstr_lit(b"logits\0"),
                cstr_lit(b"out_k_self\0"),
                cstr_lit(b"out_v_self\0"),
            ],
        )?;
        self.state.decoder_ns += t_dec.elapsed().as_nanos() as u64;
        self.state.decoder_calls += 1;

        let logits = outs[0].as_f32_slice()?;
        let vocab = self.config.vocab_size;
        if logits.len() < vocab {
            return Err("Decoder logits truncated".to_string());
        }
        let mut best_id = 0usize;
        let mut best_score = f32::NEG_INFINITY;
        for (i, &score) in logits[logits.len() - vocab..].iter().enumerate() {
            if score > best_score {
                best_score = score;
                best_id = i;
            }
        }

        let new_k_dims = outs[1].dims()?;
        let new_cache_len = new_k_dims.get(3).copied().unwrap_or(0).max(0) as usize;
        let kv_elems =
            self.config.depth * self.config.nheads * new_cache_len * self.config.head_dim;
        let k_out = outs[1].as_f32_slice()?;
        let v_out = outs[2].as_f32_slice()?;
        if k_out.len() >= kv_elems && v_out.len() >= kv_elems {
            self.state.k_self.clear();
            self.state.k_self.extend_from_slice(&k_out[..kv_elems]);
            self.state.v_self.clear();
            self.state.v_self.extend_from_slice(&v_out[..kv_elems]);
            self.state.cache_seq_len = new_cache_len;
        }
        Ok(best_id as i64)
    }
}

impl AsrEngine for MoonshineEngine {
    fn name(&self) -> &str {
        &self.model_name
    }

    fn reset(&mut self) {
        self.state.reset(&self.config);
    }

    fn feed_streaming_chunk(
        &mut self,
        pcm_640_aligned: &[f32],
        is_final: bool,
    ) -> Result<(), String> {
        if !pcm_640_aligned.is_empty() {
            let rem = pcm_640_aligned.len() % MOONSHINE_CHUNK_SAMPLES;
            if rem == 0 {
                self.run_frontend(pcm_640_aligned)?;
            } else {
                let mut padded = Vec::with_capacity(
                    pcm_640_aligned.len() + (MOONSHINE_CHUNK_SAMPLES - rem),
                );
                padded.extend_from_slice(pcm_640_aligned);
                padded.resize(padded.len() + (MOONSHINE_CHUNK_SAMPLES - rem), 0.0);
                self.run_frontend(&padded)?;
            }
        }
        self.run_encoder_adapter(is_final)
    }

    fn decode_current(
        &mut self,
        fast_partial: bool,
        abort: Option<&AbortFlags>,
        expected_uid: u64,
    ) -> Result<String, String> {
        if self.state.memory_len == 0 {
            return Ok(String::new());
        }
        self.ensure_cross_kv()?;

        self.state.k_self.clear();
        self.state.v_self.clear();
        self.state.cache_seq_len = 0;

        // Spec v2 dynamic max-token guard: ((audio_secs * 6.5).ceil()) + 8 (capped for live partials)
        let audio_secs = self.state.memory_len as f64 * 0.020;
        let max_tokens = if fast_partial {
            ((audio_secs * 6.5).ceil() as usize + 8).min(96)
        } else {
            ((audio_secs * 6.5).ceil() as usize + 8).min(448)
        };

        let is_cancelled = || -> bool {
            if let Some(flags) = abort {
                if flags.cancel_utterance.load(Ordering::Acquire) {
                    return true;
                }
                let active = flags.active_utterance_id.load(Ordering::Acquire);
                if active != 0 && active != expected_uid {
                    return true;
                }
            }
            false
        };

        let mut next_tok = self.decoder_step(self.config.bos_id)?;
        let mut tokens: Vec<i64> = Vec::with_capacity(32);

        while next_tok != self.config.eos_id && tokens.len() < max_tokens {
            if is_cancelled() {
                return Err("ABORTED".to_string());
            }
            tokens.push(next_tok);
            if trim_repetition_loop(&mut tokens) {
                break;
            }
            next_tok = self.decoder_step(next_tok)?;
        }

        Ok(self.tokenizer.tokens_to_text(&tokens))
    }

    fn transcribe(&mut self, pcm_16k: &[f32]) -> Result<String, String> {
        self.reset();
        if pcm_16k.is_empty() {
            return Ok(String::new());
        }
        let n_chunks = pcm_16k.chunks(STREAM_BATCH_FEED_SAMPLES).len();
        for (i, chunk) in pcm_16k.chunks(STREAM_BATCH_FEED_SAMPLES).enumerate() {
            let is_last = i + 1 == n_chunks;
            self.feed_streaming_chunk(chunk, is_last)?;
        }
        self.decode_current(false, None, 0)
    }
}

fn configured_idle_unload_secs() -> u64 {
    std::env::var("CRABB_IDLE_UNLOAD_SECS")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_IDLE_UNLOAD_SECS)
}

pub enum ConfigCommand {
    Apply(AppConfig),
    UnloadNow,
}

enum ControlJob {
    PrepareModel,
    Config(ConfigCommand),
    StreamChunk {
        utterance_id: u64,
        chunk_seq: u32,
        pcm_16k: Vec<f32>,
        is_final_segment: bool,
        is_final_utterance: bool,
        request_partial: bool,
        stats: Option<UtteranceAudioStats>,
    },
    EndOfUtterance {
        utterance_id: u64,
        cancelled: bool,
        stats: Option<UtteranceAudioStats>,
    },
    WholeClip {
        utterance_id: u64,
        pcm_16k: Vec<f32>,
    },
    Shutdown,
}

struct WorkerMailbox {
    queue: VecDeque<ControlJob>,
}

pub struct AsrWorker {
    audio_tx: SyncSender<AudioEvent>,
    mailbox: Arc<(Mutex<WorkerMailbox>, Condvar)>,
    events: Arc<Mutex<VecDeque<TranscriptEvent>>>,
    abort_flags: Arc<AbortFlags>,
    active_utterance_id: Arc<AtomicU64>,
    finalizing_utterance_id: Arc<AtomicU64>,
    utterance_mode: Arc<AtomicU8>,
    asr_busy: Arc<AtomicBool>,
    model_loaded: Arc<AtomicBool>,
    idle_unload_secs: Arc<AtomicU64>,
    last_activity_unix_ms: Arc<AtomicU64>,
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl AsrWorker {
    pub fn spawn(hwnd: HWND, notify_msg: u32) -> Self {
        Self::spawn_with_unload_secs(hwnd, notify_msg, configured_idle_unload_secs())
    }

    pub fn spawn_with_unload_secs(hwnd: HWND, notify_msg: u32, unload_secs: u64) -> Self {
        let mut cfg = AppConfig::default_for_ram_mb(8192);
        cfg.idle_unload_secs = unload_secs;
        Self::spawn_with_config(hwnd, notify_msg, &cfg)
    }

    pub fn spawn_with_config(hwnd: HWND, notify_msg: u32, initial_cfg: &AppConfig) -> Self {
        let (audio_tx, audio_rx) = mpsc::sync_channel::<AudioEvent>(32);
        let mailbox = Arc::new((
            Mutex::new(WorkerMailbox {
                queue: VecDeque::new(),
            }),
            Condvar::new(),
        ));
        let events: Arc<Mutex<VecDeque<TranscriptEvent>>> = Arc::new(Mutex::new(VecDeque::new()));
        let abort_flags = Arc::new(AbortFlags::new());
        let active_utterance_id = Arc::new(AtomicU64::new(0));
        let finalizing_utterance_id = Arc::new(AtomicU64::new(0));
        let utterance_mode = Arc::new(AtomicU8::new(0));
        let asr_busy = Arc::new(AtomicBool::new(false));
        let model_loaded = Arc::new(AtomicBool::new(false));
        let idle_unload_secs = Arc::new(AtomicU64::new(initial_cfg.idle_unload_secs));
        let last_activity_unix_ms = Arc::new(AtomicU64::new(now_unix_ms()));
        let cfg_clone = initial_cfg.clone();

        let mb_fwd = Arc::clone(&mailbox);
        thread::spawn(move || {
            let (ref lock, ref cv) = *mb_fwd;
            while let Ok(ev) = audio_rx.recv() {
                if let Ok(mut mb) = lock.lock() {
                    match ev {
                        AudioEvent::StreamChunk {
                            utterance_id,
                            chunk_seq,
                            pcm_16k,
                            is_final_segment,
                            is_final_utterance,
                            request_partial,
                            stats,
                        } => mb.queue.push_back(ControlJob::StreamChunk {
                            utterance_id,
                            chunk_seq,
                            pcm_16k,
                            is_final_segment,
                            is_final_utterance,
                            request_partial,
                            stats,
                        }),
                        AudioEvent::EndOfUtterance {
                            utterance_id,
                            cancelled,
                            stats,
                        } => mb.queue.push_back(ControlJob::EndOfUtterance {
                            utterance_id,
                            cancelled,
                            stats,
                        }),
                    }
                    cv.notify_one();
                }
            }
        });

        let mb_worker = Arc::clone(&mailbox);
        let events_shared = Arc::clone(&events);
        let flags_shared = Arc::clone(&abort_flags);
        let active_shared = Arc::clone(&active_utterance_id);
        let finalizing_shared = Arc::clone(&finalizing_utterance_id);
        let mode_shared = Arc::clone(&utterance_mode);
        let busy_shared = Arc::clone(&asr_busy);
        let loaded_shared = Arc::clone(&model_loaded);
        let unload_shared = Arc::clone(&idle_unload_secs);
        let activity_shared = Arc::clone(&last_activity_unix_ms);

        thread::spawn(move || {
            let push_ev = |ev: TranscriptEvent| {
                if let Ok(mut q) = events_shared.lock() {
                    q.push_back(ev);
                }
                unsafe {
                    PostMessageW(hwnd, notify_msg, 0, 0);
                }
            };

            // Lazy boot: start with engine = None so idle startup holds zero Moonshine weights (~26-35 MB).
            if find_onnxruntime_dll_path().is_none() {
                push_ev(TranscriptEvent::ModelError(
                    "onnxruntime.dll missing".to_string(),
                ));
            } else if let Some((model_label, _)) = find_moonshine_model_dir_for(&cfg_clone) {
                push_ev(TranscriptEvent::ModelReady {
                    name: format!("{model_label}-int8"),
                    vad_active: find_silero_vad_onnx_path().is_some(),
                });
            } else {
                push_ev(TranscriptEvent::ModelError(
                    "MOONSHINE v2 MODEL MISSING".to_string(),
                ));
            }

            let mut current_cfg = cfg_clone;
            let mut engine: Option<MoonshineEngine> = None;
            let mut last_load_ms: u32 = 0;
            let mut last_activity = Instant::now();
            activity_shared.store(now_unix_ms(), Ordering::Release);
            set_diag_enabled(current_cfg.diag_enabled);

            let mut post_processor = RulePostProcessor::from_options(CleanupOptions {
                strip_fillers: current_cfg.strip_fillers,
                collapse_stutters: current_cfg.collapse_stutters,
                strip_tags: current_cfg.strip_tags,
                spoken_punctuation: current_cfg.spoken_punctuation,
            });
            let active_mode = || -> DictationMode {
                if mode_shared.load(Ordering::Acquire) == 1 {
                    DictationMode::Raw
                } else {
                    DictationMode::Polished
                }
            };
            let mut acc_utterance_id = 0u64;
            let mut accumulated_raw = String::new();
            let mut post_vad_diag: Vec<f32> = Vec::new();
            let mut total_asr_ms = 0u32;

            let clear_session = |acc_raw: &mut String,
                                 post_vad: &mut Vec<f32>,
                                 asr_ms: &mut u32,
                                 eng: &mut Option<MoonshineEngine>| {
                acc_raw.clear();
                if !post_vad.is_empty() {
                    post_vad.fill(0.0);
                    post_vad.clear();
                }
                *asr_ms = 0;
                if let Some(ref mut m) = eng {
                    m.reset();
                }
            };

            let ensure_loaded = |eng: &mut Option<MoonshineEngine>,
                                 cfg: &AppConfig,
                                 load_ms_out: &mut u32|
             -> Result<(), String> {
                if eng.is_some() {
                    return Ok(());
                }
                let t0 = Instant::now();
                let loaded = MoonshineEngine::load_for_config(cfg)?;
                *load_ms_out = t0.elapsed().as_millis() as u32;
                *eng = Some(loaded);
                loaded_shared.store(true, Ordering::Release);
                Ok(())
            };

            let finish_diag = |uid: u64,
                               raw_text: &str,
                               clean_text: &str,
                               asr_ms: u32,
                               reload_ms: u32,
                               stats: Option<UtteranceAudioStats>,
                               post_vad: &mut Vec<f32>| {
                if let Some(mut s) = stats {
                    if is_diag_enabled() {
                        let rec = DiagUtteranceRecord {
                            utterance_id: uid,
                            rms_dbfs: s.rms_dbfs,
                            peak_dbfs: s.peak_dbfs,
                            clip_ratio: s.clip_ratio,
                            noise_floor_dbfs: s.noise_floor_dbfs,
                            vad_speech_ms: s.vad_speech_ms,
                            cold_start_ms: s.cold_start_ms.max(reload_ms),
                            asr_ms,
                            engine: "moonshine-v2-small-int8",
                            model: "moonshine-v2-small",
                            raw_text,
                            clean_text,
                            raw_16k: &s.raw_16k,
                            post_vad_16k: post_vad,
                        };
                        dump_utterance_diag(&rec);
                    }
                    if !s.raw_16k.is_empty() {
                        s.raw_16k.fill(0.0);
                        s.raw_16k.clear();
                    }
                }
                if !post_vad.is_empty() {
                    post_vad.fill(0.0);
                    post_vad.clear();
                }
            };

            let pop_next_or_unload = |eng: &mut Option<MoonshineEngine>,
                                      last_act: &mut Instant|
             -> Option<ControlJob> {
                let (ref lock, ref cv) = *mb_worker;
                let mut mb = lock.lock().ok()?;
                loop {
                    if let Some(job) = mb.queue.pop_front() {
                        return Some(job);
                    }
                    let u_secs = unload_shared.load(Ordering::Acquire);
                    if eng.is_some() && u_secs > 0 {
                        let elapsed = last_act.elapsed();
                        let timeout = Duration::from_secs(u_secs);
                        if elapsed >= timeout {
                            // Auto-unload Moonshine after idle timeout so RAM returns to ~26-35 MB baseline.
                            *eng = None;
                            loaded_shared.store(false, Ordering::Release);
                            continue;
                        }
                        let wait = timeout - elapsed;
                        let (next_mb, _) = cv.wait_timeout(mb, wait).ok()?;
                        mb = next_mb;
                    } else {
                        mb = cv.wait(mb).ok()?;
                    }
                }
            };

            while let Some(job) = pop_next_or_unload(&mut engine, &mut last_activity) {
                match job {
                    ControlJob::Shutdown => break,
                    ControlJob::Config(ConfigCommand::UnloadNow) => {
                        engine = None;
                        loaded_shared.store(false, Ordering::Release);
                    }
                    ControlJob::Config(ConfigCommand::Apply(new_cfg)) => {
                        let model_changed = new_cfg.engine != current_cfg.engine
                            || new_cfg.model != current_cfg.model
                            || new_cfg.language != current_cfg.language
                            || new_cfg.ram_tier != current_cfg.ram_tier;
                        if model_changed && engine.is_some() {
                            // Drop-before-load: never keep two models resident simultaneously.
                            engine = None;
                            loaded_shared.store(false, Ordering::Release);
                        }
                        unload_shared.store(new_cfg.idle_unload_secs, Ordering::Release);
                        set_diag_enabled(new_cfg.diag_enabled);
                        post_processor = RulePostProcessor::from_options(CleanupOptions {
                            strip_fillers: new_cfg.strip_fillers,
                            collapse_stutters: new_cfg.collapse_stutters,
                            strip_tags: new_cfg.strip_tags,
                            spoken_punctuation: new_cfg.spoken_punctuation,
                        });
                        current_cfg = new_cfg;
                        if let Some((model_label, _)) = find_moonshine_model_dir_for(&current_cfg) {
                            push_ev(TranscriptEvent::ModelReady {
                                name: format!("{model_label}-int8"),
                                vad_active: find_silero_vad_onnx_path().is_some(),
                            });
                        }
                    }
                    ControlJob::PrepareModel => {
                        busy_shared.store(true, Ordering::Release);
                        if let Err(e) = ensure_loaded(&mut engine, &current_cfg, &mut last_load_ms) {
                            push_ev(TranscriptEvent::ModelError(e));
                        } else if let Some(ref mut m) = engine {
                            m.reset();
                        }
                        busy_shared.store(false, Ordering::Release);
                        last_activity = Instant::now();
                        activity_shared.store(now_unix_ms(), Ordering::Release);
                    }
                    ControlJob::WholeClip {
                        utterance_id,
                        mut pcm_16k,
                    } => {
                        if utterance_id != active_shared.load(Ordering::Acquire)
                            || flags_shared.cancel_utterance.load(Ordering::Acquire)
                        {
                            pcm_16k.fill(0.0);
                            continue;
                        }
                        busy_shared.store(true, Ordering::Release);
                        if let Err(e) = ensure_loaded(&mut engine, &current_cfg, &mut last_load_ms) {
                            pcm_16k.fill(0.0);
                            busy_shared.store(false, Ordering::Release);
                            push_ev(TranscriptEvent::Error {
                                utterance_id,
                                message: e,
                            });
                            continue;
                        }
                        let t0 = Instant::now();
                        let res = match engine.as_mut() {
                            Some(m) => m.transcribe(&pcm_16k),
                            None => Err("MOONSHINE NOT LOADED".to_string()),
                        };
                        pcm_16k.fill(0.0);
                        busy_shared.store(false, Ordering::Release);
                        last_activity = Instant::now();
                        activity_shared.store(now_unix_ms(), Ordering::Release);

                        if utterance_id != active_shared.load(Ordering::Acquire)
                            || flags_shared.cancel_utterance.load(Ordering::Acquire)
                        {
                            continue;
                        }
                        match res {
                            Ok(raw) => {
                                let mode = active_mode();
                                let clean = post_processor.process_with_mode(&raw, mode);
                                push_ev(TranscriptEvent::Final {
                                    utterance_id,
                                    text: clean,
                                    latency_ms: t0.elapsed().as_millis() as u32,
                                    mode,
                                });
                            }
                            Err(msg) => {
                                if msg != "ABORTED" {
                                    push_ev(TranscriptEvent::Error {
                                        utterance_id,
                                        message: msg,
                                    });
                                }
                            }
                        }
                    }
                    ControlJob::StreamChunk {
                        utterance_id,
                        chunk_seq: _,
                        mut pcm_16k,
                        is_final_segment,
                        is_final_utterance,
                        request_partial,
                        stats,
                    } => {
                        if utterance_id != active_shared.load(Ordering::Acquire)
                            || flags_shared.cancel_utterance.load(Ordering::Acquire)
                        {
                            pcm_16k.fill(0.0);
                            clear_session(
                                &mut accumulated_raw,
                                &mut post_vad_diag,
                                &mut total_asr_ms,
                                &mut engine,
                            );
                            drop(stats);
                            continue;
                        }
                        if acc_utterance_id != utterance_id {
                            acc_utterance_id = utterance_id;
                            clear_session(
                                &mut accumulated_raw,
                                &mut post_vad_diag,
                                &mut total_asr_ms,
                                &mut engine,
                            );
                        }
                        if is_diag_enabled() {
                            post_vad_diag.extend_from_slice(&pcm_16k);
                        }

                        busy_shared.store(true, Ordering::Release);
                        if let Err(e) = ensure_loaded(&mut engine, &current_cfg, &mut last_load_ms) {
                            pcm_16k.fill(0.0);
                            busy_shared.store(false, Ordering::Release);
                            clear_session(
                                &mut accumulated_raw,
                                &mut post_vad_diag,
                                &mut total_asr_ms,
                                &mut engine,
                            );
                            drop(stats);
                            push_ev(TranscriptEvent::Error {
                                utterance_id,
                                message: e,
                            });
                            continue;
                        }

                        let t0 = Instant::now();
                        let feed_res = match engine.as_mut() {
                            Some(m) => m.feed_streaming_chunk(&pcm_16k, is_final_segment),
                            None => Err("MOONSHINE NOT LOADED".to_string()),
                        };
                        pcm_16k.fill(0.0);

                        if let Err(msg) = feed_res {
                            busy_shared.store(false, Ordering::Release);
                            clear_session(
                                &mut accumulated_raw,
                                &mut post_vad_diag,
                                &mut total_asr_ms,
                                &mut engine,
                            );
                            drop(stats);
                            push_ev(TranscriptEvent::Error {
                                utterance_id,
                                message: msg,
                            });
                            continue;
                        }

                        // Skip speculative decode if user already released hotkey and this isn't final, OR queue has pending audio.
                        let has_more_queued = mb_worker
                            .0
                            .lock()
                            .map(|g| !g.queue.is_empty())
                            .unwrap_or(false);
                        let is_finalizing = finalizing_shared.load(Ordering::Acquire) == utterance_id;
                        let should_decode = is_final_segment
                            || (request_partial && !has_more_queued && !is_finalizing);

                        let step_res = if should_decode {
                            let res = match engine.as_mut() {
                                Some(m) => m.decode_current(
                                    !is_final_segment,
                                    Some(&flags_shared),
                                    utterance_id,
                                ),
                                None => Err("MOONSHINE NOT LOADED".to_string()),
                            };
                            Some(res)
                        } else {
                            None
                        };
                        busy_shared.store(false, Ordering::Release);
                        last_activity = Instant::now();
                        activity_shared.store(now_unix_ms(), Ordering::Release);

                        if utterance_id != active_shared.load(Ordering::Acquire)
                            || flags_shared.cancel_utterance.load(Ordering::Acquire)
                        {
                            clear_session(
                                &mut accumulated_raw,
                                &mut post_vad_diag,
                                &mut total_asr_ms,
                                &mut engine,
                            );
                            drop(stats);
                            continue;
                        }

                        if let Some(res) = step_res {
                            match res {
                                Ok(raw) => {
                                    let release_ms = t0.elapsed().as_millis() as u32;
                                    if is_final_segment {
                                        total_asr_ms = total_asr_ms.saturating_add(release_ms);
                                        accumulated_raw = merge_chunk_text(&accumulated_raw, &raw);
                                        if let Some(ref mut m) = engine {
                                            m.reset();
                                        }
                                        let mode = active_mode();
                                        if is_final_utterance {
                                            let clean_text = post_processor
                                                .process_with_mode(&accumulated_raw, mode);
                                            let raw_copy = accumulated_raw.clone();
                                            let asr_ms_copy = total_asr_ms;
                                            finish_diag(
                                                utterance_id,
                                                &raw_copy,
                                                &clean_text,
                                                asr_ms_copy,
                                                last_load_ms,
                                                stats,
                                                &mut post_vad_diag,
                                            );
                                            last_load_ms = 0;
                                            clear_session(
                                                &mut accumulated_raw,
                                                &mut post_vad_diag,
                                                &mut total_asr_ms,
                                                &mut engine,
                                            );
                                            push_ev(TranscriptEvent::Final {
                                                utterance_id,
                                                text: clean_text,
                                                latency_ms: release_ms,
                                                mode,
                                            });
                                        } else {
                                            let partial = post_processor
                                                .process_with_mode(&accumulated_raw, mode);
                                            if !partial.is_empty() {
                                                push_ev(TranscriptEvent::Partial {
                                                    utterance_id,
                                                    text: partial,
                                                    mode,
                                                });
                                            }
                                            drop(stats);
                                        }
                                    } else {
                                        // Live partial straight from cached encoded frames
                                        total_asr_ms = total_asr_ms.saturating_add(release_ms);
                                        let mode = active_mode();
                                        let preview = merge_chunk_text(&accumulated_raw, &raw);
                                        let clean_partial =
                                            post_processor.process_with_mode(&preview, mode);
                                        if !clean_partial.is_empty() {
                                            push_ev(TranscriptEvent::Partial {
                                                utterance_id,
                                                text: clean_partial,
                                                mode,
                                            });
                                        }
                                    }
                                }
                                Err(msg) => {
                                    clear_session(
                                        &mut accumulated_raw,
                                        &mut post_vad_diag,
                                        &mut total_asr_ms,
                                        &mut engine,
                                    );
                                    drop(stats);
                                    if msg != "ABORTED" {
                                        push_ev(TranscriptEvent::Error {
                                            utterance_id,
                                            message: msg,
                                        });
                                    }
                                }
                            }
                        } else if is_final_utterance {
                            // Segment ended with zero memory frames -> emit Final cleanly
                            let mode = active_mode();
                            let clean_text = post_processor.process_with_mode(&accumulated_raw, mode);
                            finish_diag(
                                utterance_id,
                                &accumulated_raw,
                                &clean_text,
                                total_asr_ms,
                                last_load_ms,
                                stats,
                                &mut post_vad_diag,
                            );
                            last_load_ms = 0;
                            clear_session(
                                &mut accumulated_raw,
                                &mut post_vad_diag,
                                &mut total_asr_ms,
                                &mut engine,
                            );
                            push_ev(TranscriptEvent::Final {
                                utterance_id,
                                text: clean_text,
                                latency_ms: 0,
                                mode,
                            });
                        }
                    }
                    ControlJob::EndOfUtterance {
                        utterance_id,
                        cancelled,
                        stats,
                    } => {
                        if utterance_id != active_shared.load(Ordering::Acquire) {
                            if acc_utterance_id == utterance_id {
                                clear_session(
                                    &mut accumulated_raw,
                                    &mut post_vad_diag,
                                    &mut total_asr_ms,
                                    &mut engine,
                                );
                            }
                            drop(stats);
                            continue;
                        }
                        if cancelled || flags_shared.cancel_utterance.load(Ordering::Acquire) {
                            if stats.is_some()
                                && !flags_shared.cancel_utterance.load(Ordering::Acquire)
                            {
                                finish_diag(
                                    utterance_id,
                                    "",
                                    "",
                                    0,
                                    last_load_ms,
                                    stats,
                                    &mut post_vad_diag,
                                );
                                last_load_ms = 0;
                            }
                            if acc_utterance_id == utterance_id {
                                clear_session(
                                    &mut accumulated_raw,
                                    &mut post_vad_diag,
                                    &mut total_asr_ms,
                                    &mut engine,
                                );
                            }
                            push_ev(TranscriptEvent::Final {
                                utterance_id,
                                text: String::new(),
                                latency_ms: 0,
                                mode: active_mode(),
                            });
                        } else if acc_utterance_id == utterance_id {
                            let mode = active_mode();
                            let clean_text = post_processor.process_with_mode(&accumulated_raw, mode);
                            let raw_copy = accumulated_raw.clone();
                            let asr_ms_copy = total_asr_ms;
                            finish_diag(
                                utterance_id,
                                &raw_copy,
                                &clean_text,
                                asr_ms_copy,
                                last_load_ms,
                                stats,
                                &mut post_vad_diag,
                            );
                            last_load_ms = 0;
                            clear_session(
                                &mut accumulated_raw,
                                &mut post_vad_diag,
                                &mut total_asr_ms,
                                &mut engine,
                            );
                            push_ev(TranscriptEvent::Final {
                                utterance_id,
                                text: clean_text,
                                latency_ms: asr_ms_copy,
                                mode,
                            });
                        } else {
                            finish_diag(
                                utterance_id,
                                "",
                                "",
                                0,
                                last_load_ms,
                                stats,
                                &mut post_vad_diag,
                            );
                            last_load_ms = 0;
                            push_ev(TranscriptEvent::Final {
                                utterance_id,
                                text: String::new(),
                                latency_ms: 0,
                                mode: active_mode(),
                            });
                        }
                        last_activity = Instant::now();
                        activity_shared.store(now_unix_ms(), Ordering::Release);
                    }
                }
            }
        });

        Self {
            audio_tx,
            mailbox,
            events,
            abort_flags,
            active_utterance_id,
            finalizing_utterance_id,
            utterance_mode,
            asr_busy,
            model_loaded,
            idle_unload_secs,
            last_activity_unix_ms,
        }
    }

    pub fn is_model_loaded(&self) -> bool {
        self.model_loaded.load(Ordering::Acquire)
    }

    pub fn model_loaded_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.model_loaded)
    }

    pub fn idle_unload_secs_flag(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.idle_unload_secs)
    }

    pub fn last_activity_unix_ms_flag(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.last_activity_unix_ms)
    }

    pub fn idle_countdown_secs(&self) -> Option<u64> {
        if !self.is_model_loaded() {
            return None;
        }
        let limit = self.idle_unload_secs.load(Ordering::Acquire);
        if limit == 0 {
            return None;
        }
        let last = self.last_activity_unix_ms.load(Ordering::Acquire);
        let elapsed_secs = now_unix_ms().saturating_sub(last) / 1000;
        Some(limit.saturating_sub(elapsed_secs))
    }

    pub fn apply_config(&self, cfg: &AppConfig) {
        let (ref lock, ref cv) = *self.mailbox;
        if let Ok(mut mb) = lock.lock() {
            mb.queue
                .push_back(ControlJob::Config(ConfigCommand::Apply(cfg.clone())));
            cv.notify_one();
        }
    }

    pub fn unload_now(&self) {
        let (ref lock, ref cv) = *self.mailbox;
        if let Ok(mut mb) = lock.lock() {
            mb.queue
                .push_back(ControlJob::Config(ConfigCommand::UnloadNow));
            cv.notify_one();
        }
    }

    pub fn audio_sender(&self) -> SyncSender<AudioEvent> {
        self.audio_tx.clone()
    }

    pub fn busy_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.asr_busy)
    }

    pub fn begin_utterance(&self) -> u64 {
        self.begin_utterance_with_mode(DictationMode::Polished)
    }

    pub fn begin_utterance_with_mode(&self, mode: DictationMode) -> u64 {
        self.utterance_mode.store(
            match mode {
                DictationMode::Polished => 0,
                DictationMode::Raw => 1,
            },
            Ordering::Release,
        );
        let next = self.active_utterance_id.fetch_add(1, Ordering::AcqRel) + 1;
        self.abort_flags
            .cancel_utterance
            .store(false, Ordering::Release);
        self.abort_flags
            .active_utterance_id
            .store(next, Ordering::Release);
        // Kick off lazy load in parallel while WASAPI opens & user speaks
        let (ref lock, ref cv) = *self.mailbox;
        if let Ok(mut mb) = lock.lock() {
            mb.queue.push_back(ControlJob::PrepareModel);
            cv.notify_one();
        }
        next
    }

    pub fn mark_finalizing(&self, utterance_id: u64) {
        self.finalizing_utterance_id
            .store(utterance_id, Ordering::Release);
    }

    pub fn cancel_current(&self) {
        self.abort_flags
            .cancel_utterance
            .store(true, Ordering::Release);
        let next = self.active_utterance_id.fetch_add(1, Ordering::AcqRel) + 1;
        self.abort_flags
            .active_utterance_id
            .store(next, Ordering::Release);
        let (ref lock, ref cv) = *self.mailbox;
        if let Ok(mut mb) = lock.lock() {
            mb.queue.retain(|job| !matches!(job, ControlJob::StreamChunk { .. }));
            cv.notify_one();
        }
    }

    pub fn current_utterance_id(&self) -> u64 {
        self.active_utterance_id.load(Ordering::Acquire)
    }

    pub fn transcribe_test_clip(&self, utterance_id: u64, pcm_16k: Vec<f32>) {
        let (ref lock, ref cv) = *self.mailbox;
        if let Ok(mut mb) = lock.lock() {
            mb.queue.push_back(ControlJob::WholeClip {
                utterance_id,
                pcm_16k,
            });
            cv.notify_one();
        }
    }

    pub fn drain_events(&self) -> Vec<TranscriptEvent> {
        let mut out = Vec::new();
        if let Ok(mut q) = self.events.lock() {
            while let Some(ev) = q.pop_front() {
                out.push(ev);
            }
        }
        out
    }
}

impl Drop for AsrWorker {
    fn drop(&mut self) {
        self.cancel_current();
        let (ref lock, ref cv) = *self.mailbox;
        if let Ok(mut mb) = lock.lock() {
            mb.queue.push_back(ControlJob::Shutdown);
            cv.notify_one();
        }
    }
}

fn trim_repetition_loop(tokens: &mut Vec<i64>) -> bool {
    let n = tokens.len();
    for period in 1..=3 {
        let span = period * 3;
        if n >= span {
            let tail = &tokens[n - span..];
            if tail[..period] == tail[period..period * 2]
                && tail[period..period * 2] == tail[period * 2..]
            {
                tokens.truncate(n - period * 2);
                return true;
            }
        }
    }
    false
}

/// Merges overlapping chunk transcripts while deduplicating 1..6 repeated edge words.
pub fn merge_chunk_text(existing: &str, addition: &str) -> String {
    let a = existing.trim();
    let b = addition.trim();
    if a.is_empty() {
        return b.to_string();
    }
    if b.is_empty() {
        return a.to_string();
    }

    let words_a: Vec<&str> = a.split_whitespace().collect();
    let words_b: Vec<&str> = b.split_whitespace().collect();
    let norm = |w: &str| -> String {
        w.trim_matches(|c: char| !c.is_alphanumeric())
            .to_ascii_lowercase()
    };

    let max_k = words_a.len().min(words_b.len()).min(6);
    let mut overlap = 0usize;
    for k in (1..=max_k).rev() {
        let tail_a = &words_a[words_a.len() - k..];
        let head_b = &words_b[..k];
        let matched = tail_a.iter().zip(head_b.iter()).all(|(x, y)| {
            let nx = norm(x);
            let ny = norm(y);
            !nx.is_empty() && nx == ny
        });
        if matched {
            overlap = k;
            break;
        }
    }

    if overlap == words_b.len() {
        return a.to_string();
    }
    let rest = words_b[overlap..].join(" ");
    if rest.is_empty() {
        a.to_string()
    } else {
        format!("{a} {rest}")
    }
}

pub fn find_sample_wav() -> Option<PathBuf> {
    for root in crate::ort::candidate_roots() {
        let p = root
            .join("vendor")
            .join("whisper.cpp")
            .join("samples")
            .join("jfk.wav");
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizer_handles_sentencepiece_spaces_and_byte_fallback() {
        let json = r#"{"added_tokens":[{"id":1,"content":"<s>","special":true},{"id":2,"content":"</s>","special":true},{"id":32000,"content":"<<ST_0>>","special":true}],"model":{"vocab":{"<unk>":0,"<s>":1,"</s>":2,"<0xE2>":3,"<0x80>":4,"<0x94>":5,"\u2581Hello":10,"\u2581world":11}}}"#;
        let tok = TokenizerTable::from_json_str(json, 32768).expect("tokenizer parses");
        let text = tok.tokens_to_text(&[1, 10, 3, 4, 5, 11, 2, 32000]);
        assert_eq!(text, "Hello— world");
    }

    #[test]
    fn merges_overlapping_chunk_boundaries() {
        assert_eq!(
            merge_chunk_text("We are going to the", "to the store now."),
            "We are going to the store now."
        );
        assert_eq!(
            merge_chunk_text("First sentence.", "Second sentence."),
            "First sentence. Second sentence."
        );
    }

    #[test]
    fn repetition_loop_guard_trims_degenerate_cycles() {
        let mut single = vec![10, 20, 30, 30, 30];
        assert!(trim_repetition_loop(&mut single));
        assert_eq!(single, vec![10, 20, 30]);

        let mut pair = vec![5, 12, 13, 12, 13, 12, 13];
        assert!(trim_repetition_loop(&mut pair));
        assert_eq!(pair, vec![5, 12, 13]);

        let mut normal = vec![5, 12, 12, 13];
        assert!(!trim_repetition_loop(&mut normal));
        assert_eq!(normal, vec![5, 12, 12, 13]);
    }

    #[test]
    fn moonshine_streams_jfk_and_rejects_silence() {
        if find_moonshine_model_dir().is_none() || find_onnxruntime_dll_path().is_none() {
            return;
        }
        let wav = find_sample_wav().expect("jfk.wav sample should exist");
        let (pcm, _) = crate::diag::load_wav_any_to_16k_mono(&wav).expect("valid jfk.wav");

        let mut engine = MoonshineEngine::load_default().expect("MoonshineEngine should load");
        let t0 = Instant::now();
        let text = engine
            .transcribe(&pcm)
            .expect("moonshine transcription should succeed");
        let elapsed_ms = t0.elapsed().as_millis();
        eprintln!(
            "Moonshine JFK ({elapsed_ms} ms): frontend={:.1}ms encoder={:.1}ms({}x) adapter={:.1}ms cross_kv={:.1}ms decoder={:.1}ms({}x) mem_len={} | {text}",
            engine.state.frontend_ns as f64 / 1e6,
            engine.state.encoder_ns as f64 / 1e6,
            engine.state.encoder_calls,
            engine.state.adapter_ns as f64 / 1e6,
            engine.state.cross_kv_ns as f64 / 1e6,
            engine.state.decoder_ns as f64 / 1e6,
            engine.state.decoder_calls,
            engine.state.memory_len,
        );
        assert!(
            text.to_ascii_lowercase().contains("fellow americans"),
            "unexpected Moonshine transcript: {text}"
        );

        let sil = vec![0.0f32; 16_000 * 2];
        let sil_text = engine.transcribe(&sil).expect("silence ok");
        assert!(sil_text.trim().is_empty(), "silence should be empty: {sil_text}");
    }

    #[test]
    fn worker_always_emits_final_on_end_of_utterance_and_cancels_cleanly() {
        let worker = AsrWorker::spawn(0, 0);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut ready = false;
        while Instant::now() < deadline {
            for ev in worker.drain_events() {
                if matches!(ev, TranscriptEvent::ModelReady { .. }) {
                    ready = true;
                }
            }
            if ready {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(ready, "AsrWorker should emit ModelReady lazily at boot");

        let uid1 = worker.begin_utterance();
        let _ = worker.audio_sender().send(AudioEvent::EndOfUtterance {
            utterance_id: uid1,
            cancelled: true,
            stats: None,
        });

        let deadline = Instant::now() + Duration::from_secs(10);
        let mut got_final = false;
        while Instant::now() < deadline {
            for ev in worker.drain_events() {
                if let TranscriptEvent::Final {
                    utterance_id,
                    text,
                    ..
                } = ev
                {
                    if utterance_id == uid1 {
                        assert!(text.is_empty());
                        got_final = true;
                    }
                }
            }
            if got_final {
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }
        assert!(got_final, "cancelled EndOfUtterance must emit empty Final");
    }

    #[test]
    fn worker_idle_unloads_after_timeout_and_reloads_cleanly() {
        if find_moonshine_model_dir().is_none() || find_onnxruntime_dll_path().is_none() {
            return;
        }
        let worker = AsrWorker::spawn_with_unload_secs(0, 0, 1);
        assert!(!worker.is_model_loaded(), "Moonshine must stay unloaded at boot");

        let _ = worker.begin_utterance();
        let load_deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < load_deadline && !worker.is_model_loaded() {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(worker.is_model_loaded(), "begin_utterance should lazy-load Moonshine");

        let unload_deadline = Instant::now() + Duration::from_secs(6);
        while Instant::now() < unload_deadline && worker.is_model_loaded() {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(!worker.is_model_loaded(), "idle timeout should auto-unload Moonshine");

        let _ = worker.begin_utterance();
        let reload_deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < reload_deadline && !worker.is_model_loaded() {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(worker.is_model_loaded(), "second begin_utterance should reload Moonshine");

        worker.unload_now();
        let manual_deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < manual_deadline && worker.is_model_loaded() {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(!worker.is_model_loaded(), "unload_now should immediately drop engine to None");
    }
}
