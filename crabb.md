# Crabb — Local Native Windows Speech-to-Text

Crabb is a 100% offline, zero-crate native Rust (`native/Cargo.toml`) Windows dictation utility built around Win32 APIs, an acrylic/GDI+ floating HUD, and **Moonshine v2 Small (123M INT8 ONNX)** + **Silero VAD ONNX** running directly over dynamically loaded `onnxruntime.dll` (CPU Execution Provider only, zero third-party Rust crates, zero cloud or runtime network calls).

---

## Core Architecture & 6-Stage Pipeline

1. **Audio Capture (`native/src/audio.rs`):**
   - On-demand (or optional `CRABB_WARM_MIC=1` standby with 300 s auto-close and 320 ms pre-roll) WASAPI Shared Mode capture (`48 kHz` f32, `VoiceTyping` + RAW fallback) with `StereoHealthMixer` and WinMM fallback into a lock-free `SpscRing` ring buffer.
2. **In-Memory Resample & Pre-VAD Conditioning (`native/src/audio.rs`):**
   - Drains ring buffer on the audio worker thread -> Blackman-Sinc resample to `16 kHz` mono -> `75 Hz` high-pass filter -> rolling noise-floor-gated `StreamingAgc` (up to `6x` gain) -> emits RMS level to the Command HUD.
3. **Batched Silero VAD ONNX & Speech Segmentation (`native/src/vad.rs`):**
   - Runs persistent `models/silero_vad.onnx` (`~2.2 MB`, single-threaded ORT, `DisableCpuMemArena` + `DisableMemPattern`) across `96 ms` (`3 x 512` sample) batches with a sub-floor RMS energy bypass (`EnergyVadGate` fallback).
   - Rejects accidental key taps (`< 160 ms` voiced speech), prepends `320 ms` pre-roll + `240 ms` soft-limited boundary pads, splits long Toggle Mode dictations cleanly on pauses, and streams `640`-sample (`40 ms`) aligned chunks.
