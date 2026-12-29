# Agent 12 — Implementation Feasibility & Project Planning (Project Crabb)

> **Scope:** Research-only feasibility assessment and execution plan for **Project Crabb**, an offline-first, privacy-first Windows desktop AI voice dictation app (inspired by Wispr Flow). Built around a Rust + Tauri 2 desktop shell, local audio capture + VAD, local ASR (`whisper.cpp` / ONNX / Parakeet), optional local LLM cleanup, and OS-level text injection.

---

## 1. MVP Definition

**Goal of MVP (End of Phase 2):** A reliable, daily-driver Windows desktop dictation app that works **100% offline by default**, activates via a global push-to-talk hotkey, transcribes English (and baseline Hinglish) locally, and injects clean text into the active window with a minimal floating recording pill and system tray.

### In Scope (MVP)
- **Trigger:** Global push-to-talk hotkey (hold-to-talk) and toggle mode (`Ctrl+Shift+Space` configurable).
- **Audio & VAD:** 16 kHz mono PCM capture (`cpal`), ring buffer, local VAD (`silero-vad` / WebRTC VAD) to trim leading/trailing silence.
- **Offline ASR:** Bundled/downloaded local quantized model (`whisper.cpp` via `whisper-rs` or `sherpa-onnx`), starting with `base.en` / `small` / `large-v3-turbo` (selectable by hardware tier).
- **Text Injection:** Active-window insertion via clipboard paste (`Ctrl+V` / `SendInput`) with clipboard save/restore and timing guard; graceful fallback toast if injection fails.
- **UI:** Minimal floating recording pill (idle/listening/transcribing/error states), system tray icon, lightweight settings window (hotkey, mic, model, theme).
- **Privacy Baseline:** Zero network upload by default, RAM-only audio buffer (no raw audio persisted to disk), SHA-256 verification of downloaded models.

### Out of Scope (MVP — Deferred to Phase 3/4)
- Streaming real-time partial transcripts inside target apps.
- Always-on wake word / hands-free continuous listening.
- Local LLM context-aware rewriting, tone adaptation, and app-specific prompt templates.
- Personal dictionary, snippet expansion, and voice commands ("delete last sentence", "open Slack").
- Cloud BYOK fallback APIs, macOS/Linux ports, auto-updater, code-signing/EV cert, and enterprise MDM.

---

## 2. Phased Implementation Plan

| Phase | Name | Primary Objective | Key Deliverables | Exit Criteria | Est. Effort (1 dev) |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Phase 1** | **Functional Prototype** | Prove the core audio → ASR → inject loop works reliably on Windows. | CLI/headless Rust binary; `cpal` mic capture; Silero VAD; `whisper.cpp` (CPU) batch inference; `arboard` + `SendInput` paste; hardcoded hotkey. | End-to-end push-to-talk dictation into Notepad, Chrome, and VS Code with < 2.0 s latency on a 5 s utterance (mid-range laptop). | **2–3 weeks** |
| **Phase 2** | **Usable Desktop App (MVP)** | Ship a daily-driver GUI app with safe defaults and model management. | Tauri 2 shell; floating recording pill; system tray; settings UI (hotkey, mic, model picker, light/dark theme); first-run model downloader with SHA-256 check; clipboard save/restore + terminal paste handling; local SQLite history (opt-in/encrypted); crash-safe logging (no PII). | 7 consecutive days of personal dogfooding without crashes; clean install on a fresh Windows 10/11 VM; works offline with airplane mode enabled. | **4–6 weeks** |
| **Phase 3** | **Intelligent Voice Assistant** | Differentiate on quality, Hinglish accuracy, and context-aware cleanup. | Optional local LLM post-processing (`llama.cpp` / small 1B–3B quantized GGUF) for filler removal, self-correction, punctuation, and tone adaptation; active-window/app detection (UI Automation / `GetForegroundWindow`); personal dictionary & snippets; Hinglish Romanization/normalization pipeline; optional GPU acceleration (CUDA / Vulkan / DirectML). | Measurable reduction in manual edits on 100-utterance English + Hinglish benchmark; < 1.2 s end-to-end latency on GPU, < 2.5 s on CPU with cleanup enabled. | **5–8 weeks** |
| **Phase 4** | **Production Release** | Harden security, compatibility, distribution, and observability. | Installer (NSIS/MSI via Tauri bundler); Authenticode code signing (reduce SmartScreen warnings); opt-in auto-updater; automated CI regression suite (audio fixtures + injection smoke tests); accessibility audit (keyboard nav, reduced motion, WCAG contrast); documentation & privacy whitepaper; optional macOS feasibility spike. | Zero P0/P1 bugs; < 1% crash rate in closed beta (20+ users across hardware matrix); signed installer passes Windows Defender/SmartScreen clean. | **4–6 weeks** |

