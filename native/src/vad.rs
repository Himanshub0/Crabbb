#![allow(dead_code)]

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

use crate::ort::{cstr_lit, find_model_asset, shared_ort_runtime, OrtRuntime, OrtSession, OrtValueGuard};
use crate::pipeline::VadGate;

pub const VAD_FRAME_SAMPLES: usize = 512; // 32ms @ 16kHz
pub const VAD_BATCH_FRAMES: usize = 3; // 96ms = 1536 samples batched energy pre-check
pub const PRE_ROLL_FRAMES: usize = 10; // 320ms pre-roll before speech onset
pub const MOONSHINE_CHUNK_SAMPLES: usize = 640; // 40ms @ 16kHz (required frontend chunk alignment)
const PAUSE_SILENCE_HOLD_FRAMES: usize = 50; // 1.60s pause in Hold-to-Talk keeps mid-sentence clauses intact
const PAUSE_SILENCE_TOGGLE_FRAMES: usize = 34; // 1.08s pause in Hands-Free Toggle commits segments cleanly
const TRAILING_KEEP_FRAMES: usize = 6; // keep ~192ms tail on pause split
const OVERLAP_FRAMES: usize = 5; // 160ms overlap across forced max-chunk splits
const MAX_CHUNK_FRAMES: usize = 2000; // 64s max continuous speech segment (< 82s Moonshine 4096 pos limit)
const MIN_VOICED_FRAMES: usize = 5; // 160ms minimum voiced speech to reject accidental taps
const HOLD_PARTIAL_MIN_VOICED_FRAMES: usize = 47; // >= 1.504s voiced speech before HUD partials in Hold-to-Talk
const PARTIAL_CADENCE_SAMPLES: usize = 16_000 * 420 / 1000; // ~420ms between live partial decodes
const SILENCE_BOUNDARY_PAD: usize = 3840; // 240ms = 6 * 640 clean boundary padding

const SILERO_CONTEXT_SAMPLES: usize = 64;
const SILERO_STATE_LEN: usize = 2 * 1 * 128;

pub fn find_silero_vad_onnx_path() -> Option<PathBuf> {
    find_model_asset("silero_vad.onnx")
}

/// Persistent Silero VAD ONNX gate running single-threaded on `onnxruntime.dll`.
pub struct SileroVadGate {
    rt: Arc<OrtRuntime>,
    session: OrtSession,
    state: Vec<f32>,
    next_state: Vec<f32>,
    context: [f32; SILERO_CONTEXT_SAMPLES],
    input_buf: Vec<f32>,
}

impl SileroVadGate {
    pub fn load_default() -> Result<Self, String> {
        let model_path = find_silero_vad_onnx_path()
            .ok_or_else(|| "silero_vad.onnx not found".to_string())?;
        let rt = shared_ort_runtime()?;
        // 1 intra-op thread + CPU memory arena/pattern disabled (< 5 MB total footprint)
        let session = rt.create_session(&model_path, 1)?;
        Ok(Self {
            rt,
            session,
            state: vec![0.0f32; SILERO_STATE_LEN],
            next_state: vec![0.0f32; SILERO_STATE_LEN],
            context: [0.0f32; SILERO_CONTEXT_SAMPLES],
            input_buf: vec![0.0f32; SILERO_CONTEXT_SAMPLES + VAD_FRAME_SAMPLES],
        })
    }
}

