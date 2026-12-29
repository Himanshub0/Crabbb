#![allow(dead_code)]

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::asr::{merge_chunk_text, MoonshineEngine};
use crate::audio::{
    downsample_and_downmix_to_16k, process_pre_agc_batches, StreamingAgc, StreamingHpf,
};
use crate::cleanup::RulePostProcessor;
use crate::pipeline::{AsrEngine, PostProcessor, VadGate};
use crate::vad::{EnergyVadGate, SileroVadGate, SpeechSegmenter};
use crate::win32::{
    process_mem_stats, CliStdout, WAVEFORMATEXTENSIBLE_PACKED, WAVEFORMATEX_PACKED,
    KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE_TAG,
    WAVE_FORMAT_IEEE_FLOAT_TAG, WAVE_FORMAT_PCM_TAG,
};

use std::sync::atomic::{AtomicBool, Ordering};

static DIAG_RUNTIME_OVERRIDE: AtomicBool = AtomicBool::new(false);

pub fn set_diag_enabled(enabled: bool) {
    DIAG_RUNTIME_OVERRIDE.store(enabled, Ordering::Relaxed);
}

pub fn is_diag_enabled() -> bool {
    if DIAG_RUNTIME_OVERRIDE.load(Ordering::Relaxed) {
        return true;
    }
    std::env::var("CRABB_DIAG")
        .map(|v| {
            let t = v.trim();
            t == "1" || t.eq_ignore_ascii_case("true")
        })
        .unwrap_or(false)
}

pub fn diag_dir_path() -> Option<PathBuf> {
    let local_app = std::env::var("LOCALAPPDATA").ok()?;
    Some(Path::new(&local_app).join("Crabb").join("diag"))
}

