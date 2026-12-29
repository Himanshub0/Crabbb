# Crabb — Tech Stack Specification (`tech.md`)

## 1. Final Locked Choices (100% Free, Local & Open-Source)

| Layer | Locked Choice | License | Why It Was Picked |
| :--- | :--- | :--- | :--- |
| **Core Language** | **Rust** (2021 edition) | MIT/Apache-2.0 | Zero GC pauses, native Windows APIs, ~15 MB idle binary, deterministic RAM control. |
| **Desktop Shell** | **Tauri 2 (Hybrid Zero-Idle)** | MIT/Apache-2.0 | Uses native Windows WebView2 (no Chromium bloat). Lets us pair a 15 KB Vanilla HUD with a lazy-destroyed React Dashboard. |
| **HUD UI** | **Vanilla HTML + CSS + Canvas2D** | N/A | Zero framework overhead, instant wake, 60fps dot-matrix visualizer. |
| **Dashboard UI** | **React 19 + TypeScript + Tailwind CSS** | MIT | Fast for AI agents to build clean settings/history screens; destroyed on close (0 MB idle). |
| **Audio Capture** | **`cpal`** + **`rubato`** | Apache-2.0 / MIT | Native WASAPI low-latency mic capture + fast in-memory resampling to 16 kHz Mono PCM. |
| **VAD (Voice Activity)** | **Silero VAD v5** via **`ort` (ONNX Runtime)** | MIT | ~2 MB model, < 1 ms per 30 ms frame on CPU, eliminates silence and accidental hotkey taps. |
| **Primary Local ASR** | **Moonshine v2** via **`ort` (ONNX Runtime)** | MIT | Built specifically for CPU streaming—no 30s zero-padding like Whisper. ~165 ms latency on CPU. |
| **Multilingual Fallback** | **`whisper.cpp`** (`whisper-rs`) | MIT | Covers 90+ languages (including Hindi/Hinglish) offline if user needs non-English dictation. |
| **Text Cleanup (Default)** | **Native Rust Rule Engine** (`regex` + `aho-corasick`) | MIT/Apache-2.0 | < 2 ms latency, < 5 MB RAM. Strips fillers, fixes spacing, expands snippets & custom dictionary. |
| **Text Cleanup (Optional 4GB+)** | **`llama.cpp`** + **Gemma 3 270M (`Q4_K_M`)** | MIT / Gemma | Optional AI rewrite mode for 4 GB+ machines; 512-token context cap + 60s idle auto-unload. |
| **Global Hotkey** | **`global-hotkey`** (or `rdev` for key-up) | MIT | Reliable low-level Windows keyboard hook (`WH_KEYBOARD_LL`) supporting hold-to-talk. |
| **Clipboard & Paste** | **`arboard`** + **`enigo`** | MIT/Apache-2.0 | Saves/restores clipboard and fires instant `Ctrl+V` across Electron, browser, and native apps. |
| **Audio Feedback** | **`rodio`** | MIT/Apache-2.0 | Plays tiny embedded 25 ms WAV cues directly from RAM with 0 ms disk latency. |
| **Local Storage** | **`rusqlite`** (bundled) + **`toml`** | MIT | Fast embedded SQLite for history + human-readable `config.toml`. |

---

## 2. Exact Model Sizes & RAM Budgets (2–4 GB Machine Targets)

| Component | Disk Size | Runtime RAM | Notes |
| :--- | :--- | :--- | :--- |
| Crabb Rust Daemon + Tray | ~10 MB | **15–20 MB** | Always running |
| Vanilla HUD WebView2 (Hidden, LOW mode) | < 15 KB | **15–30 MB** | Spikes to ~40 MB only while visible |
| Silero VAD v5 (ONNX) | 2 MB | **~15 MB** | Always warm for instant speech detection |
| **Moonshine Tiny Streaming** *(2 GB Tier)* | **34 MB** | **~80–110 MB** | Best for 2 GB RAM laptops |
| **Moonshine Small Streaming** *(4 GB Tier)* | **123 MB** | **~180–220 MB** | Best accuracy/speed balance (~165 ms CPU) |
| `whisper.cpp` `tiny` *(Multilingual Fallback)* | 75 MB | **~270 MB** | Loaded only if multilingual mode is selected |
| Rust Rule Cleanup Engine | < 1 MB | **< 5 MB** | Always active |
| `Gemma 3 270M Q4_K_M` *(Optional 4 GB+)* | ~200 MB | **~380–420 MB** | **Never** loaded simultaneously with ASR on < 4 GB |

### Total System Footprint
* **2 GB RAM Profile ("Featherweight"):** `~130–180 MB` active / `~40 MB` idle (after 120s auto-unload).
* **4 GB RAM Profile ("Balanced"):** `~230–290 MB` active / `~45 MB` idle.
* **VRAM Required:** **0 MB** (100% CPU-native via ONNX Runtime & GGML; optional GPU offload on capable machines).

---

## 3. Key Rust Crates (`Cargo.toml` Core)
* `tauri = "2"` (with `tray-icon`, `macos-private-api` if cross-compiling later)
* `tokio = { version = "1", features = ["rt-multi-thread", "sync", "time"] }`
* `cpal`, `rubato`, `rodio`
* `ort = { version = "2", features = ["load-dynamic"] }` (or static CPU execution provider)
* `arboard`, `enigo`, `rdev`
* `rusqlite = { version = "0.32", features = ["bundled"] }`
* `sysinfo`, `reqwest`, `sha2`, `serde`, `toml`, `regex`, `aho-corasick`