impl VadGate for SileroVadGate {
    fn score_frame(&mut self, frame_16k: &[f32]) -> f32 {
        if frame_16k.is_empty() {
            return 0.0;
        }
        self.input_buf[..SILERO_CONTEXT_SAMPLES].copy_from_slice(&self.context);
        let tail = &mut self.input_buf[SILERO_CONTEXT_SAMPLES..];
        let copy_n = frame_16k.len().min(VAD_FRAME_SAMPLES);
        tail[..copy_n].copy_from_slice(&frame_16k[..copy_n]);
        if copy_n < VAD_FRAME_SAMPLES {
            tail[copy_n..].fill(0.0);
        }

        let in_dims = [1i64, (SILERO_CONTEXT_SAMPLES + VAD_FRAME_SAMPLES) as i64];
        let state_dims = [2i64, 1i64, 128i64];
        let sr_data = [16_000i64];

        let Ok(v_in) = OrtValueGuard::from_f32_slice(&self.rt, &in_dims, &self.input_buf) else {
            return 0.0;
        };
        let Ok(v_state) = OrtValueGuard::from_f32_slice(&self.rt, &state_dims, &self.state) else {
            return 0.0;
        };
        let Ok(v_sr) = OrtValueGuard::from_i64_slice(&self.rt, &[], &sr_data) else {
            return 0.0;
        };

        let in_names = [cstr_lit(b"input\0"), cstr_lit(b"state\0"), cstr_lit(b"sr\0")];
        let out_names = [cstr_lit(b"output\0"), cstr_lit(b"stateN\0")];
        let Ok(outputs) = self
            .session
            .run(&in_names, &[&v_in, &v_state, &v_sr], &out_names)
        else {
            return 0.0;
        };

        let prob = outputs[0]
            .as_f32_slice()
            .ok()
            .and_then(|s| s.first().copied())
            .filter(|p| p.is_finite())
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);

        if let Ok(st_out) = outputs[1].as_f32_slice() {
            if st_out.len() == SILERO_STATE_LEN {
                self.next_state.copy_from_slice(st_out);
                std::mem::swap(&mut self.state, &mut self.next_state);
            }
        }
        self.context
            .copy_from_slice(&self.input_buf[VAD_FRAME_SAMPLES..]);
        prob
    }

    fn reset(&mut self) {
        self.state.fill(0.0);
        self.context.fill(0.0);
    }
}

/// Adaptive RMS fallback when `silero_vad.onnx` isn't available.
pub struct EnergyVadGate {
    noise_floor: f32,
}

impl EnergyVadGate {
    pub fn new() -> Self {
        Self { noise_floor: 0.003 }
    }
}

impl VadGate for EnergyVadGate {
    fn score_frame(&mut self, frame_16k: &[f32]) -> f32 {
        if frame_16k.is_empty() {
            return 0.0;
        }
        let sum_sq: f64 = frame_16k.iter().map(|&v| (v as f64) * (v as f64)).sum();
        let rms = (sum_sq / frame_16k.len() as f64).sqrt() as f32;
        if rms < self.noise_floor * 1.8 {
            self.noise_floor = (self.noise_floor * 0.92 + rms * 0.08).clamp(0.0015, 0.025);
        }
        let ratio = rms / self.noise_floor.max(0.002);
        ((ratio - 1.4) / 2.2).clamp(0.0, 1.0)
    }

    fn reset(&mut self) {
        self.noise_floor = 0.003;
    }
}

#[derive(Clone)]
pub struct StreamEmit {
    pub chunk_seq: u32,
    pub pcm_16k: Vec<f32>,
    pub is_final_segment: bool,
    pub request_partial: bool,
}

#[inline]
fn soft_limit_sample(s: f32) -> f32 {
    let av = s.abs();
    if av > 0.85 {
        s.signum() * (0.85 + 0.14 * ((av - 0.85) / 0.14).tanh())
    } else {
        s
    }
}

fn pad_to_640_multiple(buf: &mut Vec<f32>) {
    let rem = buf.len() % MOONSHINE_CHUNK_SAMPLES;
    if rem != 0 {
        buf.resize(buf.len() + (MOONSHINE_CHUNK_SAMPLES - rem), 0.0);
    }
}

