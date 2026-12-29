# Crabb — Development Roadmap (`roadmap.md`)

## v1.0 MVP — "Instant Local Dictation"
**Goal:** Hold hotkey → speak → release → clean text pastes into any Windows app in `< 400 ms` using `< 250 MB` RAM.

### Milestone 1: Shell, Tray & Tactile HUD
* [ ] `[ANTIGRAVITY]` Scaffold Tauri 2 project (`src-tauri/`, `hud/`, `dashboard/`) with single-instance lock.
* [ ] `[ANTIGRAVITY]` Build System Tray icon + native menu (`Open Dashboard`, `Pause`, `Quit`).
* [ ] `[ANTIGRAVITY]` Build Vanilla HTML/CSS/Canvas2D **Tactile Command HUD** (`hud/`) with all 5 states (Idle, Listening, Transcribing, Done, Error) and `WS_EX_NOACTIVATE` non-focusable flag.
* [ ] `[ANTIGRAVITY]` Implement Windows WebView2 `SetMemoryUsageTargetLevel(LOW)` when HUD is hidden.

### Milestone 2: Audio, VAD & Local ASR Engine
* [ ] `[CODEX]` Implement `cpal` 16 kHz mono audio capture + lock-free ring buffer + live RMS meter calculation (`src-tauri/src/audio/`).
* [ ] `[CODEX]` Integrate Silero VAD v5 (`ort`) to trim silence and reject `< 350 ms` accidental taps (`src-tauri/src/vad/`).
* [ ] `[CODEX]` Integrate **Moonshine v2** (`ort`) with `mmap` loading, partial streaming, and 120s idle auto-unload (`src-tauri/src/asr/`).
* [ ] `[CODEX]` Build Hugging Face HTTPS model downloader with SHA-256 verification and progress events (`src-tauri/src/storage/`).

### Milestone 3: Cleanup, Auto-Paste & Wiring
* [ ] `[CODEX]` Build Native Rust Rule Cleanup engine (filler word removal, spacing/punctuation tidy) + unit tests (`src-tauri/src/cleanup/`).
* [ ] `[ANTIGRAVITY]` Implement Global Hotkey listener (Hold `Right Alt` + `Esc` cancel) and 25 ms `rodio` audio cues (`src-tauri/src/hotkey/`).
* [ ] `[ANTIGRAVITY]` Implement Clipboard Snapshot → Write → `Ctrl+V` → 150ms Restore injector (`src-tauri/src/injector/`).
* [ ] `[ANTIGRAVITY]` Wire full pipeline end-to-end and verify latency + RAM on Windows (Notepad, Chrome, VS Code).

---

## v2.0 — "Power User & Polish"
**Goal:** Make Crabb customizable, multilingual, and smarter without breaking the 2–4 GB RAM budget.

* [ ] `[CODEX]` **SQLite History:** Store last 500 dictations with latency & duration metrics (`history.db`).
* [ ] `[CODEX]` **Custom Dictionary & Snippets:** `aho-corasick` fast replacer for custom names/jargon and voice triggers (e.g., *"my github"* → URL).
* [ ] `[CODEX]` **Multilingual Fallback:** Add `whisper.cpp` (`tiny`/`base`) toggle for Hindi, Hinglish, and 90+ languages.
* [ ] `[ANTIGRAVITY]` **Lazy React Dashboard:** Build the 4-tab Settings & History UI (`dashboard/`) that destroys its WebView completely on close.
* [ ] `[CODEX]` **Hardware Auto-Tiering:** Auto-detect system RAM (`sysinfo`) and configure Featherweight (2 GB) vs. Balanced (4 GB) profiles.
* [ ] `[CODEX]` **Optional Local LLM Mode (4 GB+):** Add `llama.cpp` + `Gemma 3 270M Q4_K_M` for tone modes (`CODE`, `PROSE`, `EMAIL`) with strict 512-token context cap and 60s auto-unload.
* [ ] `[ANTIGRAVITY]` **Windows Installer & Auto-Start:** Package `Crabb_Setup.exe` via Tauri NSIS + optional launch-at-login toggle.