4. **Hardcoded Moonshine v2 Small Streaming ASR (`native/src/asr.rs`, `native/src/ort.rs`):**
   - Hardcoded 5-graph incremental streaming pipeline (`models/moonshine-v2-small/` and `%LOCALAPPDATA%\Crabb\models\moonshine-v2-small\`):
     - `frontend.onnx` (`FP32`, stateful causal Conv1D feature extractor)
     - `encoder_int8.onnx` (sliding-window encoder: `160`-frame left context, `16`-frame lookahead, `30`-frame / `600 ms` streaming batch step)
     - `adapter_int8.onnx` (`pos_offset` projection up to `4096` positions)
     - `cross_kv_int8.onnx` (cross-attention K/V projection)
     - `decoder_kv_int8.onnx` (greedy autoregressive KV-cache decoder with `streaming_config.json`, SentencePiece + byte-fallback `tokenizer.json`, dynamic max tokens `(audio_secs * 6.5).ceil() + 8`, and per-token `Esc` cancellation)
   - All legacy Whisper/Parakeet/GGML backends (`whisper.dll`, `parakeet.dll`, `ggml*.dll`, `.bin` models, `vocab.txt` `initial_prompt`, and `CRABB_ENGINE`/`CRABB_WHISPER_*` flags) are removed.
5. **Deterministic Cleanup (`native/src/cleanup.rs`):**
   - `RulePostProcessor` strips noise tags and fillers (`um`, `uh`, `er`, `ah`, `hmm`), collapses accidental immediate word stutters, applies user `dictionary.txt` and multi-word `snippets.txt` replacements, and normalizes spacing, punctuation, and capitalization.
6. **Verified OS Injection & Memory Lifecycle (`native/src/injector.rs`, `native/src/main.rs`):**
   - UI Automation check aborts injection inside password fields; optional **Lock Target Field** prevents mid-speech focus jumps by storing results for **Paste Again (`Ctrl+Alt+V`)**.
   - Hybrid Win32 `SendInput` Unicode typing / atomic clipboard-preserving `Ctrl+V` paste.
   - Zeroes temporary PCM buffers immediately after decoding and enforces strict ORT memory limits (`DisableCpuMemArena`, `DisableMemPattern`, `intra_op = min(4, max(1, physical_cores - 1))`, `inter_op = 1`, `ORT_ENABLE_ALL`).
   - Boots with Moonshine unloaded (`None`), lazy-loads in parallel on hotkey down (`PrepareModel`), and auto-unloads Moonshine sessions after `30 s` of inactivity (`CRABB_IDLE_UNLOAD_SECS`).

---

## Controls & System Tray

| Input | Action |
| --- | --- |
| **Hold `Right Alt`** | Hold-to-Talk dictation (releases and finalizes on key-up) |
| **`Ctrl+Shift+Space`** | Toggle Hands-Free dictation (or start/stop via tray menu) |
| **`Ctrl+Alt+V`** | Paste Again (re-injects last transcript) |
| **`Esc`** (while dictating) | Cancel active utterance immediately across capture + decoder |
| **Tray Right-Click** | Toggle Hands-Free, Paste Again, Copy Last, Test `jfk.wav`, Lock Target Field, Hide HUD, Quit |

---

## Environment Variables & Config Files

- `CRABB_IDLE_UNLOAD_SECS`: Seconds of inactivity before Moonshine ORT sessions auto-unload (`default: 30`; `0` disables).
- `CRABB_WARM_MIC=1`: Keeps WASAPI standby open with a `320 ms` circular pre-roll ring (`auto-closes after 300 s idle`).
- `CRABB_LOCK_FOCUS=1`: Enables Original-Field Lock by default at startup.
- `CRABB_DIAG=1`: Enables opt-in diagnostic WAV (`*_raw16k.wav`, `*_postvad.wav`) + `diag.jsonl` dumps under `%LOCALAPPDATA%\Crabb\diag\` (disabled by default — zero audio touches disk otherwise).
- `dictionary.txt` & `snippets.txt`: Optional line-based word/phrase replacement files checked during cleanup.

---

## Building, Syncing & Benchmarking

Run `try-crabb.bat` to compile `native\target\release\crabb.exe`, remove any legacy `whisper.dll` / `parakeet.dll` / `ggml*.dll` artifacts, sync `onnxruntime.dll`, `onnxruntime_providers_shared.dll`, `models\silero_vad.onnx`, and `models\moonshine-v2-small\*` into both the release folder and `%LOCALAPPDATA%\Crabb\models\`, and launch Crabb:

```bat
try-crabb.bat
cargo test --manifest-path native\Cargo.toml
native\target\release\crabb.exe --bench <wav_truth_folder>
```

### Measured Release Baseline (`crabb.exe` + 6-Clip `--bench`, Ryzen 5 5600H CPU)
- **Live Startup Idle RAM (`crabb.exe` GUI + Tray + Silero VAD):** `45.45 MB` WorkingSet / `22.86 MB` Commit (`PagefileUsage`)
- **Active Benchmark Peak RAM (`--bench`):** `382.0 MB` Peak WorkingSet / `367.1 MB` Peak Commit (`--bench` start: `6.6 MB` WS / `1.2 MB` Commit; after Silero VAD load: `37.3 MB` WS / `21.4 MB` Commit)
- **Post-Unload Idle RAM (after `30 s` unload in `--bench`):** `41.7 MB` WorkingSet / `25.7 MB` Commit
- **Model Load Time (OS disk cache):** `1555.8 ms` initial load (`1484.0 ms` warm reload; runs asynchronously during speech start)
- **6-Clip Accuracy & Speed (`01_jfk` + 5 SAPI prompts):** `5.13%` aggregate WER (`4/78`), `578.0 ms` median / `1040.9 ms` p95 release flush latency, `1803.2 ms` median / `3447.7 ms` p95 total compute, `RTF = 0.328`