/// Streaming VAD segmenter yielding 640-sample (40ms) aligned chunks incrementally for Moonshine v2.
pub struct SpeechSegmenter {
    toggle_mode: bool,
    pause_silence_frames: usize,
    pre_roll: VecDeque<[f32; VAD_FRAME_SAMPLES]>,
    overlap_tail: VecDeque<[f32; VAD_FRAME_SAMPLES]>,
    active_pcm: Vec<f32>,
    streamed_samples: usize,
    leading_pad_emitted: bool,
    in_speech: bool,
    onset_streak: usize,
    silence_streak: usize,
    voiced_frames_in_chunk: usize,
    voiced_frames_total: usize,
    last_partial_len: usize,
    chunk_seq: u32,
    committed_any_segment: bool,
}

impl SpeechSegmenter {
    pub fn new(toggle_mode: bool) -> Self {
        let default_ms = if toggle_mode { 1080 } else { 1600 };
        Self::with_pause_ms(toggle_mode, default_ms)
    }

    pub fn with_pause_ms(toggle_mode: bool, pause_ms: u32) -> Self {
        let frames = ((pause_ms.clamp(200, 10_000) as usize) / 32).max(6);
        Self {
            toggle_mode,
            pause_silence_frames: frames,
            pre_roll: VecDeque::with_capacity(PRE_ROLL_FRAMES + 1),
            overlap_tail: VecDeque::with_capacity(OVERLAP_FRAMES + 1),
            active_pcm: Vec::with_capacity(16_000 * 6),
            streamed_samples: 0,
            leading_pad_emitted: false,
            in_speech: false,
            onset_streak: 0,
            silence_streak: 0,
            voiced_frames_in_chunk: 0,
            voiced_frames_total: 0,
            last_partial_len: 0,
            chunk_seq: 0,
            committed_any_segment: false,
        }
    }

    pub fn reset(&mut self) {
        self.pre_roll.clear();
        self.overlap_tail.clear();
        self.active_pcm.fill(0.0);
        self.active_pcm.clear();
        self.streamed_samples = 0;
        self.leading_pad_emitted = false;
        self.in_speech = false;
        self.onset_streak = 0;
        self.silence_streak = 0;
        self.voiced_frames_in_chunk = 0;
        self.voiced_frames_total = 0;
        self.last_partial_len = 0;
        self.chunk_seq = 0;
        self.committed_any_segment = false;
    }

    pub fn seed_pre_roll(&mut self, frames: &VecDeque<[f32; VAD_FRAME_SAMPLES]>) {
        self.pre_roll.clear();
        for frame in frames {
            if self.pre_roll.len() == PRE_ROLL_FRAMES {
                self.pre_roll.pop_front();
            }
            self.pre_roll.push_back(*frame);
        }
    }

    pub fn is_in_speech(&self) -> bool {
        self.in_speech
    }

    pub fn voiced_speech_ms(&self) -> u32 {
        (self.voiced_frames_total * 32) as u32
    }

    pub fn has_minimum_speech(&self) -> bool {
        self.voiced_frames_total >= MIN_VOICED_FRAMES || self.committed_any_segment
    }

    fn take_incremental_stream(&mut self) -> Option<StreamEmit> {
        if !self.in_speech || self.voiced_frames_in_chunk < MIN_VOICED_FRAMES {
            return None;
        }
        // Hold back silent frames beyond trailing keep window until silence resolves
        let withheld = self
            .silence_streak
            .saturating_sub(TRAILING_KEEP_FRAMES)
            * VAD_FRAME_SAMPLES;
        let streamable_end = self.active_pcm.len().saturating_sub(withheld);
        let avail = streamable_end.saturating_sub(self.streamed_samples);
        let aligned = (avail / MOONSHINE_CHUNK_SAMPLES) * MOONSHINE_CHUNK_SAMPLES;
        if aligned < MOONSHINE_CHUNK_SAMPLES {
            return None;
        }

        let slice = &self.active_pcm[self.streamed_samples..self.streamed_samples + aligned];
        self.streamed_samples += aligned;

        let mut out = if !self.leading_pad_emitted {
            self.leading_pad_emitted = true;
            let mut v = Vec::with_capacity(SILENCE_BOUNDARY_PAD + slice.len());
            v.resize(SILENCE_BOUNDARY_PAD, 0.0);
            v
        } else {
            Vec::with_capacity(slice.len())
        };
        for &s in slice {
            out.push(soft_limit_sample(s));
        }

        let min_voiced_for_partial = if self.toggle_mode {
            12
        } else {
            HOLD_PARTIAL_MIN_VOICED_FRAMES
        };
        let want_partial = self.voiced_frames_total >= min_voiced_for_partial
            && self.streamed_samples.saturating_sub(self.last_partial_len)
                >= PARTIAL_CADENCE_SAMPLES;
        if want_partial {
            self.last_partial_len = self.streamed_samples;
        }

        Some(StreamEmit {
            chunk_seq: self.chunk_seq,
            pcm_16k: out,
            is_final_segment: false,
            request_partial: want_partial,
        })
    }

