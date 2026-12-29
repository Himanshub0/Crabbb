# Agent 10 — Open-Source Ecosystem & Dependencies (Project Crabb)

> **Scope:** Research-only dependency evaluation across audio capture, ASR, VAD, local LLM runtimes, Windows APIs/input/clipboard/hotkeys, UI Automation, SQLite storage, and Tauri 2 desktop UI. No application code written.
> **License policy check:** All recommended core dependencies are **permissive** (MIT, Apache-2.0, BSD-style, or Unlicense). No GPL/AGPL copyleft obligations exist in the recommended stack. **Note:** Model weights (Whisper, Silero, Sherpa/Parakeet/SenseVoice, GGUF LLMs) carry their own separate licenses and must be audited individually before bundling.

---

## 1. Executive Summary Matrix

| Category | Dependency | Official Repo | License | Maintenance / Status | Platform Support | Integration Complexity |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Audio Capture** | `cpal` | `https://github.com/RustAudio/cpal` | Apache-2.0 | Active | Windows (WASAPI), macOS, Linux | Low–Medium |
| **ASR Engine** | `whisper.cpp` | `https://github.com/ggml-org/whisper.cpp` | MIT | Very Active | Windows, macOS, Linux (CPU/CUDA/Vulkan) | Medium |
| **ASR Bindings** | `whisper-rs` | `https://codeberg.org/tazz4843/whisper-rs` | Unlicense | Active (migrated to Codeberg) | Windows, macOS, Linux | Medium (C/CMake build) |
| **ASR Engine** | `sherpa-onnx` | `https://github.com/k2-fsa/sherpa-onnx` | Apache-2.0 | Very Active | Cross-platform (ONNX Runtime) | Medium–High |
| **ASR Bindings** | `sherpa-rs` | `https://github.com/thewh1teagle/sherpa-rs` | — | **Deprecated** | — | Avoid |
| **VAD** | `silero-vad` (upstream) | `https://github.com/snakers4/silero-vad` | MIT | Active | Cross-platform (ONNX) | Low (via `ort`) |
| **VAD (Rust)** | `wavekat-vad` | `https://github.com/wavekat/wavekat-vad` | Apache-2.0 | Active | Cross-platform | Low |
| **VAD (Rust)** | `silero-vad-rust` | crates.io: `silero-vad-rust` | MIT | Active | Cross-platform (via `ort`) | Low |
| **VAD (Legacy)** | `webrtc-vad` | WebRTC C upstream / Rust wrappers | BSD-style (WebRTC) | Stable / Low churn | Cross-platform | Low |
| **Local LLM** | `llama.cpp` / `llama-cpp-2` | `https://github.com/ggml-org/llama.cpp` | MIT | Very Active | Windows, macOS, Linux (CPU/GPU) | Medium–High |
| **ML Runtime** | `ort` (ONNX Runtime) | `https://github.com/pykeio/ort` | MIT (bindings & ORT) | Very Active | Cross-platform | Medium |
| **Windows APIs** | `windows-rs` | `https://github.com/microsoft/windows-rs` | MIT OR Apache-2.0 | Very Active (Microsoft) | Windows only | Low–Medium |
| **Input Injection** | `enigo` | `https://github.com/enigo-rs/enigo` | MIT | Active | Windows, macOS, Linux | Low |
| **Clipboard** | `arboard` | `https://github.com/1Password/arboard` | MIT OR Apache-2.0 | Active (1Password) | Windows, macOS, Linux | Low |
| **Global Hotkeys** | `global-hotkey` | `https://github.com/tauri-apps/global-hotkey` | MIT OR Apache-2.0 | Active (Tauri team) | Windows, macOS, Linux | Low |
| **UI Automation** | `windows-rs` (`UIAutomation`) / `uiautomation-rs` | `https://github.com/microsoft/windows-rs` | MIT OR Apache-2.0 | Active | Windows only | Medium |
| **Local Storage** | `rusqlite` | `https://github.com/rusqlite/rusqlite` | MIT | Very Active | Cross-platform | Low |
| **Desktop UI** | `Tauri 2` | `https://github.com/tauri-apps/tauri` | MIT OR Apache-2.0 | Very Active | Windows (WebView2), macOS, Linux | Low–Medium |

