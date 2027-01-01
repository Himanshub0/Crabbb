#![allow(dead_code)]

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::cleanup::{parse_vocab_terms, CleanupOptions, RulePostProcessor};
use crate::config::{
    discover_models, load_rule_text_file, now_unix_ms, select_auto_model, AppConfig,
    DiscoveredModel,
};
use crate::diag::{dump_utterance_diag, is_diag_enabled, set_diag_enabled, DiagUtteranceRecord};
use crate::pipeline::{
    AudioEvent, DictationMode, TranscriptEvent, UtteranceAudioStats,
};
use crate::vad::find_silero_vad_onnx_path;
use crate::win32::{physical_core_count, PostMessageW, HWND};

const DEFAULT_IDLE_UNLOAD_SECS: u64 = 60;
const TOGGLE_MAX_SEGMENT_SAMPLES: usize = 20 * 16_000; // 20 s cap in Toggle mode (issue #127 guard)

pub fn load_vocab_phrases() -> Vec<String> {
    let raw = load_rule_text_file("vocab.txt");
    parse_vocab_terms(&raw)
}

/// Joins TinyASR `Word` tokens into text, honoring `w.join` (no space before CJK/Khmer sub-units).
pub fn words_to_string<'a>(words: impl IntoIterator<Item = &'a tinyasr::Word>) -> String {
    let mut out = String::new();
    for w in words {
        let t = w.text.trim();
        if t.is_empty() {
            continue;
        }
        if !out.is_empty() && !w.join {
            out.push(' ');
        }
        out.push_str(t);
    }
    out
}

fn lang_matches(code: &str, requested: &str) -> bool {
    let a = code.trim();
    let b = requested.trim();
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let same = |x: &str, y: &str| {
        x.len() == y.len()
            && x.bytes().zip(y.bytes()).all(|(c1, c2)| {
                c1.eq_ignore_ascii_case(&c2)
                    || (matches!(c1, b'-' | b'_') && matches!(c2, b'-' | b'_'))
            })
    };
    if same(a, b) {
        return true;
    }
    a.split(['-', '_'])
        .next()
        .is_some_and(|base| same(base, b))
}

pub fn resolve_pack_language(avail: &[&str], requested: &str) -> String {
    if let Some(exact) = avail.iter().find(|&&c| lang_matches(c, requested)) {
        return (*exact).to_string();
    }
    if let Some(en) = avail.iter().find(|&&c| lang_matches(c, "en")) {
        return (*en).to_string();
    }
    avail
        .first()
        .copied()
        .unwrap_or("en")
        .to_string()
}

pub fn find_tinyasr_pack_for(cfg: &AppConfig) -> Option<(String, PathBuf, Vec<String>)> {
    let models = discover_models();
    if models.is_empty() {
        return None;
    }
    let pick = |m: &DiscoveredModel| (m.name.clone(), m.path.clone(), m.langs.clone());

    if !cfg.model.eq_ignore_ascii_case("auto") && !cfg.model.trim().is_empty() {
        if let Some(found) = models
            .iter()
            .find(|m| m.name.eq_ignore_ascii_case(&cfg.model))
        {
            return Some(pick(found));
        }
        let custom = PathBuf::from(&cfg.model);
        if custom.is_file() {
            let name = custom
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("custom.tzf")
                .to_string();
            let langs = crate::config::read_tzf_langs(&custom);
            return Some((name, custom, langs));
        }
    }

    if let Some(auto_name) = select_auto_model(cfg.effective_ram_tier(), &models) {
        if let Some(found) = models.iter().find(|m| m.name == auto_name) {
            return Some(pick(found));
        }
    }
    models.first().map(pick)
}

/// Telegram TinyASR engine owning `tinyasr::Models` (INT4 Zipformer2 + pure-Rust Silero VAD).
pub struct TinyAsrEngine {
    model_name: String,
    model_path: PathBuf,
    models: tinyasr::Models,
    lang: String,
    beam: usize,
    threads: usize,
    vocab_phrases: Vec<String>,
}

impl TinyAsrEngine {
    pub fn load_default() -> Result<Self, String> {
        let cfg = AppConfig::default_for_ram_mb(8192);
        Self::load_for_config(&cfg)
    }