    /// Consumes a 512-sample (32ms) frame, streaming 640-sample incremental deltas while speaking
    /// and committing pause/max-length final segments cleanly.
    pub fn push_frame(
        &mut self,
        frame: &[f32; VAD_FRAME_SAMPLES],
        prob: f32,
    ) -> Option<StreamEmit> {
        if !self.in_speech {
            if self.pre_roll.len() == PRE_ROLL_FRAMES {
                self.pre_roll.pop_front();
            }
            self.pre_roll.push_back(*frame);

            if prob >= 0.42 {
                self.onset_streak += 1;
            } else {
                self.onset_streak = 0;
            }

            if prob >= 0.60 || self.onset_streak >= 2 {
                self.in_speech = true;
                self.silence_streak = 0;
                self.voiced_frames_in_chunk = 1;
                self.voiced_frames_total += 1;
                self.last_partial_len = 0;
                self.streamed_samples = 0;
                self.leading_pad_emitted = false;
                self.overlap_tail.clear();

                for pre in self.pre_roll.drain(..) {
                    self.active_pcm.extend_from_slice(&pre);
                }
            }
            return None;
        }

        self.active_pcm.extend_from_slice(frame);
        if self.overlap_tail.len() == OVERLAP_FRAMES {
            self.overlap_tail.pop_front();
        }
        self.overlap_tail.push_back(*frame);

        if prob >= 0.30 {
            self.silence_streak = 0;
            self.voiced_frames_in_chunk += 1;
            self.voiced_frames_total += 1;
        } else {
            self.silence_streak += 1;
        }

        // 1) Natural pause boundary -> flush unstreamed remainder + 240 ms pad aligned to 640
        if self.silence_streak >= self.pause_silence_frames {
            let excess_silence = self.silence_streak.saturating_sub(TRAILING_KEEP_FRAMES);
            let keep_len = self
                .active_pcm
                .len()
                .saturating_sub(excess_silence * VAD_FRAME_SAMPLES);
            self.active_pcm.truncate(keep_len);

            let out = if self.voiced_frames_in_chunk >= MIN_VOICED_FRAMES
                && !self.active_pcm.is_empty()
            {
                let start = self.streamed_samples.min(self.active_pcm.len());
                let rem = &self.active_pcm[start..];
                let mut buf = if !self.leading_pad_emitted {
                    let mut v = Vec::with_capacity(SILENCE_BOUNDARY_PAD * 2 + rem.len() + 640);
                    v.resize(SILENCE_BOUNDARY_PAD, 0.0);
                    v
                } else {
                    Vec::with_capacity(rem.len() + SILENCE_BOUNDARY_PAD + 640)
                };
                for &s in rem {
                    buf.push(soft_limit_sample(s));
                }
                buf.resize(buf.len() + SILENCE_BOUNDARY_PAD, 0.0);
                pad_to_640_multiple(&mut buf);

                let seq = self.chunk_seq;
                self.chunk_seq += 1;
                self.committed_any_segment = true;
                Some(StreamEmit {
                    chunk_seq: seq,
                    pcm_16k: buf,
                    is_final_segment: true,
                    request_partial: false,
                })
            } else {
                None
            };

            self.active_pcm.fill(0.0);
            self.active_pcm.clear();
            self.streamed_samples = 0;
            self.leading_pad_emitted = false;
            self.in_speech = false;
            self.onset_streak = 0;
            self.silence_streak = 0;
            self.voiced_frames_in_chunk = 0;
            self.last_partial_len = 0;
            self.overlap_tail.clear();
            return out;
        }

        // 2) Max-segment split (< 82 s Moonshine 4096 pos limit)
        if self.active_pcm.len() >= MAX_CHUNK_FRAMES * VAD_FRAME_SAMPLES {
            let start = self.streamed_samples.min(self.active_pcm.len());
            let rem = &self.active_pcm[start..];
            let mut buf = if !self.leading_pad_emitted {
                let mut v = Vec::with_capacity(SILENCE_BOUNDARY_PAD * 2 + rem.len() + 640);
                v.resize(SILENCE_BOUNDARY_PAD, 0.0);
                v
            } else {
                Vec::with_capacity(rem.len() + SILENCE_BOUNDARY_PAD + 640)
            };
            for &s in rem {
                buf.push(soft_limit_sample(s));
            }
            buf.resize(buf.len() + SILENCE_BOUNDARY_PAD, 0.0);
            pad_to_640_multiple(&mut buf);

            let seq = self.chunk_seq;
            self.chunk_seq += 1;
            self.committed_any_segment = true;

            self.active_pcm.fill(0.0);
            self.active_pcm.clear();
            for ov in &self.overlap_tail {
                self.active_pcm.extend_from_slice(ov);
            }
            self.streamed_samples = 0;
            self.leading_pad_emitted = false;
            self.last_partial_len = 0;
            self.voiced_frames_in_chunk = OVERLAP_FRAMES;
            return Some(StreamEmit {
                chunk_seq: seq,
                pcm_16k: buf,
                is_final_segment: true,
                request_partial: false,
            });
        }

        self.take_incremental_stream()
    }