---

## 2. Detailed Evaluation by Category

### 2.1 Audio Capture
* **`cpal`** (`RustAudio/cpal`, **Apache-2.0**)
  * **Pros:** Pure Rust, standard de facto audio I/O crate, native WASAPI backend on Windows, low latency callback API.
  * **Cons:** Resampling (e.g., 48 kHz mic → 16 kHz mono for Whisper/Silero) must be handled separately (e.g., `rubato`, MIT). Device hot-plugging/disconnects require explicit stream recovery logic.
  * **Complexity:** Low–Medium.

### 2.2 ASR Engines
* **`whisper.cpp`** (`ggml-org/whisper.cpp`, **MIT**) + **`whisper-rs`** (`https://codeberg.org/tazz4843/whisper-rs`, **Unlicense**)
  * **Note:** `whisper-rs` migrated from GitHub to Codeberg; verify Cargo/git sources don't rely on archived GitHub mirrors.
  * **Pros:** Battle-tested GGML inference, quantized models (`q5_0`, `q8_0`), strong Windows support (CPU AVX2, CUDA, Vulkan), zero copyleft risk.
  * **Cons:** Requires C/C++ build toolchain (CMake/MSVC/LLVM) on Windows; GPU acceleration feature flags increase binary size and packaging complexity.
  * **Complexity:** Medium.
* **`sherpa-onnx`** (`k2-fsa/sherpa-onnx`, **Apache-2.0**)
  * **Note:** **`thewh1teagle/sherpa-rs` is marked deprecated** by its maintainer—do **not** adopt it for new work. If using `sherpa-onnx`, bind directly via C API or evaluate actively maintained wrappers.
  * **Pros:** Supports streaming ASR models, VAD, punctuation, and non-Whisper architectures (e.g., Zipformer, SenseVoice, Parakeet) via ONNX Runtime.
  * **Cons:** Larger native runtime dependency; individual model weights carry varying licenses (CC-BY, Apache-2.0, custom community terms).
  * **Complexity:** Medium–High.

### 2.3 Voice Activity Detection (VAD)
* **`silero-vad`** (`snakers4/silero-vad`, **MIT**) via **`silero-vad-rust`** (MIT) or **`wavekat-vad`** (Apache-2.0)
  * **Pros:** Much higher accuracy on noisy microphones and short utterances than energy/WebRTC-based VAD; tiny ONNX model (~2 MB); MIT licensed.
  * **Cons:** Requires ONNX Runtime (`ort`) or pure-Rust ML backend (`silero_vad_burn`) to execute.
  * **Complexity:** Low.
* **`webrtc-vad`** (BSD-style WebRTC license)
  * **Pros:** Zero ML runtime, microsecond latency, minimal memory footprint.
  * **Cons:** More false positives on keyboard/fan noise than Silero; lower maintenance velocity.
  * **Complexity:** Low. Good fallback/pre-filter only.

### 2.4 Local LLM Runtimes & ML Inference
* **`llama.cpp`** (MIT) / **`llama-cpp-2`** (MIT)
  * **Pros:** Direct in-process GGUF inference inside Tauri Rust backend without spawning Python/Ollama sidecars; token streaming via Tauri Channels.
  * **Cons:** C++/CMake build complexity on Windows; VRAM/RAM sizing and model download UX must be managed in-app; GPU backend selection (CUDA/Vulkan/CPU) adds packaging variants.
  * **Complexity:** Medium–High.
* **`ort`** (ONNX Runtime Rust bindings, **MIT**)
  * **Pros:** Unified runtime for Silero VAD, embeddings, and non-GGUF ASR/classification models; Microsoft-maintained ONNX Runtime binary is MIT-licensed.
  * **Cons:** Binary size/DLL distribution on Windows (`onnxruntime.dll`) needs careful bundling.
  * **Complexity:** Medium.