pub fn clear_diag_dumps() -> Result<usize, String> {
    let Some(dir) = diag_dir_path() else {
        return Ok(0);
    };
    if !dir.is_dir() {
        return Ok(0);
    }
    let mut removed = 0usize;
    let entries = fs::read_dir(&dir).map_err(|e| format!("Failed reading diag dir: {e}"))?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() && fs::remove_file(&p).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

#[derive(Clone, Copy, Debug)]
pub struct AudioMetrics {
    pub rms_dbfs: f32,
    pub peak_dbfs: f32,
    pub clip_ratio: f32,
}

#[inline]
pub fn rms_to_dbfs(amp: f32) -> f32 {
    if !amp.is_finite() || amp <= 1e-6 {
        -120.0
    } else {
        (20.0 * amp.log10()).max(-120.0)
    }
}

pub fn compute_audio_metrics(samples: &[f32]) -> AudioMetrics {
    if samples.is_empty() {
        return AudioMetrics {
            rms_dbfs: -120.0,
            peak_dbfs: -120.0,
            clip_ratio: 0.0,
        };
    }
    let mut sum_sq = 0.0f64;
    let mut peak = 0.0f32;
    let mut clipped = 0usize;
    for &s in samples {
        let v = if s.is_finite() { s } else { 0.0 };
        let av = v.abs();
        sum_sq += (v as f64) * (v as f64);
        if av > peak {
            peak = av;
        }
        if av >= 0.999 {
            clipped += 1;
        }
    }
    let rms = (sum_sq / samples.len() as f64).sqrt() as f32;
    AudioMetrics {
        rms_dbfs: rms_to_dbfs(rms),
        peak_dbfs: rms_to_dbfs(peak),
        clip_ratio: clipped as f32 / samples.len() as f32,
    }
}

fn diag_dir() -> Option<PathBuf> {
    let local_app = std::env::var("LOCALAPPDATA").ok()?;
    let dir = Path::new(&local_app).join("Crabb").join("diag");
    fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn unix_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn json_escape(s: &str) -> String {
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

/// Logs one-time audio open / channel health metadata (stdout/stderr always; diag.jsonl only when CRABB_DIAG=1).
pub fn log_audio_event(msg: &str) {
    eprintln!("[crabb-audio] {msg}");
    if !is_diag_enabled() {
        return;
    }
    if let Some(dir) = diag_dir() {
        let log_path = dir.join("diag.jsonl");
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_path) {
            let ts = unix_ms();
            let esc = json_escape(msg);
            let _ = writeln!(f, "{{\"ts_ms\":{ts},\"event\":\"audio\",\"detail\":\"{esc}\"}}");
        }
    }
}

/// Writes a 16 kHz mono 16-bit PCM WAV file cleanly without external crates.
pub fn write_wav_16k_mono(path: &Path, samples: &[f32]) -> Result<(), String> {
    let data_bytes_len = (samples.len() * 2) as u32;
    let riff_size = 36u32.saturating_add(data_bytes_len);

    let mut buf = Vec::with_capacity(44 + data_bytes_len as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&riff_size.to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
    buf.extend_from_slice(&1u16.to_le_bytes()); // wFormatTag = PCM
    buf.extend_from_slice(&1u16.to_le_bytes()); // nChannels = 1
    buf.extend_from_slice(&16_000u32.to_le_bytes()); // nSamplesPerSec
    buf.extend_from_slice(&32_000u32.to_le_bytes()); // nAvgBytesPerSec
    buf.extend_from_slice(&2u16.to_le_bytes()); // nBlockAlign
    buf.extend_from_slice(&16u16.to_le_bytes()); // wBitsPerSample
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes_len.to_le_bytes());

    for &s in samples {
        let clamped = if s.is_finite() {
            s.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let v = (clamped * 32767.0).round() as i16;
        buf.extend_from_slice(&v.to_le_bytes());
    }

    fs::write(path, buf).map_err(|e| format!("Failed writing WAV {}: {e}", path.display()))
}

pub struct DiagUtteranceRecord<'a> {
    pub utterance_id: u64,
    pub rms_dbfs: f32,
    pub peak_dbfs: f32,
    pub clip_ratio: f32,
    pub noise_floor_dbfs: f32,
    pub vad_speech_ms: u32,
    pub cold_start_ms: u32,
    pub asr_ms: u32,
    pub engine: &'a str,
    pub model: &'a str,
    pub raw_text: &'a str,
    pub clean_text: &'a str,
    pub raw_16k: &'a [f32],
    pub post_vad_16k: &'a [f32],
}

pub fn dump_utterance_diag_to_dir(dir: &Path, rec: &DiagUtteranceRecord<'_>) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("Failed creating diag dir: {e}"))?;
    let ts = unix_ms();
    let base = format!("{ts}_{}", rec.utterance_id);
    if !rec.raw_16k.is_empty() {
        write_wav_16k_mono(&dir.join(format!("{base}_raw16k.wav")), rec.raw_16k)?;
    }
    if !rec.post_vad_16k.is_empty() {
        write_wav_16k_mono(&dir.join(format!("{base}_postvad.wav")), rec.post_vad_16k)?;
    }

    let line = format!(
        "{{\"ts_ms\":{},\"utterance_id\":{},\"rms_dbfs\":{:.2},\"peak_dbfs\":{:.2},\"clip_ratio\":{:.6},\"noise_floor_dbfs\":{:.2},\"vad_speech_ms\":{},\"cold_start_ms\":{},\"asr_ms\":{},\"engine\":\"{}\",\"model\":\"{}\",\"raw_text\":\"{}\",\"clean_text\":\"{}\"}}",
        ts,
        rec.utterance_id,
        rec.rms_dbfs,
        rec.peak_dbfs,
        rec.clip_ratio,
        rec.noise_floor_dbfs,
        rec.vad_speech_ms,
        rec.cold_start_ms,
        rec.asr_ms,
        json_escape(rec.engine),
        json_escape(rec.model),
        json_escape(rec.raw_text),
        json_escape(rec.clean_text),
    );
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("diag.jsonl"))
        .map_err(|e| format!("Failed opening diag.jsonl: {e}"))?;
    writeln!(f, "{line}").map_err(|e| format!("Failed writing diag.jsonl: {e}"))
}

/// Dumps `%LOCALAPPDATA%\Crabb\diag\<ts>_<id>_{raw16k,postvad}.wav` + `diag.jsonl` when CRABB_DIAG=1.
pub fn dump_utterance_diag(rec: &DiagUtteranceRecord<'_>) {
    if !is_diag_enabled() {
        return;
    }
    let Some(dir) = diag_dir() else {
        return;
    };
    let _ = dump_utterance_diag_to_dir(&dir, rec);
}

fn normalize_words(s: &str) -> Vec<String> {
    let mut words = Vec::new();
    for tok in s.split_whitespace() {
        let cleaned: String = tok
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '\'')
            .flat_map(|c| c.to_lowercase())
            .collect();
        let trimmed = cleaned.trim_matches('\'');
        if !trimmed.is_empty() {
            words.push(trimmed.to_string());
        }
    }
    words
}