    /// Flushes remaining unstreamed voiced tail on hotkey release (zero-padded to a multiple of 640).
    pub fn finish(&mut self, trim_tail_click: bool) -> Option<StreamEmit> {
        if self.voiced_frames_in_chunk < MIN_VOICED_FRAMES || self.active_pcm.is_empty() {
            self.reset();
            return None;
        }

        if trim_tail_click && self.silence_streak >= 2 {
            let excess = self.silence_streak.saturating_sub(2);
            let keep = self
                .active_pcm
                .len()
                .saturating_sub(excess * VAD_FRAME_SAMPLES)
                .max(self.streamed_samples);
            self.active_pcm.truncate(keep);
        }

        let start = self.streamed_samples.min(self.active_pcm.len());
        let rem = &self.active_pcm[start..];
        let mut buf = if !self.leading_pad_emitted {
            let mut v = Vec::with_capacity(SILENCE_BOUNDARY_PAD * 2 + rem.len() + 640);
            v.resize(SILENCE_BOUNDARY_PAD, 0.0);
            v
        } else {
            Vec::with_capacity(rem.len() + SILENCE_BOUNDARY_PAD + 640)
        };
        for &s in rem {
            buf.push(soft_limit_sample(s));
        }
        buf.resize(buf.len() + SILENCE_BOUNDARY_PAD, 0.0);
        pad_to_640_multiple(&mut buf);

        let seq = self.chunk_seq;
        self.reset();
        Some(StreamEmit {
            chunk_seq: seq,
            pcm_16k: buf,
            is_final_segment: true,
            request_partial: false,
        })
    }
}