    pub fn load_for_config(cfg: &AppConfig) -> Result<Self, String> {
        let (name, path, _) = find_tinyasr_pack_for(cfg).ok_or_else(|| {
            "TINYASR MODEL MISSING (models/*.tzf)".to_string()
        })?;
        let vad_path = find_silero_vad_onnx_path()
            .ok_or_else(|| "silero_vad.onnx MISSING (models/silero_vad.onnx)".to_string())?;
        Self::load_from_paths(&name, &path, &vad_path, &cfg.language, cfg.beam)
    }

    pub fn load_from_paths(
        model_name: &str,
        tzf_path: &Path,
        vad_path: &Path,
        requested_lang: &str,
        beam: usize,
    ) -> Result<Self, String> {
        let mut models = tinyasr::Models::load_file(tzf_path, vad_path)
            .map_err(|e| format!("TinyASR load failed ({}): {e}", tzf_path.display()))?;
        let threads = physical_core_count().clamp(1, 4);
        models.set_threads(threads);

        let langs = models.langs();
        let lang = resolve_pack_language(&langs, requested_lang);
        let vocab_phrases = load_vocab_phrases();

        Ok(Self {
            model_name: model_name.to_string(),
            model_path: tzf_path.to_path_buf(),
            models,
            lang,
            beam: if beam <= 1 { 1 } else { beam.clamp(1, 8) },
            threads,
            vocab_phrases,
        })
    }

    pub fn name(&self) -> &str {
        &self.model_name
    }

    pub fn model_path(&self) -> &Path {
        &self.model_path
    }

    pub fn lang(&self) -> &str {
        &self.lang
    }

    pub fn beam(&self) -> usize {
        self.beam
    }

    pub fn threads(&self) -> usize {
        self.threads
    }

    pub fn supported_langs(&self) -> Vec<String> {
        self.models.langs().into_iter().map(String::from).collect()
    }

    pub fn set_language(&mut self, requested_lang: &str) {
        let langs = self.models.langs();
        self.lang = resolve_pack_language(&langs, requested_lang);
    }

    pub fn set_beam(&mut self, beam: usize) {
        self.beam = if beam <= 1 { 1 } else { beam.clamp(1, 8) };
    }

    pub fn set_vocab_phrases(&mut self, phrases: Vec<String>) {
        self.vocab_phrases = phrases;
    }

    pub fn reload_vocab(&mut self) {
        self.vocab_phrases = load_vocab_phrases();
    }

    pub fn start_stream(&self, toggle_mode: bool) -> TinyAsrStream<'_> {
        TinyAsrStream {
            models: &self.models,
            lang: self.lang.clone(),
            beam: self.beam,
            vocab_phrases: self.vocab_phrases.clone(),
            session: None,
            committed_words: Vec::new(),
            open_words: Vec::new(),
            tail_words: Vec::new(),
            prior_segments_text: String::new(),
            segment_samples: 0,
            toggle_mode,
        }
    }

    pub fn transcribe(&self, pcm_16k: &[f32]) -> Result<String, String> {
        if pcm_16k.is_empty() {
            return Ok(String::new());
        }
        let mut stream = self.start_stream(false);
        stream.push(pcm_16k)?;
        stream.finish_segment()
    }
}

/// Active streaming recognition session for one utterance (borrowing `&tinyasr::Models`).
pub struct TinyAsrStream<'m> {
    models: &'m tinyasr::Models,
    lang: String,
    beam: usize,
    vocab_phrases: Vec<String>,
    session: Option<tinyasr::Session<'m>>,
    committed_words: Vec<tinyasr::Word>,
    open_words: Vec<tinyasr::Word>,
    tail_words: Vec<tinyasr::Word>,
    prior_segments_text: String,
    segment_samples: usize,
    toggle_mode: bool,
}