**Total Estimated Solo-Dev Timeline:** ~15–23 weeks to Phase 4 production release (MVP usable at **~6–9 weeks**).

---

## 3. Technical Dependencies & Critical Path

```mermaid
flowchart LR
    A["Audio Capture (cpal)"] --> B["VAD & Ring Buffer"]
    B --> C["Local ASR Engine (whisper.cpp / sherpa-onnx)"]
    C --> D["Post-Processing / Hinglish Normalization"]
    D --> E["Text Injection (Clipboard + SendInput)"]
    F["Global Hotkey Hook"] --> A
    G["Model Download + SHA-256"] --> C
    E --> H["Tauri 2 UI (Pill + Tray + Settings)"]
    I["Active App Context + UIPI Detection"] --> E
    I --> D
    J["Optional Local LLM (llama.cpp)"] --> D
```

### Critical Path
The longest unparallelizable chain is:
1. **Reliable Audio Capture + VAD** (device switching, sample-rate resampling to 16 kHz, Bluetooth headset quirks).
2. **Local ASR Integration & Packaging** (compiling `whisper.cpp` / C++ toolchains cleanly on Windows MSVC, model quantization selection, CPU AVX2/fallback builds).
3. **Text Injection Engine** (handling Electron apps, browsers, terminals, clipboard timing races, and UIPI detection).
4. **Hinglish & Local LLM Co-residency** (fitting ASR + LLM into 8–16 GB RAM without blowing latency budgets).

### Key External Dependencies
- **Build Toolchain:** Rust (stable MSVC), CMake, LLVM/Clang (for `whisper-rs` / `bindgen`), Node.js/WebView2 (Tauri 2).
- **Runtime:** Microsoft Edge WebView2 (preinstalled on Windows 11; bundled bootstrapper needed for older Windows 10), Visual C++ Redistributable.
- **Models:** Quantized Whisper GGML/GGUF or ONNX weights (e.g., `base`, `small`, `large-v3-turbo` Q5_K_M), Silero VAD ONNX (~2 MB), optional 1B–3B instruct GGUF.

---

## 4. Engineering Risks & Realistic Mitigations