/// Offline chunk helper: soft-limits, wraps with 240 ms silence pads, and aligns to 640-sample Moonshine boundary.
pub fn soft_limit_and_pad_chunk(samples: &[f32]) -> Vec<f32> {
    if samples.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(SILENCE_BOUNDARY_PAD * 2 + samples.len() + 640);
    out.resize(SILENCE_BOUNDARY_PAD, 0.0);
    for &s in samples {
        out.push(soft_limit_sample(s));
    }
    out.resize(out.len() + SILENCE_BOUNDARY_PAD, 0.0);
    pad_to_640_multiple(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segmenter_streams_640_aligned_deltas_and_rejects_short_taps() {
        let mut seg = SpeechSegmenter::new(true);
        let silence = [0.0f32; VAD_FRAME_SAMPLES];
        let speech = [0.15f32; VAD_FRAME_SAMPLES];

        // Accidental tap (< 160 ms = 5 frames) emits nothing and aborts cleanly
        for _ in 0..8 {
            assert!(seg.push_frame(&silence, 0.02).is_none());
        }
        for _ in 0..3 {
            assert!(seg.push_frame(&speech, 0.90).is_none());
        }
        assert!(seg.finish(false).is_none(), "short tap must be rejected");

        // Real utterance streams 640-sample deltas live and commits pause segment cleanly
        let mut emitted = Vec::new();
        for _ in 0..10 {
            if let Some(ev) = seg.push_frame(&silence, 0.04) {
                emitted.push(ev);
            }
        }
        for _ in 0..15 {
            if let Some(ev) = seg.push_frame(&speech, 0.92) {
                emitted.push(ev);
            }
        }
        assert!(
            emitted.iter().any(|e| !e.is_final_segment && e.pcm_16k.len() % 640 == 0),
            "should emit live 640-aligned streaming chunks while speaking"
        );
        for _ in 0..PAUSE_SILENCE_TOGGLE_FRAMES {
            if let Some(ev) = seg.push_frame(&silence, 0.03) {
                emitted.push(ev);
            }
        }
        let fin = emitted
            .iter()
            .find(|e| e.is_final_segment)
            .expect("pause must commit final segment");
        assert_eq!(fin.chunk_seq, 0);
        assert_eq!(fin.pcm_16k.len() % 640, 0);
    }

    #[test]
    fn hold_mode_withholds_partials_until_1500ms_voiced() {
        let mut seg = SpeechSegmenter::new(false);
        let speech = [0.15f32; VAD_FRAME_SAMPLES];
        let mut early_partial = false;
        let mut late_partial = false;

        for idx in 0..70 {
            if let Some(ev) = seg.push_frame(&speech, 0.92) {
                assert_eq!(ev.pcm_16k.len() % 640, 0);
                if ev.request_partial {
                    if idx < 46 {
                        early_partial = true;
                    } else {
                        late_partial = true;
                    }
                }
            }
        }
        assert!(!early_partial, "hold mode must suppress partials < 1.5s voiced");
        assert!(late_partial, "hold mode should request partial after >= 1.5s voiced");
        let tail = seg.finish(true).expect("tail flush");
        assert_eq!(tail.pcm_16k.len() % 640, 0);
        assert!(tail.is_final_segment);
    }

    #[test]
    fn silero_vad_onnx_scores_silence_and_jfk() {
        let Some(_) = find_silero_vad_onnx_path() else {
            return;
        };
        let mut gate = SileroVadGate::load_default().expect("Silero ONNX should load");
        let zeros = [0.0f32; VAD_FRAME_SAMPLES];
        for _ in 0..5 {
            let p = gate.score_frame(&zeros);
            assert!(p < 0.1, "silence scored too high: {p}");
        }
        gate.reset();

        let wav = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("vendor")
            .join("whisper.cpp")
            .join("samples")
            .join("jfk.wav");
        if wav.is_file() {
            if let Ok((pcm, _)) = crate::diag::load_wav_any_to_16k_mono(&wav) {
                let mut active = 0usize;
                for frame in pcm.chunks_exact(VAD_FRAME_SAMPLES) {
                    if gate.score_frame(frame) >= 0.30 {
                        active += 1;
                    }
                }
                assert!(active > 50, "Silero ONNX detected too few voiced frames: {active}");
            }
        }
    }
}
