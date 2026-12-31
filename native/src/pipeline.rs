#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, AtomicU64};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum DictationMode {
    #[default]
    Polished,
    Raw,
}

impl DictationMode {
    pub fn badge_label(self) -> &'static str {
        match self {
            Self::Polished => "CLEAN",
            Self::Raw => "RAW",
        }
    }
}

/// Shared cancellation & active-utterance guard across threads.
pub struct AbortFlags {
    pub cancel_utterance: AtomicBool,
    pub active_utterance_id: AtomicU64,
}

impl AbortFlags {
    pub fn new() -> Self {
        Self {
            cancel_utterance: AtomicBool::new(false),
            active_utterance_id: AtomicU64::new(0),
        }
    }
}

impl Default for AbortFlags {
    fn default() -> Self {
        Self::new()
    }
}

/// Signal telemetry gathered on Thread 2 (and optional raw 16 kHz capture when CRABB_DIAG=1).
#[derive(Clone, Default)]
pub struct UtteranceAudioStats {
    pub rms_dbfs: f32,
    pub peak_dbfs: f32,
    pub clip_ratio: f32,
    pub noise_floor_dbfs: f32,
    pub vad_speech_ms: u32,
    pub cold_start_ms: u32,
    pub raw_16k: Vec<f32>,
}

/// Events emitted by Thread 2 (Streaming Audio + VAD) to Thread 3 (Moonshine v2) and Thread 4 (UI).
pub enum AudioEvent {
    /// Incremental 640-sample aligned 16 kHz voiced stream chunks fed live during speech + pause/key-up flushes.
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
}

/// Events emitted by Thread 3 (Moonshine + Cleanup) back to Thread 4 (UI + Injector).
pub enum TranscriptEvent {
    ModelReady {
        name: String,
        vad_active: bool,
    },
    ModelError(String),
    Partial {
        utterance_id: u64,
        text: String,
        mode: DictationMode,
    },
    Final {
        utterance_id: u64,
        text: String,
        latency_ms: u32,
        mode: DictationMode,
    },
    Error {
        utterance_id: u64,
        message: String,
    },
}

/// Stage 3 Voice Activity Detection gate over 16 kHz mono frames.
pub trait VadGate: Send {
    fn score_frame(&mut self, frame_16k: &[f32]) -> f32;

    fn score_batch(&mut self, samples_16k: &[f32], frame_samples: usize, out_probs: &mut Vec<f32>) {
        out_probs.clear();
        if frame_samples == 0 {
            return;
        }
        for frame in samples_16k.chunks_exact(frame_samples) {
            out_probs.push(self.score_frame(frame));
        }
    }

    fn reset(&mut self);
}

/// Stage 4 Speech-to-Text backend contract (Moonshine v2 Small INT8).
pub trait AsrEngine: Send {
    fn name(&self) -> &str;

    fn reset(&mut self);

    fn feed_streaming_chunk(
        &mut self,
        pcm_640_aligned: &[f32],
        is_final: bool,
    ) -> Result<(), String>;

    fn decode_current(
        &mut self,
        fast_partial: bool,
        abort: Option<&AbortFlags>,
        expected_uid: u64,
    ) -> Result<String, String>;

    fn transcribe(&mut self, pcm_16k: &[f32]) -> Result<String, String>;
}

/// Stage 5 Text Post-Processor contract.
pub trait PostProcessor {
    fn process(&self, raw: &str) -> String;
}