impl<'m> TinyAsrStream<'m> {
    fn ensure_session(&mut self) -> Result<&mut tinyasr::Session<'m>, String> {
        if self.session.is_none() {
            let mut opts = tinyasr::Options::default();
            opts.beam = self.beam;
            let mut session = tinyasr::Session::new(self.models, &self.lang, opts)?;
            if !self.vocab_phrases.is_empty() {
                let refs: Vec<&str> = self.vocab_phrases.iter().map(|s| s.as_str()).collect();
                session.set_context_phrases(&refs, tinyasr::DEFAULT_CONTEXT_SCORE);
            }
            self.session = Some(session);
            self.segment_samples = 0;
        }
        Ok(self.session.as_mut().expect("session just created"))
    }

    fn apply_events(&mut self, events: Vec<tinyasr::Event>) -> bool {
        let mut changed = false;
        for ev in events {
            match ev {
                tinyasr::Event::Commit(words) => {
                    self.committed_words.extend(words);
                    changed = true;
                }
                tinyasr::Event::Replace(words) => {
                    self.committed_words = words;
                    changed = true;
                }
                tinyasr::Event::Partial { open, tail } => {
                    self.open_words = open;
                    self.tail_words = tail;
                    changed = true;
                }
                tinyasr::Event::Eou { .. } => {}
            }
        }
        changed
    }

    pub fn has_open_session(&self) -> bool {
        self.session.is_some()
    }

    pub fn segment_samples(&self) -> usize {
        self.segment_samples
    }

    pub fn live_text(&self) -> String {
        let seg = words_to_string(
            self.committed_words
                .iter()
                .chain(self.open_words.iter())
                .chain(self.tail_words.iter()),
        );
        merge_chunk_text(&self.prior_segments_text, &seg)
    }

    pub fn push(&mut self, pcm_16k: &[f32]) -> Result<bool, String> {
        if pcm_16k.is_empty() {
            return Ok(false);
        }
        let mut changed = false;
        if self.toggle_mode
            && self.session.is_some()
            && self.segment_samples + pcm_16k.len() > TOGGLE_MAX_SEGMENT_SAMPLES
        {
            // Issue #127 memory-growth guard: flush & recreate Session at 20 s boundary
            let _ = self.finish_segment()?;
            changed = true;
        }
        let session = self.ensure_session()?;
        let events = session.push(pcm_16k);
        self.segment_samples += pcm_16k.len();
        changed |= self.apply_events(events);
        Ok(changed)
    }

    pub fn finish_segment(&mut self) -> Result<String, String> {
        if let Some(mut session) = self.session.take() {
            let events = session.finish();
            self.apply_events(events);
            let seg = words_to_string(self.committed_words.iter());
            self.committed_words.clear();
            self.open_words.clear();
            self.tail_words.clear();
            self.segment_samples = 0;
            if !seg.trim().is_empty() {
                self.prior_segments_text = merge_chunk_text(&self.prior_segments_text, &seg);
            }
        }
        Ok(self.prior_segments_text.clone())
    }

    pub fn abort_and_drop(mut self) {
        self.session = None;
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
    active_utterance_id: Arc<AtomicU64>,
    finalizing_utterance_id: Arc<AtomicU64>,
    utterance_mode: Arc<AtomicU8>,
    utterance_toggle: Arc<AtomicBool>,
    cancel_utterance: Arc<AtomicBool>,
    asr_busy: Arc<AtomicBool>,
    model_loaded: Arc<AtomicBool>,
    idle_unload_secs: Arc<AtomicU64>,
    last_activity_unix_ms: Arc<AtomicU64>,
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
        let active_utterance_id = Arc::new(AtomicU64::new(0));
        let finalizing_utterance_id = Arc::new(AtomicU64::new(0));
        let utterance_mode = Arc::new(AtomicU8::new(0));
        let utterance_toggle = Arc::new(AtomicBool::new(false));
        let cancel_utterance = Arc::new(AtomicBool::new(false));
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
        let cancel_shared = Arc::clone(&cancel_utterance);
        let active_shared = Arc::clone(&active_utterance_id);
        let finalizing_shared = Arc::clone(&finalizing_utterance_id);
        let mode_shared = Arc::clone(&utterance_mode);
        let toggle_shared = Arc::clone(&utterance_toggle);
        let busy_shared = Arc::clone(&asr_busy);
        let loaded_shared = Arc::clone(&model_loaded);
        let unload_shared = Arc::clone(&idle_unload_secs);
        let activity_shared = Arc::clone(&last_activity_unix_ms);

        thread::spawn(move || {
            let push_ev = |ev: TranscriptEvent| {
                if let Ok(mut q) = events_shared.lock() {
                    q.push_back(ev);
                }
                if hwnd != 0 {
                    unsafe {
                        PostMessageW(hwnd, notify_msg, 0, 0);
                    }
                }
            };

            let emit_boot_status = |cfg: &AppConfig| {
                if find_silero_vad_onnx_path().is_none() {
                    push_ev(TranscriptEvent::ModelError(
                        "silero_vad.onnx missing".to_string(),
                    ));
                } else if let Some((pack_name, _, langs)) = find_tinyasr_pack_for(cfg) {
                    let lang_refs: Vec<&str> = langs.iter().map(|s| s.as_str()).collect();
                    let lang = if lang_refs.is_empty() {
                        cfg.language.clone()
                    } else {
                        resolve_pack_language(&lang_refs, &cfg.language)
                    };
                    push_ev(TranscriptEvent::ModelReady {
                        name: format!("{pack_name} [{lang} · b{}]", cfg.beam),
                        vad_active: true,
                    });
                } else {
                    push_ev(TranscriptEvent::ModelError(
                        "TINYASR MODEL MISSING (models/*.tzf)".to_string(),
                    ));
                }
            };

            // Lazy boot: start with engine = None so idle startup stays < 45 MB.
            emit_boot_status(&cfg_clone);

            let mut current_cfg = cfg_clone;
            let mut engine: Option<TinyAsrEngine> = None;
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

            let ensure_loaded = |eng: &mut Option<TinyAsrEngine>,
                                 cfg: &AppConfig,
                                 load_ms_out: &mut u32|
             -> Result<(), String> {
                if eng.is_some() {
                    return Ok(());
                }
                let t0 = Instant::now();
                let loaded = TinyAsrEngine::load_for_config(cfg)?;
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
                               model_label: &str,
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
                            engine: "tinyasr",
                            model: model_label,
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

            let pop_next_or_unload = |eng: &mut Option<TinyAsrEngine>,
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
                            // Auto-unload TinyASR weights after idle timeout so RAM returns to < 45 MB baseline.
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

            let pop_utterance_job = || -> Option<ControlJob> {
                let (ref lock, ref cv) = *mb_worker;
                let mut mb = lock.lock().ok()?;
                loop {
                    if let Some(job) = mb.queue.pop_front() {
                        return Some(job);
                    }
                    if cancel_shared.load(Ordering::Acquire) {
                        return None;
                    }
                    mb = cv.wait(mb).ok()?;
                }
            };

            let push_front_job = |job: ControlJob| {
                let (ref lock, ref cv) = *mb_worker;
                if let Ok(mut mb) = lock.lock() {
                    mb.queue.push_front(job);
                    cv.notify_one();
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
                        let pack_changed = new_cfg.model != current_cfg.model
                            || new_cfg.ram_tier != current_cfg.ram_tier;
                        if pack_changed && engine.is_some() {
                            // Drop-before-load: never keep two .tzf models resident simultaneously.
                            engine = None;
                            loaded_shared.store(false, Ordering::Release);
                        } else if let Some(ref mut eng) = engine {
                            eng.set_language(&new_cfg.language);
                            eng.set_beam(new_cfg.beam);
                            eng.reload_vocab();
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
                        emit_boot_status(&current_cfg);
                    }
                    ControlJob::PrepareModel => {
                        busy_shared.store(true, Ordering::Release);
                        if let Err(e) = ensure_loaded(&mut engine, &current_cfg, &mut last_load_ms) {
                            push_ev(TranscriptEvent::ModelError(e));
                        } else if let Some(ref mut eng) = engine {
                            eng.reload_vocab();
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
                            || cancel_shared.load(Ordering::Acquire)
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
                        let res = match engine.as_ref() {
                            Some(eng) => eng.transcribe(&pcm_16k),
                            None => Err("TINYASR NOT LOADED".to_string()),
                        };
                        pcm_16k.fill(0.0);
                        busy_shared.store(false, Ordering::Release);
                        last_activity = Instant::now();
                        activity_shared.store(now_unix_ms(), Ordering::Release);

                        if utterance_id != active_shared.load(Ordering::Acquire)
                            || cancel_shared.load(Ordering::Acquire)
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
                                push_ev(TranscriptEvent::Error {
                                    utterance_id,
                                    message: msg,
                                });
                            }
                        }
                    }
                    ControlJob::EndOfUtterance {
                        utterance_id,
                        cancelled: _,
                        stats,
                    } => {
                        if utterance_id == active_shared.load(Ordering::Acquire) {
                            finish_diag(
                                utterance_id,
                                "",
                                "",
                                0,
                                last_load_ms,
                                &current_cfg.model,
                                stats,
                                &mut Vec::new(),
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
                    first_chunk @ ControlJob::StreamChunk { .. } => {
                        let ControlJob::StreamChunk {
                            utterance_id: utt_id,
                            ..
                        } = &first_chunk
                        else {
                            unreachable!()
                        };
                        let utt_id = *utt_id;
                        if utt_id != active_shared.load(Ordering::Acquire)
                            || cancel_shared.load(Ordering::Acquire)
                        {
                            continue;
                        }

                        busy_shared.store(true, Ordering::Release);
                        if let Err(e) = ensure_loaded(&mut engine, &current_cfg, &mut last_load_ms) {
                            busy_shared.store(false, Ordering::Release);
                            push_ev(TranscriptEvent::Error {
                                utterance_id: utt_id,
                                message: e,
                            });
                            continue;
                        }
                        busy_shared.store(false, Ordering::Release);

                        let eng_ref = engine.as_ref().expect("just ensured loaded");
                        let model_label = eng_ref.name().to_string();
                        let toggle_mode = toggle_shared.load(Ordering::Acquire);
                        let mut stream = eng_ref.start_stream(toggle_mode);
                        let mut post_vad_diag: Vec<f32> = Vec::new();
                        let mut total_asr_ms: u32 = 0;
                        let mut next_job = Some(first_chunk);

                        while let Some(cur_job) = next_job.take().or_else(pop_utterance_job) {
                            if utt_id != active_shared.load(Ordering::Acquire)
                                || cancel_shared.load(Ordering::Acquire)
                            {
                                stream.abort_and_drop();
                                if !matches!(
                                    cur_job,
                                    ControlJob::StreamChunk { .. } | ControlJob::EndOfUtterance { .. }
                                ) {
                                    push_front_job(cur_job);
                                }
                                break;
                            }

                            match cur_job {
                                ControlJob::StreamChunk {
                                    utterance_id,
                                    chunk_seq: _,
                                    mut pcm_16k,
                                    is_final_segment,
                                    is_final_utterance,
                                    request_partial,
                                    stats,
                                } if utterance_id == utt_id => {
                                    if is_diag_enabled() {
                                        post_vad_diag.extend_from_slice(&pcm_16k);
                                    }
                                    busy_shared.store(true, Ordering::Release);
                                    let t0 = Instant::now();
                                    let push_res = stream.push(&pcm_16k);
                                    pcm_16k.fill(0.0);

                                    if let Err(msg) = push_res {
                                        busy_shared.store(false, Ordering::Release);
                                        stream.abort_and_drop();
                                        drop(stats);
                                        push_ev(TranscriptEvent::Error {
                                            utterance_id,
                                            message: msg,
                                        });
                                        break;
                                    }

                                    if is_final_segment {
                                        let fin_res = stream.finish_segment();
                                        let step_ms = t0.elapsed().as_millis() as u32;
                                        total_asr_ms = total_asr_ms.saturating_add(step_ms);
                                        busy_shared.store(false, Ordering::Release);
                                        last_activity = Instant::now();
                                        activity_shared.store(now_unix_ms(), Ordering::Release);

                                        if utterance_id != active_shared.load(Ordering::Acquire)
                                            || cancel_shared.load(Ordering::Acquire)
                                        {
                                            stream.abort_and_drop();
                                            drop(stats);
                                            break;
                                        }

                                        match fin_res {
                                            Ok(raw) => {
                                                let mode = active_mode();
                                                if is_final_utterance {
                                                    let clean_text = post_processor
                                                        .process_with_mode(&raw, mode);
                                                    finish_diag(
                                                        utterance_id,
                                                        &raw,
                                                        &clean_text,
                                                        total_asr_ms,
                                                        last_load_ms,
                                                        &model_label,
                                                        stats,
                                                        &mut post_vad_diag,
                                                    );
                                                    last_load_ms = 0;
                                                    stream.abort_and_drop();
                                                    push_ev(TranscriptEvent::Final {
                                                        utterance_id,
                                                        text: clean_text,
                                                        latency_ms: step_ms,
                                                        mode,
                                                    });
                                                    break;
                                                } else {
                                                    let partial = post_processor
                                                        .process_with_mode(&raw, mode);
                                                    if !partial.is_empty() {
                                                        push_ev(TranscriptEvent::Partial {
                                                            utterance_id,
                                                            text: partial,
                                                            mode,
                                                        });
                                                    }
                                                    drop(stats);
                                                }
                                            }
                                            Err(msg) => {
                                                stream.abort_and_drop();
                                                drop(stats);
                                                push_ev(TranscriptEvent::Error {
                                                    utterance_id,
                                                    message: msg,
                                                });
                                                break;
                                            }
                                        }
                                    } else {
                                        let step_ms = t0.elapsed().as_millis() as u32;
                                        total_asr_ms = total_asr_ms.saturating_add(step_ms);
                                        busy_shared.store(false, Ordering::Release);
                                        last_activity = Instant::now();
                                        activity_shared.store(now_unix_ms(), Ordering::Release);

                                        let has_more_queued = mb_worker
                                            .0
                                            .lock()
                                            .map(|g| !g.queue.is_empty())
                                            .unwrap_or(false);
                                        let is_finalizing =
                                            finalizing_shared.load(Ordering::Acquire) == utterance_id;
                                        let push_changed = push_res.unwrap_or(false);
                                        if (push_changed || request_partial)
                                            && !has_more_queued
                                            && !is_finalizing
                                        {
                                            let preview = stream.live_text();
                                            let mode = active_mode();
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
                                        drop(stats);
                                    }
                                }
                                ControlJob::EndOfUtterance {
                                    utterance_id,
                                    cancelled,
                                    stats,
                                } if utterance_id == utt_id => {
                                    if cancelled || cancel_shared.load(Ordering::Acquire) {
                                        stream.abort_and_drop();
                                        if stats.is_some() && !cancel_shared.load(Ordering::Acquire) {
                                            finish_diag(
                                                utterance_id,
                                                "",
                                                "",
                                                0,
                                                last_load_ms,
                                                &model_label,
                                                stats,
                                                &mut post_vad_diag,
                                            );
                                            last_load_ms = 0;
                                        }
                                        push_ev(TranscriptEvent::Final {
                                            utterance_id,
                                            text: String::new(),
                                            latency_ms: 0,
                                            mode: active_mode(),
                                        });
                                        break;
                                    }

                                    busy_shared.store(true, Ordering::Release);
                                    let t_rel = Instant::now();
                                    let fin_res = stream.finish_segment();
                                    let release_ms = t_rel.elapsed().as_millis() as u32;
                                    total_asr_ms = total_asr_ms.saturating_add(release_ms);
                                    busy_shared.store(false, Ordering::Release);
                                    last_activity = Instant::now();
                                    activity_shared.store(now_unix_ms(), Ordering::Release);
                                    stream.abort_and_drop();

                                    if utterance_id != active_shared.load(Ordering::Acquire)
                                        || cancel_shared.load(Ordering::Acquire)
                                    {
                                        drop(stats);
                                        break;
                                    }

                                    match fin_res {
                                        Ok(raw) => {
                                            let mode = active_mode();
                                            let clean_text =
                                                post_processor.process_with_mode(&raw, mode);
                                            finish_diag(
                                                utterance_id,
                                                &raw,
                                                &clean_text,
                                                total_asr_ms,
                                                last_load_ms,
                                                &model_label,
                                                stats,
                                                &mut post_vad_diag,
                                            );
                                            last_load_ms = 0;
                                            push_ev(TranscriptEvent::Final {
                                                utterance_id,
                                                text: clean_text,
                                                latency_ms: release_ms,
                                                mode,
                                            });
                                        }
                                        Err(msg) => {
                                            drop(stats);
                                            push_ev(TranscriptEvent::Error {
                                                utterance_id,
                                                message: msg,
                                            });
                                        }
                                    }
                                    break;
                                }
                                ControlJob::StreamChunk { .. }
                                | ControlJob::EndOfUtterance { .. } => {
                                    // Stale utterance job; ignore while current utterance is active.
                                }
                                other => {
                                    // Shutdown, Config, PrepareModel, WholeClip, or next utterance: drop session & return to outer loop.
                                    stream.abort_and_drop();
                                    push_front_job(other);
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        });

        Self {
            audio_tx,
            mailbox,
            events,
            active_utterance_id,
            finalizing_utterance_id,
            utterance_mode,
            utterance_toggle,
            cancel_utterance,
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
        self.begin_utterance_opts(DictationMode::Polished, false)
    }

    pub fn begin_utterance_with_mode(&self, mode: DictationMode) -> u64 {
        self.begin_utterance_opts(mode, false)
    }

    pub fn begin_utterance_opts(&self, mode: DictationMode, toggle_mode: bool) -> u64 {
        self.utterance_mode.store(
            match mode {
                DictationMode::Polished => 0,
                DictationMode::Raw => 1,
            },
            Ordering::Release,
        );
        self.utterance_toggle.store(toggle_mode, Ordering::Release);
        let next = self.active_utterance_id.fetch_add(1, Ordering::AcqRel) + 1;
        self.cancel_utterance.store(false, Ordering::Release);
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
        self.cancel_utterance.store(true, Ordering::Release);
        self.active_utterance_id.fetch_add(1, Ordering::AcqRel);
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
    for root in crate::config::candidate_roots() {
        let p = root.join("assets").join("jfk.wav");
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
    fn tinyasr_loads_from_bytes_and_transcribes_jfk() {
        let cfg = AppConfig::default_for_ram_mb(8192);
        let Some((_, tzf_path, _)) = find_tinyasr_pack_for(&cfg) else {
            panic!("No .tzf pack found in models/ for TinyASR test");
        };
        let vad_path = find_silero_vad_onnx_path().expect("silero_vad.onnx should exist");
        // Verify tinyasr::Models::load(Files { asr, vad }) loads cleanly with existing silero_vad.onnx
        let asr_bytes = std::fs::read(&tzf_path).expect("read tzf");
        let vad_bytes = std::fs::read(&vad_path).expect("read silero_vad.onnx");
        let models_from_bytes = tinyasr::Models::load(tinyasr::Files {
            asr: &asr_bytes,
            vad: &vad_bytes,
        })
        .expect("tinyasr::Models::load(Files { asr, vad }) should succeed");
        assert!(models_from_bytes.langs().contains(&"en"));
        drop(models_from_bytes);
        drop(asr_bytes);
        drop(vad_bytes);

        let wav = find_sample_wav().expect("jfk.wav sample should exist");
        let (pcm, _) = crate::diag::load_wav_any_to_16k_mono(&wav).expect("valid jfk.wav");

        let engine = TinyAsrEngine::load_default().expect("TinyAsrEngine should load");
        let t0 = Instant::now();
        let text = engine
            .transcribe(&pcm)
            .expect("TinyASR transcription should succeed");
        let elapsed_ms = t0.elapsed().as_millis();
        eprintln!(
            "TinyASR JFK ({elapsed_ms} ms, threads={}): {text}",
            engine.threads()
        );
        assert!(
            text.to_ascii_lowercase().contains("fellow americans"),
            "unexpected TinyASR transcript: {text}"
        );

        let sil = vec![0.0f32; 16_000 * 2];
        let sil_text = engine.transcribe(&sil).expect("silence ok");
        assert!(sil_text.trim().is_empty(), "silence should be empty: {sil_text}");
    }

    #[test]
    fn tinyasr_transcribes_short_phrase_without_empty_context_regression() {
        let cfg = AppConfig::default_for_ram_mb(8192);
        if find_tinyasr_pack_for(&cfg).is_none() || find_silero_vad_onnx_path().is_none() {
            return;
        }
        let wav = find_sample_wav().expect("jfk.wav sample should exist");
        let (pcm, _) = crate::diag::load_wav_any_to_16k_mono(&wav).expect("valid jfk.wav");
        // Slice first ~2.1s ("And so my fellow Americans") + trailing 240ms pad
        let mut short_clip = pcm[..pcm.len().min(16_000 * 21 / 10)].to_vec();
        short_clip.resize(short_clip.len() + 3840, 0.0);

        let engine = TinyAsrEngine::load_default().expect("TinyAsrEngine should load");
        let mut stream = engine.start_stream(false);
        for chunk in short_clip.chunks(640) {
            let _ = stream.push(chunk).expect("push ok");
        }
        let out = stream.finish_segment().expect("finish ok");
        eprintln!("TinyASR short phrase (stream): {out:?}");
        assert!(
            !out.trim().is_empty(),
            "short 1-3 word phrase must not return empty transcript"
        );
    }

    #[test]
    fn tinyasr_applies_vocab_context_phrases_cleanly() {
        let cfg = AppConfig::default_for_ram_mb(8192);
        if find_tinyasr_pack_for(&cfg).is_none() || find_silero_vad_onnx_path().is_none() {
            return;
        }
        let mut engine = TinyAsrEngine::load_default().expect("TinyAsrEngine should load");
        engine.set_vocab_phrases(vec![
            "TinyASR".to_string(),
            "Crabb".to_string(),
            "John F. Kennedy".to_string(),
        ]);

        let wav = find_sample_wav().expect("jfk.wav sample should exist");
        let (pcm, _) = crate::diag::load_wav_any_to_16k_mono(&wav).expect("valid jfk.wav");
        let mut stream = engine.start_stream(false);
        assert!(stream.push(&pcm).is_ok());
        assert!(stream.has_open_session(), "session should be active after push");
        let out = stream.finish_segment().expect("finish with context phrases ok");
        assert!(
            out.to_ascii_lowercase().contains("country"),
            "unexpected transcript with vocab context phrases: {out}"
        );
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
        let cfg = AppConfig::default_for_ram_mb(8192);
        if find_tinyasr_pack_for(&cfg).is_none() || find_silero_vad_onnx_path().is_none() {
            return;
        }
        let baseline = crate::win32::process_mem_stats();
        let worker = AsrWorker::spawn_with_unload_secs(0, 0, 1);
        assert!(!worker.is_model_loaded(), "TinyASR must stay unloaded at boot");

        let _ = worker.begin_utterance();
        let load_deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < load_deadline && !worker.is_model_loaded() {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(worker.is_model_loaded(), "begin_utterance should lazy-load TinyASR");
        let loaded_mem = crate::win32::process_mem_stats();

        let unload_deadline = Instant::now() + Duration::from_secs(6);
        while Instant::now() < unload_deadline && worker.is_model_loaded() {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(!worker.is_model_loaded(), "idle timeout should auto-unload TinyASR");
        let unloaded_mem = crate::win32::process_mem_stats();
        eprintln!(
            "Idle unload RAM check: baseline_ws={:.1}MB loaded_ws={:.1}MB unloaded_ws={:.1}MB",
            baseline.working_set_bytes as f64 / (1024.0 * 1024.0),
            loaded_mem.working_set_bytes as f64 / (1024.0 * 1024.0),
            unloaded_mem.working_set_bytes as f64 / (1024.0 * 1024.0),
        );
        assert!(
            unloaded_mem.working_set_bytes < loaded_mem.working_set_bytes,
            "unloaded working set should drop below loaded working set"
        );

        let _ = worker.begin_utterance();
        let reload_deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < reload_deadline && !worker.is_model_loaded() {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(worker.is_model_loaded(), "second begin_utterance should reload TinyASR");

        worker.unload_now();
        let manual_deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < manual_deadline && worker.is_model_loaded() {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(!worker.is_model_loaded(), "unload_now should immediately drop engine to None");
    }
}