### 2.5 Windows APIs, Input, Clipboard & Hotkeys
* **`windows-rs`** (`microsoft/windows-rs`, **MIT OR Apache-2.0**)
  * **Pros:** Official Microsoft Rust bindings, feature-gated for fast compile times, covers Win32, WASAPI, UI Automation, DWM, and window focus/foreground inspection.
  * **Cons:** Raw Win32/COM APIs require `unsafe` blocks and careful error handling.
* **`enigo`** (`enigo-rs/enigo`, **MIT**)
  * **Pros:** Cross-platform keyboard/text/mouse injection; easy paste (`Ctrl+V`) simulation fallback for inserting dictation.
  * **Cons:** Synthetic keystrokes can behave differently in elevated (admin) windows due to Windows UIPI, or in apps with custom input hooks.
* **`arboard`** (`1Password/arboard`, **MIT OR Apache-2.0**)
  * **Pros:** Maintained by 1Password; clean cross-platform clipboard read/write for the paste-based insertion path (save clipboard → paste transcript → restore clipboard).
  * **Cons:** Clipboard restore timing must account for target apps reading the clipboard asynchronously.
* **`global-hotkey`** (`tauri-apps/global-hotkey`, **MIT OR Apache-2.0**)
  * **Pros:** Maintained by the Tauri team; integrates cleanly with Tauri 2 event loop on Windows.
  * **Cons:** Windows `RegisterHotKey` conflicts with other apps must be surfaced clearly to the user.

### 2.6 UI Automation (Context Awareness / Caret / Selected Text)
* **`windows-rs` (`Win32_UI_Accessibility` / `UIAutomation`)** (MIT OR Apache-2.0)
  * **Pros:** Zero extra dependency beyond `windows-rs`; reads focused element, app name, window title, and selected text where exposed.
  * **Cons:** Verbose COM calls; some apps (Electron/browsers/custom canvas) expose partial or slow UIA trees—always use timeouts and background threads.

### 2.7 SQLite Storage
* **`rusqlite`** (`rusqlite/rusqlite`, **MIT**)
  * **Pros:** Mature, fast, synchronous SQLite wrapper with `bundled` feature (no system DLL dependency on Windows); pairs cleanly with FTS5 for transcript search and optional `sqlite-vec` for embeddings.
  * **Cons:** Blocking I/O should run off the Tauri async/UI thread.

### 2.8 Desktop UI Framework
* **`Tauri 2`** (`tauri-apps/tauri`, **MIT OR Apache-2.0**)
  * **Pros:** Tiny installer footprint using Windows WebView2; native Rust backend for audio/ASR/LLM/Win32 without IPC serialization overhead of Electron+sidecar; official plugin ecosystem (`global-hotkey`, tray, updater).
  * **Cons:** WebView2 runtime prerequisite (pre-installed on modern Windows 11, may need bootstrapper on older Windows 10).

---

## 3. Licensing & Risk Notes
1. **No GPL/AGPL blockers** in the recommended Rust stack (`cpal`, `whisper.cpp`, `whisper-rs`, `silero-vad`, `llama.cpp`, `ort`, `windows-rs`, `enigo`, `arboard`, `global-hotkey`, `rusqlite`, `Tauri 2` are all MIT / Apache-2.0 / Unlicense).
2. **Avoid `sherpa-rs`:** Deprecated upstream; if `sherpa-onnx` is needed later, bind directly to `k2-fsa/sherpa-onnx` (Apache-2.0).
3. **Track model weight licenses separately:** Code licenses do **not** automatically cover pre-trained weights (especially community fine-tunes and `sherpa-onnx` models).
4. **Watch `whisper-rs` repo origin:** Now hosted on Codeberg (`codeberg.org/tazz4843/whisper-rs`), not GitHub.
5. **Attribution bundle:** Generate a third-party `NOTICES` file (e.g., via `cargo-about`) for MIT/Apache-2.0 compliance before shipping binaries.
