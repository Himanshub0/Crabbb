# Agent 05 — Audio Engineering & Streaming (Project Crabb)

> **Scope:** Research-only architectural design for Project Crabb's microphone capture, preprocessing, buffering, VAD, streaming transcription, and fault-recovery pipeline.

---

## 1. Proposed Audio Pipeline

```mermaid
flowchart LR
    MIC["Hardware Mic / BT Headset"] --> CAP["CPAL Input Stream\n(native rate, interleaved f32/i16)"]
    CAP -->|"err_fn / DeviceNotAvailable"| SUP["Device Supervisor\n(hot-switch / sleep-wake)"]
    SUP -.->|"rebind stream & flush"| CAP

    CAP --> DOWN["Mono Downmix + Resampler\n(rubato -> 16 kHz f32 mono)"]
    DOWN --> RB["Lock-Free SPSC Ring Buffer\n(ringbuf, decouples audio thread)"]

    RB --> PRE["DSP Pre-Processing\n(Optional: RNNoise / SpeexDSP / AEC)"]
    PRE --> PREROLL["Pre-Roll Circular Buffer\n(300–500 ms lookback)"]
    PRE --> VAD["VAD Frame Scorer\n(Silero VAD, 512 samples / 32 ms)"]

    VAD -->|"speech_prob >= threshold"| FSM["Endpointing / Silence FSM\n(onset, hangover, max-silence)"]
    PREROLL -->|"flush on speech onset"| FSM

    FSM -->|"16 kHz PCM16 / f32 frames"| STT["Streaming STT Engine\n(Local or Cloud WebSocket)"]
    STT --> PARTIAL["Partial Transcripts\n(UI live preview)"]
    STT --> FINAL["Final Transcript\n(committed output)"]
```

### Component Responsibilities

| Component | Responsibility | Thread / Real-Time Constraint |
| :--- | :--- | :--- |
| **CPAL Input Stream** | Captures native PCM frames from OS audio backend (WASAPI/CoreAudio/ALSA/PipeWire). | **Real-time callback** — zero heap allocations, no mutex locks, no I/O. |
| **Device Supervisor** | Tracks preferred device ID (`device.id()`), handles `StreamError::DeviceNotAvailable`, OS default-device changes, BT profile switches, and system sleep/wake. | Background control thread (channel-driven). |
| **Mono Downmix + Resampler (`rubato`)** | Converts stereo/multi-channel to mono and resamples native device rate (e.g., 44.1 / 48 kHz) to 16 kHz using `SincFixedIn` / async resampling. | Dedicated worker thread (fed via ring buffer from callback if callback size varies). |
| **Lock-Free SPSC Ring Buffer (`ringbuf`)** | Bridges OS callback buffer sizes (often variable) with fixed-size DSP/VAD/resampler frames. Prevents dropouts under GC/scheduler jitter. | Lock-free single-producer, single-consumer. |
| **DSP Pre-Processing** | Optional noise suppression (RNNoise or SpeexDSP) and Acoustic Echo Cancellation (AEC) when speaker playback is active. | Dedicated worker thread (~10 ms frame cadence). |
| **Pre-Roll Circular Buffer** | Continuously holds the last **300–500 ms** of audio. Flushed to the STT stream immediately upon VAD speech-onset so the first syllable/consonant is never clipped. | Worker thread. |
| **VAD Frame Scorer** | Scores 32 ms chunks (512 samples @ 16 kHz) with continuous speech probability (`0.0–1.0`) via Silero VAD (ONNX Runtime). | Worker thread (~1 ms inference per chunk on CPU). |
| **Endpointing / Silence FSM** | Applies hysteresis (`start_threshold`, `end_threshold`), minimum speech duration, and trailing silence hangover (e.g., 600–1200 ms) to emit utterance start/end events. | Worker thread. |
| **Streaming STT Engine** | Consumes 16 kHz PCM chunks; emits low-latency partial transcripts (speculative, mutable) and final committed transcripts on endpointing. | Async I/O / inference task. |

---

## 2. Deep-Dive Findings & Trade-Offs