| Risk Area | Severity | Reality Check | Mitigation |
| :--- | :--- | :--- | :--- |
| **Windows UIPI & Elevated Apps** | **High** | Under User Interface Privilege Isolation (UIPI), a standard (medium-IL) app **cannot** send `SendInput` keystrokes or `WM_PASTE` to an elevated (high-IL) window (Admin PowerShell, CMD, Task Manager, elevated VS Code). It fails silently. | Detect target process integrity level via `OpenProcessToken` / `GetTokenInformation`. When targeting an elevated app, show a brief non-blocking pill notice ("Admin window — copied to clipboard; press Ctrl+V"). Do **not** force the whole app to run as Administrator (security anti-pattern and breaks drag-and-drop/browser links). Document an optional elevated-helper/UIAccess signed binary path for Phase 4. |
| **Terminals & Raw Input Apps** | **High** | Windows Terminal, PowerShell, CMD, WSL, and Vim/tmux often treat `Ctrl+V` differently (some need `Shift+Insert`, some trigger paste-bracket warnings, and embedded `\n` executes commands accidentally!). | Maintain a small app-profile allowlist (`wt.exe`, `powershell.exe`, `pwsh.exe`, `cmd.exe`, `ConEmu`, `alacritty`). In terminals: strip trailing newlines by default, sanitize stray `\r\n`, optionally send `Shift+Insert` or `Ctrl+Shift+V` where configured, and provide a "paste safely" toggle. |
| **Hinglish / Code-Switching** | **High** | Off-the-shelf Whisper models frequently mis-transcribe Hindi-English code-switched speech: either translating Hindi into English, outputting mixed Devanagari + Latin script inconsistently, or dropping technical English terms. Small CPU models (`base`/`small`) perform significantly worse on Hinglish than `large-v3-turbo`. | Pin language/prompt hints (`initial_prompt`) toward Romanized Hinglish or explicit English/Hindi mode toggle; offer `small` as CPU floor and recommend `large-v3-turbo` (Q5) on GPU/modern CPU; build a real Hinglish test fixture set early; allow Phase 3 LLM cleanup to normalize Devanagari→Romanized Hinglish if desired. |
| **CPU-Only Performance & Thermals** | **High** | On older 4-core/8-GB laptops without a discrete GPU, `large-v3` is unusable (10–30 s per utterance). Even `small` can thermal-throttle during sustained dictation. Running Whisper + a 3B LLM concurrently will cause RAM swapping on 8 GB systems. | Auto-detect CPU cores, AVX2 support, RAM, and GPU at first run to recommend a safe default model tier (`tiny`/`base` for low-end, `small` for mid-range CPU, `large-v3-turbo` for GPU). Never auto-load the local LLM on ≤ 8 GB RAM; keep LLM strictly opt-in and unload idle models after a configurable timeout. |
| **Clipboard Races & History Managers** | **Medium** | Restoring the clipboard immediately after `SendInput(Ctrl+V)` often overwrites the dictated text *before* slow Electron apps (Slack, Discord, Teams) read it. Dictated text also pollutes Windows Clipboard History (`Win+V`) and third-party managers. | Wait 120–250 ms (configurable per-app) before restoring clipboard. Set Windows exclusion formats (`ExcludeClipboardContentFromMonitorProcessing`, `CanIncludeInClipboardHistory = 0`, `CanUploadToCloudClipboard = 0`) when pasting. |
| **Global Hotkey Conflicts & Stuck Keys** | **Medium** | `RegisterHotKey` cannot distinguish hold vs release reliably and cannot easily bind modifier-only keys (e.g., Right Alt / Fn). Low-level hooks (`WH_KEYBOARD_LL`) can lag under heavy CPU load or get flagged by game anti-cheat software. | Use `RegisterHotKey` for simple toggle combos in MVP; carefully evaluate `WH_KEYBOARD_LL` for push-to-talk with a dedicated lightweight message thread and key-up watchdog timer so modifiers never get stuck. |
| **Antivirus / SmartScreen Warnings** | **Medium** | Unsigned Rust/Tauri installers that inject keystrokes and install keyboard hooks look heuristically similar to keyloggers to Windows Defender and SmartScreen. | Budget for EV/OV Authenticode code signing before public Phase 4 release; submit false-positive reports to Microsoft Defender Security Intelligence if flagged; keep hook logic minimal and transparent (OSS-auditable). |

---

## 5. Performance Targets

| Metric | Target (GPU / Modern Desktop) | Target (Mid-Range CPU Laptop) | Target (Low-End CPU, 8 GB RAM) |
| :--- | :--- | :--- | :--- |
| **End-to-End Latency** (5 s speech → inserted text, no LLM) | **< 400–700 ms** | **< 1.2–2.0 s** | **< 2.5–4.0 s** (`base` model) |
| **End-to-End Latency** (with local LLM cleanup) | **< 900–1,400 ms** | **< 2.5–4.0 s** | Disabled by default |
| **Cold Start (App Launch → Ready)** | < 1.5 s | < 2.5 s | < 3.5 s |
| **Idle RAM (Model Unloaded / Loaded)** | < 80 MB / 0.8–2.0 GB | < 80 MB / 0.4–1.0 GB | < 80 MB / 0.2–0.5 GB |
| **Idle CPU Usage** | < 1% | < 1% | < 1% |
| **Installer Size (without models)** | < 25 MB | < 25 MB | < 25 MB |
| **English Dictation WER (clean mic)** | < 5–7% | < 8–10% | < 12–15% |
| **Hinglish Usability (subjective edit rate)** | < 15% minor edits | < 25% minor edits | Best-effort (recommend `small`+) |

---

## 6. Hardware & Environment Testing Matrix

