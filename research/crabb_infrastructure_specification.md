# Crabb — Infrastructure & Runtime Specification (`infra.md`)

## 1. Local-Only Architecture
Crabb is a **100% local, zero-cloud, offline-first** voice-to-text daemon built for Windows machines with **2–4 GB RAM**. No audio or text ever leaves the device.

### End-to-End Data Flow
```text
[Global Hotkey Down (rdev / global-hotkey)]
        │
        ├──► (0 ms) Play 25ms tactile audio cue (rodio, in-memory WAV)
        ├──► (0 ms) Wake Vanilla HUD (WS_EX_NOACTIVATE, no focus steal)
        └──► (0 ms) Start Ring Buffer Mic Capture (cpal, 16kHz Mono f32)
                        │
                        ▼
             [Silero VAD (ONNX, 30ms frames)]
             • Trims leading/trailing silence
             • Discards accidental taps (< 350ms speech)
                        │
                        ▼
        [Local ASR Engine (Moonshine v2 ONNX / whisper.cpp)]
        • Streams partial transcripts to HUD while speaking (Moonshine)
        • Finalizes transcript immediately on Hotkey Up
                        │
                        ▼
        [Text Cleanup Engine (Rust Rule Engine)]
        • Strips fillers ("um", "uh", "like", "you know")
        • Applies custom dictionary & snippet expansions
        • (Optional 4GB+ Mode) Local LLM rewrite via llama.cpp
                        │
                        ▼
             [OS Injector (arboard + enigo)]
             1. Snapshot current clipboard (text/image metadata)
             2. Write cleaned transcript to clipboard
             3. Simulate Ctrl+V into active window
             4. Wait 150ms → Restore original clipboard
             5. Hide HUD & drop WebView2 to LOW memory mode
```

---

## 2. Repository & Runtime Folder Layout

### Source Repository Layout
```text
crabb/
├── AGENTS.md                   # Repo-wide AI agent rules (symlink/copy of agents.md rules)
├── research/                   # Architecture & design specs (infra, look, tech, agents, roadmap)
├── src-tauri/                  # Rust core (Tauri 2)
│   ├── src/
│   │   ├── main.rs             # Entry point, single-instance lock, tray setup
│   │   ├── audio/              # cpal capture, resampling to 16kHz, ring buffer
│   │   ├── vad/                # Silero VAD ONNX wrapper
│   │   ├── asr/                # Moonshine v2 ONNX + whisper.cpp fallback + mmap manager
│   │   ├── cleanup/            # Rust regex/filler engine + dictionary + optional llama.cpp
│   │   ├── injector/           # Clipboard save/restore + Ctrl+V simulation
│   │   ├── hotkey/             # Global push-to-talk & toggle listener
│   │   └── storage/            # SQLite history + TOML config + hardware RAM tier detector
│   ├── Cargo.toml
│   └── tauri.conf.json
├── hud/                        # Ultra-light Vanilla HTML/CSS/Canvas2D Voice HUD (< 15 KB)
│   ├── index.html
│   ├── hud.css
│   └── hud.js
├── dashboard/                  # Lazy-loaded React + Tailwind Settings & History UI
│   └── src/                    # Destroyed completely on window close (0 MB idle RAM)
└── tests/                      # Unit tests, audio fixtures, and RAM benchmark harnesses
```

### Windows Runtime Paths (`%APPDATA%` & `%LOCALAPPDATA%`)
* **Config & User Data:** `%APPDATA%\Crabb\`
  * `config.toml` — Hotkeys, active model, RAM profile, audio device, toggles.
  * `dictionary.json` — Custom vocabulary & voice snippets.
  * `history.db` — Local SQLite database (WAL mode, auto-pruned to last 500 entries).
* **Downloaded AI Models:** `%LOCALAPPDATA%\Crabb\models\`
  * `vad/silero_vad.onnx` (~2 MB)
  * `asr/moonshine-tiny-en/` (~34 MB)
  * `asr/moonshine-small-en/` (~123 MB)
  * `asr/ggml-tiny.bin` (~75 MB, optional multilingual fallback)
* **Logs:** `%LOCALAPPDATA%\Crabb\logs\crabb.log` (rotating daily, max 3 files × 2 MB).

---

## 3. Memory Lifecycle & 2–4 GB RAM Protection
1. **Hardware Auto-Detect on First Launch (`sysinfo` crate):**
   * **Tier 1 (`< 4 GB RAM` — Featherweight):** Locks ASR to `Moonshine Tiny` (~80 MB runtime), Rust Rule Cleanup only, disables local LLM.
   * **Tier 2 (`4–8 GB RAM` — Balanced):** Defaults to `Moonshine Small` (~180 MB runtime), Rust Rule Cleanup, allows optional `Gemma 3 270M Q4` on demand.
   * **Tier 3 (`> 8 GB RAM` — Pro):** Unlocks `Moonshine Medium` / `whisper.cpp base` + local LLM.
2. **Idle Auto-Unload:** If unused for **120 seconds** (configurable), ASR weights are dropped from active heap; `mmap` allows near-instant reload on next hotkey press.
3. **Zero-Idle UI:** The React Dashboard WebView is **destroyed** (not hidden) on close. The Vanilla HUD WebView calls Windows `SetMemoryUsageTargetLevel(LOW)` whenever hidden.

---

## 4. Windows Packaging, Auto-Start & Zero-Cost Model Downloads
* **Installer:** Tauri NSIS installer (`Crabb_Setup.exe`, ~8–12 MB). Uses Windows built-in WebView2 runtime—no Chromium bundled.
* **Single Instance:** Enforced via `tauri-plugin-single-instance` so launching twice focuses the tray/dashboard instead of spawning a second daemon.
* **Auto-Start:** Managed via `tauri-plugin-autostart` (writes to `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`). Disabled by default; toggled in Settings.
* **Zero-Cost Model Downloads:**
  * Models are **not** bundled in the installer to keep the binary tiny.
  * On first launch, Crabb downloads directly from **Hugging Face CDN** over HTTPS using Rust `reqwest` with streaming progress + SHA-256 checksum verification + resume support.
  * No API keys, no accounts, $0 hosting cost.