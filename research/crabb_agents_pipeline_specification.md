# Crabb — Pipeline Workers & Coding-Agent Rules (`agents.md`)

## 1. Runtime Pipeline Modules (Non-Blocking Architecture)
Crabb runs on an asynchronous, channel-driven Rust pipeline (`tokio::sync::mpsc` + `crossbeam-channel`). **The UI thread and Hotkey hook thread MUST NEVER block.**

| Module | File Path | Owns | Input Contract | Output Contract |
| :--- | :--- | :--- | :--- | :--- |
| **1. Hotkey Listener** | `src-tauri/src/hotkey/` | Global key-down / key-up detection, cancel (`Esc`). | OS keyboard hook events | Emits `HotkeyEvent::{Start, Stop, Cancel}` via `mpsc::Sender` |
| **2. Audio Capture** | `src-tauri/src/audio/` | `cpal` mic stream, 16kHz mono resampling, RMS volume calc. | `AudioCmd::{Start, Stop}` | Streams `AudioChunk { pcm_f32: Vec<f32>, rms: f32 }` (30ms frames) |
| **3. VAD Filter** | `src-tauri/src/vad/` | Silero VAD ONNX inference, silence trimming, short-tap rejection. | `AudioChunk` stream | Emits `SpeechSegment { pcm_16k: Vec<f32>, duration_ms: u32 }` |
| **4. ASR Engine** | `src-tauri/src/asr/` | Moonshine v2 ONNX / `whisper.cpp` inference, model `mmap` & idle unload. | `SpeechSegment` (streaming or final) | Emits `TranscriptEvent::{Partial(String), Final { text: String, latency_ms: u32 }}` |
| **5. Text Cleanup** | `src-tauri/src/cleanup/` | Filler removal, punctuation tidy, custom dictionary, snippet expansion. | `Final` raw transcript + `Config` | Returns `CleanedText { text: String, applied_snippets: Vec<String> }` |
| **6. OS Injector** | `src-tauri/src/injector/` | Save clipboard → Write text → `Ctrl+V` → Sleep 150ms → Restore clipboard. | `CleanedText` | Emits `InjectResult::{Ok, Err(String)}` |
| **7. UI Bridge** | `src-tauri/src/main.rs` + `hud/` | Tauri events to Vanilla HUD (`hud:state`, `hud:rms`, `hud:partial`) & Tray. | Pipeline state events | Updates HUD DOM/Canvas & Tray status |

### Concurrency & Latency Rules
* **Audio callback (`cpal`)** must be lock-free: push raw samples into a bounded ring buffer (`crossbeam-channel` or `ringbuf`)—never allocate or run inference inside the audio callback.
* **ASR & VAD** run on a dedicated CPU worker thread (`std::thread::spawn` or `tokio::task::spawn_blocking`) so they never starve the Tokio async runtime or UI event loop.
* **HUD RMS updates** are throttled to **30–60 Hz** (`~16–33 ms`) to keep IPC overhead near zero.

---

## 2. Coding-Agent Ownership Rules (`AGENTS.md` for Repo Root)
Use these strict boundaries so **Gemini Neon**, **Antigravity (Hydrogen)**, and **Codex (GPT-6 Luna)** never overwrite each other's work.

### Role & Folder Ownership
* **`[NEON]` (Gemini Chat — Architect & Tech Lead)**
  * **Owns:** `research/*.md`, `AGENTS.md`, memory budgets, cleanup rules, and architectural decisions.
  * **Rule:** Reviews blockers and updates specs before major refactors.
* **`[ANTIGRAVITY]` (Hydrogen — Lead Full-Stack, Desktop Shell & UI)**
  * **Owns:** `hud/`, `dashboard/`, `src-tauri/src/main.rs`, `src-tauri/src/hotkey/`, `src-tauri/src/injector/`, `src-tauri/tauri.conf.json`.
  * **Rule:** Builds the Tactile Command HUD, non-focusable Windows overlay flags, System Tray, Dashboard, and wires all Rust modules together. Always verify live with `cargo tauri dev`.
* **`[CODEX]` (GPT-6 Luna — Core Engine, Audio/AI Crates & Tests)**
  * **Owns:** `src-tauri/src/audio/`, `src-tauri/src/vad/`, `src-tauri/src/asr/`, `src-tauri/src/cleanup/`, `src-tauri/src/storage/`, and `tests/`.
  * **Rule:** Builds pure, isolated Rust modules with clean traits, zero UI coupling, and unit/benchmark tests for every module.

### Non-Negotiable Coding Rules for All Agents
1. **No Cloud Dependencies:** Never add paid APIs or require internet access for core dictation.
2. **Respect the 2–4 GB RAM Ceiling:** Never load two heavy AI models into RAM at the same time on `< 4 GB` machines. Always test memory usage.
3. **Never Steal Focus:** The HUD window must remain `WS_EX_NOACTIVATE` on Windows. Test auto-paste into Notepad and VS Code after any window change.
4. **Keep `hud/` Framework-Free:** Do not install React, Vue, or heavy npm packages into `hud/`. Pure HTML/CSS/Canvas2D only.
5. **Never Write Temp Audio Files to Disk:** Keep all 16kHz PCM audio strictly in RAM buffers.