### A. Device Selection & Hot-Switching
- **Stable device tracking:** Use `cpal` 0.17+ `device.id()` to track a user's preferred microphone across disconnect/reconnect cycles rather than relying on transient OS indices or display names.
- **Hot-switch flow:** Never attempt to rebuild streams inside the audio callback. Emit an `AudioMessage::DeviceDisconnected` / `DeviceChanged` event from `err_fn` to the Device Supervisor, which drops the old `cpal::Stream`, clears stale ring buffers (`clear()`), re-queries the host for the preferred or default input device, re-initializes `rubato` for the new native sample rate, and spins up a new stream.
- **Fallback:** If the preferred device vanishes mid-utterance, flush pending audio to STT (if any) and fall back gracefully to the system default microphone.

### B. PCM Capture & Sample Rates (16 kHz Mono vs. Resampling)
- **Target format:** Most speech recognition models (Whisper, Deepgram, AssemblyAI, Silero VAD) expect **16 kHz, mono, PCM** (`f32` internally for DSP, `i16` LE for wire transport).
- **Why capture natively and resample:** Many OS backends (especially Windows WASAPI shared mode and macOS CoreAudio) run at **48 kHz** or **44.1 kHz** and may reject or glitch on forced 16 kHz capture. Bluetooth headsets also flip between **44.1/48 kHz (A2DP)** and **8/16 kHz (HFP/HSP)**.
- **Recommended approach:** Capture at the device's **native sample rate**, downmix to mono, and resample to 16 kHz with `rubato` (fixed-chunk, allocation-free after init). Note that if using RNNoise, it expects **48 kHz** (480 samples = 10 ms), so place RNNoise *before* downsampling to 16 kHz when the input is 48 kHz.

### C. Ring Buffers & Pre-Roll Buffering
- **Lock-free SPSC ring buffer (`ringbuf`):** Decouples the OS audio thread from downstream processing. Target capacity of **2–4 seconds** absorbs temporary CPU spikes or STT backpressure without dropping samples.
- **Pre-roll buffer (preventing clipped first words):** A VAD always takes at least 1–2 frames (32–64 ms+) plus smoothing/debounce frames before confirming speech. Maintaining a **300–500 ms circular pre-roll buffer** and prepending it when the FSM transitions `Silence -> Speech` ensures plosives and quiet first syllables are preserved.

### D. Voice Activity Detection: Silero VAD vs. WebRTC VAD

| Metric | WebRTC VAD | Silero VAD |
| :--- | :--- | :--- |
| **Underlying Tech** | DSP / GMMs (energy, ZCR, pitch) | Compact DNN (~300K params) |
| **Frame Size (16 kHz)** | 10, 20, or 30 ms | 512 samples (32 ms) |
| **Output** | Binary (`0` or `1`) | Continuous probability (`0.0–1.0`) |
| **ROC-AUC Accuracy** | ~0.73 | ~0.91–0.96+ |
| **Noise Robustness** | Poor (false triggers on music/babble) | Excellent across environments |
| **CPU Footprint** | Extremely low (pure C) | Very low (~1 ms/chunk on single CPU thread) |
| **License** | BSD 3-Clause | MIT |

- **Recommendation:** Default to **Silero VAD** via ONNX Runtime. Although WebRTC VAD uses fewer CPU cycles, its false-positive rate in real-world noise forces aggressive hysteresis that *worsens* end-of-speech latency. Silero's probability output enables clean dual-threshold hysteresis.

### E. Noise Suppression: RNNoise vs. SpeexDSP

| Metric | SpeexDSP | RNNoise |
| :--- | :--- | :--- |
| **Method** | Traditional DSP (Wiener / spectral subtraction) | Hybrid DSP + GRU RNN (22 bands) |
| **Frame Latency** | ~10–20 ms | ~10 ms (480 samples @ 48 kHz) |
| **CPU Usage** | Featherweight | Moderate (trivial on modern desktops/laptops) |
| **Quality** | Safe, rarely mangles speech; leaves residual hiss | Strong stationary noise isolation; can sound metallic/watery on peaks |

- **Recommendation:** Make noise suppression **optional and toggleable** (off by default for quiet rooms with modern mics, since aggressive NS can hurt STT accuracy via speech artifacts). When enabled, offer **RNNoise** for steady fan/HVAC noise on desktop hardware, and avoid double-processing if the OS already applies hardware NS.