/// Computes `(edit_distance, ref_word_count, wer_percent)` between normalized transcripts.
pub fn word_error_rate(reference: &str, hypothesis: &str) -> (usize, usize, f64) {
    let r = normalize_words(reference);
    let h = normalize_words(hypothesis);
    if r.is_empty() {
        let edits = h.len();
        return (edits, 0, if edits == 0 { 0.0 } else { 100.0 });
    }
    let cols = h.len() + 1;
    let mut prev: Vec<usize> = (0..cols).collect();
    let mut curr = vec![0usize; cols];
    for i in 1..=r.len() {
        curr[0] = i;
        for j in 1..=h.len() {
            let cost = if r[i - 1] == h[j - 1] { 0 } else { 1 };
            curr[j] = (prev[j] + 1)
                .min(curr[j - 1] + 1)
                .min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    let edits = prev[h.len()];
    let wer_pct = (edits as f64 / r.len() as f64) * 100.0;
    (edits, r.len(), wer_pct)
}

#[derive(Clone, Copy)]
enum WavSampleKind {
    Pcm16,
    Pcm24,
    Pcm32,
    Float32,
}

/// Loads any standard WAV (PCM 16/24/32 or IEEE float32, any rate/channels) and returns 16 kHz mono f32 + duration_ms.
pub fn load_wav_any_to_16k_mono(path: &Path) -> Result<(Vec<f32>, f32), String> {
    let bytes = fs::read(path).map_err(|e| format!("Failed reading {}: {e}", path.display()))?;
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(format!("Unsupported WAV header in {}", path.display()));
    }

    let mut fmt_sample_rate = 0u32;
    let mut fmt_channels = 0usize;
    let mut fmt_block_align = 0usize;
    let mut fmt_kind: Option<WavSampleKind> = None;
    let mut data_slice: Option<&[u8]> = None;

    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        pos += 8;
        let end = pos.saturating_add(size).min(bytes.len());
        if id == b"fmt " && end - pos >= 16 {
            let chunk = &bytes[pos..end];
            let wfx = unsafe {
                std::ptr::read_unaligned(chunk.as_ptr() as *const WAVEFORMATEX_PACKED)
            };
            fmt_sample_rate = wfx.nSamplesPerSec;
            fmt_channels = wfx.nChannels as usize;
            fmt_block_align = wfx.nBlockAlign as usize;
            let bits = wfx.wBitsPerSample;
            let tag = wfx.wFormatTag;

            fmt_kind = if tag == WAVE_FORMAT_IEEE_FLOAT_TAG && bits == 32 {
                Some(WavSampleKind::Float32)
            } else if tag == WAVE_FORMAT_PCM_TAG {
                match bits {
                    16 => Some(WavSampleKind::Pcm16),
                    24 => Some(WavSampleKind::Pcm24),
                    32 => Some(WavSampleKind::Pcm32),
                    _ => None,
                }
            } else if tag == WAVE_FORMAT_EXTENSIBLE_TAG && chunk.len() >= 40 {
                let wfxe = unsafe {
                    std::ptr::read_unaligned(chunk.as_ptr() as *const WAVEFORMATEXTENSIBLE_PACKED)
                };
                let sub = wfxe.SubFormat;
                if sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT && bits == 32 {
                    Some(WavSampleKind::Float32)
                } else if sub == KSDATAFORMAT_SUBTYPE_PCM {
                    match bits {
                        16 => Some(WavSampleKind::Pcm16),
                        24 => Some(WavSampleKind::Pcm24),
                        32 => Some(WavSampleKind::Pcm32),
                        _ => None,
                    }
                } else {
                    None
                }
            } else {
                None
            };
        } else if id == b"data" {
            data_slice = Some(&bytes[pos..end]);
        }
        pos = pos.saturating_add(size + (size & 1));
    }

    let kind = fmt_kind.ok_or_else(|| format!("Unsupported WAV format in {}", path.display()))?;
    let data = data_slice.ok_or_else(|| format!("No data chunk in {}", path.display()))?;
    if fmt_sample_rate == 0 || fmt_channels == 0 || fmt_block_align == 0 {
        return Err(format!("Invalid WAV geometry in {}", path.display()));
    }

    let bps = match kind {
        WavSampleKind::Pcm16 => 2usize,
        WavSampleKind::Pcm24 => 3usize,
        WavSampleKind::Pcm32 | WavSampleKind::Float32 => 4usize,
    };
    let n_frames = data.len() / fmt_block_align;
    let mut chans: Vec<Vec<f32>> = (0..fmt_channels)
        .map(|_| Vec::with_capacity(n_frames))
        .collect();

    for f in 0..n_frames {
        let base = f * fmt_block_align;
        for ch in 0..fmt_channels {
            let off = base + ch * bps;
            if off + bps > data.len() {
                break;
            }
            let s = match kind {
                WavSampleKind::Pcm16 => {
                    i16::from_le_bytes([data[off], data[off + 1]]) as f32 / 32768.0
                }
                WavSampleKind::Pcm24 => {
                    let raw =
                        ((data[off] as i32) << 8 | (data[off + 1] as i32) << 16 | (data[off + 2] as i32) << 24)
                            >> 8;
                    raw as f32 / 8_388_608.0
                }
                WavSampleKind::Pcm32 => {
                    i32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
                        as f32
                        / 2_147_483_648.0
                }
                WavSampleKind::Float32 => {
                    let v = f32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]]);
                    if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 }
                }
            };
            chans[ch].push(s);
        }
    }

    let mono_16k = if fmt_sample_rate == 16_000 && fmt_channels == 1 {
        chans.into_iter().next().unwrap_or_default()
    } else {
        downsample_and_downmix_to_16k(&chans, fmt_sample_rate)
    };
    let duration_ms = mono_16k.len() as f32 * 1000.0 / 16_000.0;
    Ok((mono_16k, duration_ms))
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