| Tier | Representative Hardware | OS | Purpose |
| :--- | :--- | :--- | :--- |
| **Low-End CPU** | Intel i5-8250U / Ryzen 3, 4 cores, 8 GB RAM, integrated GPU | Windows 10 22H2 | Worst-case latency, RAM limit, model fallback behavior |
| **Mid-Range Laptop** | Intel i5-1240P / Ryzen 5 5600U, 16 GB RAM, iGPU | Windows 11 23H2/24H2 | Primary target for typical offline user |
| **Modern Desktop (NVIDIA)** | 8+ core CPU, 32 GB RAM, RTX 3060/4060 | Windows 11 | CUDA acceleration, `large-v3-turbo` + local LLM co-residency |
| **AMD / Intel iGPU** | Ryzen 7 7840U / Core Ultra, 16 GB RAM | Windows 11 | Vulkan / DirectML acceleration validation |
| **Fresh VM** | Clean Hyper-V / VirtualBox Win 10 & Win 11 | Win 10 / 11 | WebView2 bootstrapper, VC++ redist, first-run model download |
| **Audio Peripherals** | Built-in laptop mic, USB condenser, Bluetooth headset (HFP/A2DP switch) | Win 11 | Sample-rate mismatch, disconnect/reconnect recovery |
| **Display Setup** | Single 1080p (100%), dual-monitor mixed DPI (125% + 150%) | Win 11 | Floating pill positioning and multi-monitor focus tracking |

---

## 7. Testing Strategy

1. **Unit Tests (`cargo test`):** Audio resampling, ring buffer overflow/underflow, VAD chunking, Hinglish text normalization, config serialization, SHA-256 verification.
2. **Offline Audio Fixture Regression Suite:** Curated `.wav` corpus (30–50 clips) covering clean English, fast speech, filler words ("um/uh"), Hinglish code-switching, background fan/cafe noise, and silence-only clips (ensure no Whisper hallucinations like "Thank you for watching").
3. **Target-App Injection Matrix (Manual + Automated Smoke):** Notepad, Chrome/Edge textareas, Slack/Discord/Teams (Electron), VS Code editor, VS Code integrated terminal, Windows Terminal (PowerShell/CMD), elevated Admin PowerShell (verify UIPI fallback message), password manager fields (verify block/skip behavior).
4. **Soak & Memory Tests:** 100 consecutive push-to-talk cycles verifying zero handle leaks, stable RAM after idle unload, and clean clipboard restoration.
5. **Security & Privacy Checks:** Verify via Wireshark/Windows Firewall that **zero outbound packets** are sent during normal dictation when offline mode is active.

---

## 8. Complexity Estimates & Key Milestones

| Workstream | Complexity | Est. Effort | Primary Risk |
| :--- | :--- | :--- | :--- |
| Audio capture + resampling + VAD | Medium | 1.5–2 weeks | Bluetooth mic switching |
| Local ASR integration (`whisper-rs` / ONNX) | High | 2–3 weeks | MSVC/CMake build quirks, GPU backends |
| Global hotkey + floating pill + tray (Tauri 2) | Medium | 2–3 weeks | Focus stealing, DPI scaling, stuck keys |
| Text injection + clipboard guard + terminal rules | High | 2–3 weeks | UIPI, Electron timing, clipboard history |
| Model downloader + SHA-256 + hardware profiler | Low–Medium | 1–1.5 weeks | Interrupted downloads, disk space |
| Local LLM cleanup + context awareness (Phase 3) | High | 3–5 weeks | RAM pressure, latency spikes |
| Hinglish normalization & eval suite (Phase 3) | High | 2–3 weeks | Script mixing, model limits |
| Packaging, signing, CI, beta hardening (Phase 4) | Medium–High | 4–6 weeks | Defender false positives, SmartScreen |

### Key Milestones
- **M1 — Walking Skeleton (Week 3):** CLI prototype transcribes mic audio locally and pastes into Notepad/Chrome/VS Code.
- **M2 — Dogfoodable MVP (Week 8–9):** Tauri 2 desktop app with floating pill, tray, settings, model download, and offline-by-default privacy.
- **M3 — Smart Dictation Beta (Week 15–17):** Optional local LLM cleanup, Hinglish tuning, app-aware rules, personal dictionary.
- **M4 — Public v1.0 Release (Week 19–23):** Signed installer, clean hardware-matrix pass, automated regression suite, < 1% crash rate.
