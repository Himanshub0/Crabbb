# Crabb — 6-Stage Streaming Local Pipeline Architecture

This specification documents the 4-thread streaming dictation pipeline implemented in [`native/src/`](file:///c:/Users/himan/code/crab/native/src/main.rs) and serves as the shared contract for any future Tauri migration in `src-tauri/`.

## 1. Thread Topology & Bounded Channels

```mermaid
flowchart LR
    T1["1. Capture Thread\n(WASAPI / WinMM)"] -->|"SpscRing (lock-free, 0 alloc)"| T2["2. Audio + VAD Worker\n(Resample + HPF + Silero VAD)"]
    T2 -->|"SyncSender<AudioEvent> (bounded 16)"| T3["3. ASR + Cleanup Worker\n(Whisper / Moonshine + Rules)"]
    T3 -->|"VecDeque<TranscriptEvent> + PostMessageW"| T4["4. UI & OS Injector\n(HUD + UIA + SendInput/Clipboard)"]
```

| Thread | Module | Responsibilities | Key Guarantees |
| :--- | :--- | :--- | :--- |
| **1. Capture** | `audio.rs` (`SpscRing`) | Native WASAPI (`48 kHz f32`) stereo-safe mix -> `SpscRing`; WinMM 8-buffer fallback | Zero mutexes, zero heap allocations inside capture loop |
| **2. Audio + VAD** | `audio.rs`, `vad.rs` | Stateful Blackman-sinc resampling -> `16 kHz`, `75 Hz` HPF, `20 ms` RMS, `32 ms` (`512`-sample) Silero VAD | `320 ms` pre-roll, `< 160 ms` tap rejection, `640 ms` pause chunking with `160 ms` overlap |
| **3. ASR + Cleanup** | `asr.rs`, `cleanup.rs` | Decodes pause chunks *while speaking*, skips speculative previews if busy, merges edge overlaps, runs `RulePostProcessor` | `utterance_id` versioning drops stale results; `pcm_16k` zeroed immediately |
| **4. UI + Injector** | `main.rs`, `injector.rs` | Hold `Right Alt`, Toggle `Ctrl+Shift+Space`, Cancel `Esc`, Paste Again `Ctrl+Alt+V`; UIA/Win32 password guard | `SendInput(KEYEVENTF_UNICODE)` for short phrases; atomic clipboard Save/Ctrl+V/Restore for long text |

## 2. Core Trait & Event Contracts

Implemented in [`native/src/pipeline.rs`](file:///c:/Users/himan/code/crab/native/src/pipeline.rs):

```rust
pub enum AudioEvent {
    SpeechChunk {
        utterance_id: u64,
        chunk_seq: u32,
        pcm_16k: Vec<f32>,
        is_final: bool,
    },
    PreviewSnapshot {
        utterance_id: u64,
        pcm_16k: Vec<f32>,
    },
    EndOfUtterance {
        utterance_id: u64,
        cancelled: bool,
    },
}

pub enum TranscriptEvent {
    ModelReady { name: String, vad_active: bool },
    ModelError(String),
    Partial { utterance_id: u64, text: String },
    Final { utterance_id: u64, text: String, latency_ms: u32 },
    Error { utterance_id: u64, message: String },
}

pub trait VadGate {
    fn score_frame(&mut self, frame_16k: &[f32]) -> f32;
    fn reset(&mut self);
}

pub trait AsrEngine {
    fn name(&self) -> &str;
    fn transcribe(
        &mut self,
        pcm_16k: &[f32],
        fast_preview: bool,
        initial_prompt: Option<&str>,
    ) -> Result<String, String>;
}

pub trait PostProcessor {
    fn process(&self, raw: &str) -> String;
}
```

## 3. Optional User Configuration (`%LOCALAPPDATA%\Crabb\`)

* `vocab.txt` (or `CRABB_VOCAB`): comma/newline-separated technical terms or proper nouns passed to Whisper `initial_prompt`.
* `dictionary.txt` & `snippets.txt`: `trigger => replacement` lines applied in `< 2 ms` by `RulePostProcessor`.
* `CRABB_WHISPER_MODEL` / `CRABB_WHISPER_LANG`: override model filename/path or language (`en`, `auto`, `hi`, etc.).
* `CRABB_LOCK_FOCUS=1`: enable Original-Field Lock by default (also toggleable from the tray menu).