/// Runs `crabb.exe --bench <folder>` through exact Audio -> VAD -> ASR -> Cleanup pipeline.
pub fn run_bench(folder: &Path) -> i32 {
    let out = CliStdout::open();

    if !folder.is_dir() {
        out.write_line(&format!("ERROR: bench folder does not exist: {}", folder.display()));
        return 1;
    }

    let mut wav_files: Vec<PathBuf> = match fs::read_dir(folder) {
        Ok(rd) => rd
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|s| s.to_str())
                        .map(|s| s.eq_ignore_ascii_case("wav"))
                        .unwrap_or(false)
            })
            .collect(),
        Err(e) => {
            out.write_line(&format!("ERROR: failed reading bench dir: {e}"));
            return 1;
        }
    };
    wav_files.sort();
    if wav_files.is_empty() {
        out.write_line(&format!("ERROR: no .wav files found in {}", folder.display()));
        return 1;
    }

    let mem_start = process_mem_stats();

    let mut vad_gate: Box<dyn VadGate> = match SileroVadGate::load_default() {
        Ok(g) => Box::new(g),
        Err(e) => {
            out.write_line(&format!("WARN: Silero VAD ONNX load failed ({e}), using EnergyVadGate"));
            Box::new(EnergyVadGate::new())
        }
    };
    let mem_vad = process_mem_stats();

    let t_load = Instant::now();
    let mut engine = match MoonshineEngine::load_default() {
        Ok(e) => e,
        Err(e) => {
            out.write_line(&format!("ERROR: failed loading Moonshine v2 Small: {e}"));
            return 1;
        }
    };
    let cold_load_ms = t_load.elapsed().as_secs_f64() * 1000.0;

    let post_processor = RulePostProcessor::from_default_config();

    out.write_line(&format!(
        "Crabb Bench | engine={} | cold_load={:.1}ms | clips={}",
        engine.name(),
        cold_load_ms,
        wav_files.len()
    ));
    out.write_line("--------------------------------------------------------------------------------");

    let mut total_edits = 0usize;
    let mut total_ref_words = 0usize;
    let mut total_audio_ms = 0.0f64;
    let mut total_asr_ms = 0.0f64;
    let mut release_latencies_ms: Vec<f64> = Vec::with_capacity(wav_files.len());
    let mut total_latencies_ms: Vec<f64> = Vec::with_capacity(wav_files.len());
    let mut wer_clips = 0usize;

    let mut hpf = StreamingHpf::new();
    let mut agc = StreamingAgc::new();
    let mut segmenter = SpeechSegmenter::new(false);
    let mut accum = Vec::with_capacity(32_000);
    let mut probs = Vec::with_capacity(16);

    for wav_path in &wav_files {
        let name = wav_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("clip.wav");
        let (mut pcm, audio_ms) = match load_wav_any_to_16k_mono(wav_path) {
            Ok(v) => v,
            Err(e) => {
                out.write_line(&format!("[SKIP] {name}: {e}"));
                continue;
            }
        };

        hpf.reset();
        agc.reset();
        vad_gate.reset();
        segmenter.reset();
        engine.reset();
        accum.clear();

        let mut merged_raw = String::new();
        let mut err_msg: Option<String> = None;
        let mut stream_compute_ms = 0.0f64;
        let mut has_uncommitted = false;

        // Stream in 80 ms slices just like live WASAPI->Resampler delivery (frontend + encoder while speaking)
        for slice in pcm.chunks_mut(1280) {
            hpf.filter_in_place(slice);
            accum.extend_from_slice(slice);
            process_pre_agc_batches(
                &mut accum,
                &mut agc,
                vad_gate.as_mut(),
                &mut segmenter,
                &mut probs,
                false,
                |emit| {
                    if err_msg.is_some() {
                        return;
                    }
                    let tc = Instant::now();
                    match engine.feed_streaming_chunk(&emit.pcm_16k, emit.is_final_segment) {
                        Ok(()) => {
                            if emit.is_final_segment {
                                match engine.decode_current(false, None, 0) {
                                    Ok(raw) => {
                                        merged_raw = merge_chunk_text(&merged_raw, &raw);
                                        engine.reset();
                                        has_uncommitted = false;
                                    }
                                    Err(e) => err_msg = Some(e),
                                }
                            } else {
                                has_uncommitted = true;
                            }
                        }
                        Err(e) => err_msg = Some(e),
                    }
                    stream_compute_ms += tc.elapsed().as_secs_f64() * 1000.0;
                },
            );
        }

        // Key-up simulation: flush final tail + decode uncommitted memory
        let t_rel = Instant::now();
        process_pre_agc_batches(
            &mut accum,
            &mut agc,
            vad_gate.as_mut(),
            &mut segmenter,
            &mut probs,
            true,
            |emit| {
                if err_msg.is_some() {
                    return;
                }
                match engine.feed_streaming_chunk(&emit.pcm_16k, emit.is_final_segment) {
                    Ok(()) => {
                        if emit.is_final_segment {
                            match engine.decode_current(false, None, 0) {
                                Ok(raw) => {
                                    merged_raw = merge_chunk_text(&merged_raw, &raw);
                                    engine.reset();
                                    has_uncommitted = false;
                                }
                                Err(e) => err_msg = Some(e),
                            }
                        } else {
                            has_uncommitted = true;
                        }
                    }
                    Err(e) => err_msg = Some(e),
                }
            },
        );
        if err_msg.is_none() {
            if let Some(tail) = segmenter.finish(true) {
                match engine.feed_streaming_chunk(&tail.pcm_16k, true) {
                    Ok(()) => match engine.decode_current(false, None, 0) {
                        Ok(raw) => {
                            merged_raw = merge_chunk_text(&merged_raw, &raw);
                            engine.reset();
                        }
                        Err(e) => err_msg = Some(e),
                    },
                    Err(e) => err_msg = Some(e),
                }
            } else if has_uncommitted {
                match engine.feed_streaming_chunk(&[], true) {
                    Ok(()) => match engine.decode_current(false, None, 0) {
                        Ok(raw) => {
                            merged_raw = merge_chunk_text(&merged_raw, &raw);
                            engine.reset();
                        }
                        Err(e) => err_msg = Some(e),
                    },
                    Err(e) => err_msg = Some(e),
                }
            }
        }
        let release_ms = t_rel.elapsed().as_secs_f64() * 1000.0;
        let total_clip_ms = stream_compute_ms + release_ms;
        let clean = post_processor.process(&merged_raw);

        total_audio_ms += audio_ms as f64;
        total_asr_ms += total_clip_ms;
        release_latencies_ms.push(release_ms);
        total_latencies_ms.push(total_clip_ms);

        let truth_path = wav_path.with_extension("txt");
        if truth_path.is_file() {
            match fs::read_to_string(&truth_path) {
                Ok(truth) => {
                    let (edits, rw, wer) = word_error_rate(&truth, &clean);
                    total_edits += edits;
                    total_ref_words += rw;
                    wer_clips += 1;
                    out.write_line(&format!(
                        "{name} | audio={:.0}ms rel={:.0}ms tot={:.0}ms wer={:.2}% ({edits}/{rw}) | hyp=\"{}\"",
                        audio_ms, release_ms, total_clip_ms, wer, clean
                    ));
                }
                Err(e) => {
                    out.write_line(&format!(
                        "{name} | audio={:.0}ms rel={:.0}ms tot={:.0}ms | truth_err={e} | hyp=\"{}\"",
                        audio_ms, release_ms, total_clip_ms, clean
                    ));
                }
            }
        } else if let Some(err) = err_msg {
            out.write_line(&format!(
                "{name} | audio={:.0}ms rel={:.0}ms tot={:.0}ms | ERR={err}",
                audio_ms, release_ms, total_clip_ms
            ));
        } else {
            out.write_line(&format!(
                "{name} | audio={:.0}ms rel={:.0}ms tot={:.0}ms | (no .txt truth) | hyp=\"{}\"",
                audio_ms, release_ms, total_clip_ms, clean
            ));
        }
    }

    release_latencies_ms.sort_by(|a, b| a.total_cmp(b));
    total_latencies_ms.sort_by(|a, b| a.total_cmp(b));
    let rel_median = percentile(&release_latencies_ms, 0.50);
    let rel_p95 = percentile(&release_latencies_ms, 0.95);
    let tot_median = percentile(&total_latencies_ms, 0.50);
    let tot_p95 = percentile(&total_latencies_ms, 0.95);
    let rtf = if total_audio_ms > 0.0 {
        total_asr_ms / total_audio_ms
    } else {
        0.0
    };
    let overall_wer = if total_ref_words > 0 {
        (total_edits as f64 / total_ref_words as f64) * 100.0
    } else {
        0.0
    };
    let mem_end = process_mem_stats();
    let to_mb = |b: u64| b as f64 / (1024.0 * 1024.0);

    out.write_line("--------------------------------------------------------------------------------");
    if wer_clips > 0 {
        out.write_line(&format!(
            "SUMMARY | clips={} ({} w/ truth) | WER={:.2}% ({}/{}) | rel_med={:.1}ms rel_p95={:.1}ms | tot_med={:.1}ms tot_p95={:.1}ms | RTF={:.3} | cold_load={:.1}ms | start_ws={:.1}MB start_commit={:.1}MB | vad_ws={:.1}MB vad_commit={:.1}MB | peak_ws={:.1}MB peak_commit={:.1}MB",
            release_latencies_ms.len(),
            wer_clips,
            overall_wer,
            total_edits,
            total_ref_words,
            rel_median,
            rel_p95,
            tot_median,
            tot_p95,
            rtf,
            cold_load_ms,
            to_mb(mem_start.working_set_bytes),
            to_mb(mem_start.commit_bytes),
            to_mb(mem_vad.working_set_bytes),
            to_mb(mem_vad.commit_bytes),
            to_mb(mem_end.peak_working_set_bytes),
            to_mb(mem_end.peak_commit_bytes),
        ));
    } else {
        out.write_line(&format!(
            "SUMMARY | clips={} (no ground-truth .txt pairs) | rel_med={:.1}ms rel_p95={:.1}ms | tot_med={:.1}ms tot_p95={:.1}ms | RTF={:.3} | cold_load={:.1}ms | peak_ws={:.1}MB peak_commit={:.1}MB",
            release_latencies_ms.len(),
            rel_median,
            rel_p95,
            tot_median,
            tot_p95,
            rtf,
            cold_load_ms,
            to_mb(mem_end.peak_working_set_bytes),
            to_mb(mem_end.peak_commit_bytes),
        ));
    }

    if let Some(unload_secs) = std::env::var("CRABB_BENCH_UNLOAD")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
    {
        drop(engine);
        std::thread::sleep(std::time::Duration::from_secs(unload_secs));
        let mem_unloaded = process_mem_stats();
        let t_reload = Instant::now();
        match MoonshineEngine::load_default() {
            Ok(reloaded) => {
                let reload_ms = t_reload.elapsed().as_secs_f64() * 1000.0;
                let mem_reloaded = process_mem_stats();
                out.write_line(&format!(
                    "UNLOAD ({unload_secs}s) | post_unload_ws={:.1}MB post_unload_commit={:.1}MB | warm_reload={:.1}ms | reload_ws={:.1}MB reload_commit={:.1}MB",
                    to_mb(mem_unloaded.working_set_bytes),
                    to_mb(mem_unloaded.commit_bytes),
                    reload_ms,
                    to_mb(mem_reloaded.working_set_bytes),
                    to_mb(mem_reloaded.commit_bytes),
                ));
                drop(reloaded);
            }
            Err(e) => {
                out.write_line(&format!("RELOAD ERROR: {e}"));
            }
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_writer_and_loader_round_trip_16k_mono() {
        let dir = std::env::temp_dir();
        let path = dir.join("crabb_test_diag_roundtrip.wav");
        let src: Vec<f32> = (0..1600)
            .map(|i| 0.25 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 16_000.0).sin())
            .collect();
        write_wav_16k_mono(&path, &src).expect("WAV write succeeds");
        let (loaded, dur_ms) = load_wav_any_to_16k_mono(&path).expect("WAV read succeeds");
        let _ = fs::remove_file(&path);

        assert_eq!(loaded.len(), src.len());
        assert!((dur_ms - 100.0).abs() < 0.1);
        for (a, b) in src.iter().zip(loaded.iter()) {
            assert!((a - b).abs() < 1e-4, "sample mismatch: {a} vs {b}");
        }
    }

    #[test]
    fn audio_metrics_and_wer_work_accurately() {
        let sig = vec![0.5f32; 1600];
        let m = compute_audio_metrics(&sig);
        assert!((m.rms_dbfs - (-6.02)).abs() < 0.1, "rms_dbfs={}", m.rms_dbfs);
        assert!((m.peak_dbfs - (-6.02)).abs() < 0.1);
        assert_eq!(m.clip_ratio, 0.0);

        let (edits, rw, wer) = word_error_rate(
            "Ask not what your country can do for you.",
            "ask not what our country can do for you!",
        );
        assert_eq!(rw, 9);
        assert_eq!(edits, 1);
        assert!((wer - (100.0 / 9.0)).abs() < 0.05);
    }

    #[test]
    fn diag_dump_writes_wav_pair_and_all_jsonl_fields() {
        let dir = std::env::temp_dir().join("crabb_test_diag_dump_dir");
        let _ = fs::remove_dir_all(&dir);
        let raw = vec![0.1f32; 800];
        let post = vec![0.2f32; 1600];
        let rec = DiagUtteranceRecord {
            utterance_id: 77,
            rms_dbfs: -20.0,
            peak_dbfs: -13.98,
            clip_ratio: 0.0,
            noise_floor_dbfs: -45.5,
            vad_speech_ms: 640,
            cold_start_ms: 12,
            asr_ms: 215,
            engine: "moonshine-v2-small-int8",
            model: "moonshine-v2-small",
            raw_text: " um hello \"world\" ",
            clean_text: "Hello \"world\".",
            raw_16k: &raw,
            post_vad_16k: &post,
        };
        dump_utterance_diag_to_dir(&dir, &rec).expect("diag dump succeeds");

        let jsonl = fs::read_to_string(dir.join("diag.jsonl")).expect("diag.jsonl should exist");
        for field in [
            "\"rms_dbfs\"",
            "\"peak_dbfs\"",
            "\"clip_ratio\"",
            "\"noise_floor_dbfs\"",
            "\"vad_speech_ms\"",
            "\"cold_start_ms\"",
            "\"asr_ms\"",
            "\"engine\":\"moonshine-v2-small-int8\"",
            "\"model\":\"moonshine-v2-small\"",
            "\"raw_text\"",
            "\"clean_text\"",
        ] {
            assert!(jsonl.contains(field), "missing field {field} in {jsonl}");
        }

        let files: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok().and_then(|x| x.file_name().into_string().ok()))
            .collect();
        assert!(files.iter().any(|f| f.ends_with("_77_raw16k.wav")));
        assert!(files.iter().any(|f| f.ends_with("_77_postvad.wav")));
        let _ = fs::remove_dir_all(&dir);
    }
}