### F. Echo Cancellation (AEC)
- Only strictly required when speaker playback occurs concurrently with mic capture (e.g., TTS responses or barge-in during playback).
- For **push-to-talk / dictation** without concurrent playback, skip AEC to avoid extra latency and phase distortion.
- If full-duplex voice/barge-in is added later, use OS-native AEC (where available) or **WebRTC APM (AEC3)** which requires a synchronized far-end playback reference signal.

### G. Silence Detection & Endpointing
- **Dual-threshold hysteresis:** Trigger speech onset at a higher probability (e.g., `p >= 0.50` for 2–3 consecutive frames) and sustain speech down to a lower threshold (e.g., `p >= 0.35`).
- **Hangover / trailing silence:**
  - *Short pause tolerance:* `600–800 ms` for snappy voice commands.
  - *Dictation mode:* `1000–1500 ms` (or push-to-talk release) so natural thinking pauses do not prematurely finalize utterances.
- **Max utterance guard:** Cap continuous streaming segments (e.g., 30–60 s) or force-split at the next brief dip to bound memory and STT context limits.

### H. Streaming Transcription & Partial Transcripts
- **Partial vs. Final:** Emit mutable **partial** transcripts for immediate visual feedback (every 100–300 ms while speaking), and treat **final** transcripts (on endpointing or push-to-talk stop) as the authoritative committed text.
- **UI UX:** Visually distinguish unstable trailing tokens (e.g., muted/italicized) from stabilized text to prevent jarring layout jumps.
- **Zero-copy chunking:** Send fixed 100–250 ms PCM frames (at 16 kHz mono `i16`, 100 ms = 3,200 bytes) to balance latency against framing overhead.

### I. Audio Interruptions (Bluetooth Headsets & Sleep/Wake)
- **Bluetooth HFP/HSP profile switching:** Opening a BT headset microphone drops audio from A2DP (44.1/48 kHz) to HFP/HSP (8/16 kHz). The OS may emit a device reconfiguration or momentary silence/disconnect. Handle via the Device Supervisor with debounce (~250–500 ms) so rapid OS notifications do not cause reconnect thrashing.
- **System sleep/wake:** Audio streams frequently stall or return `DeviceNotAvailable` after resume. Hook OS power/wake events (or a watchdog checking for callback heartbeats > 500 ms) to tear down and re-create the stream cleanly, flushing stale ring buffers.

---

## 3. Summary of Key Trade-Offs

1. **Latency vs. First-Word Accuracy:** A 300–500 ms pre-roll buffer adds zero *perceived* delay (it runs continuously in RAM) while completely eliminating clipped first syllables.
2. **Silero VAD vs. WebRTC VAD:** Small ONNX runtime dependency and ~1 ms/frame CPU cost in exchange for dramatically higher accuracy in noisy environments and simpler endpointing.
3. **Always-On NS vs. Clean Capture:** RNNoise excels at stationary fan noise but can introduce artifacts that degrade modern ASR models; keep it user-configurable.
4. **Native-Rate Capture + `rubato` vs. Forced 16 kHz:** Slightly more code, but prevents silent failures and glitches across WASAPI, CoreAudio, and Bluetooth HFP/HSP switches.

---

## 4. Sources
- Silero VAD Repository & Benchmarks: https://github.com/snakers4/silero-vad
- Picovoice — WebRTC VAD vs. Silero VAD Comparison: https://picovoice.ai/blog/complete-guide-to-voice-activity-detection-vad/
- Micdrop — Silero VAD Architecture & 16 kHz Frame Sizes: https://micdrop.dev/docs/vad/silero
- Jean-Marc Valin — RNNoise Paper & Architecture: https://jmvalin.ca/demo/rnnoise/
- Cekura — WebRTC VAD Specs (10/20/30 ms, BSD 3-Clause): https://cekura.ai/blogs/webrtc-vad
- Rust `cpal` Documentation: https://docs.rs/cpal/latest/cpal/
- Rust `rubato` Resampling Crate: https://docs.rs/rubato/latest/rubato/
- Rust `ringbuf` Lock-Free SPSC Buffer: https://docs.rs/ringbuf/latest/ringbuf/
