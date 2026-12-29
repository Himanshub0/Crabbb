# Crabb — Product Goals & Master Feature List (`goals.md`)

## 1. Core Vision & Non-Negotiable Goals
**Crabb** is a blazing-fast, local-first, privacy-respecting voice-to-text desktop daemon for Windows. Inspired by the ergonomic brilliance of **Notype**, Crabb is engineered from the ground up in **Rust + Tauri 2 (Zero-Idle)** to run flawlessly on **2–4 GB RAM** machines without requiring any cloud API keys, subscriptions, or heavy background bloat.

### Hard Performance & Quality Targets
* **Speed:** `< 400 ms` total perceived latency from key-release to text landing at the cursor (with live streaming words appearing *while* speaking).
* **Memory:** `< 250 MB` active RAM on 2 GB machines (`< 45 MB` idle after auto-unload).
* **Zero-Cost & Offline-First:** 100% functional out of the box with zero API keys, zero accounts, and zero telemetry.
* **Goated UX:** A custom **Tactile Command HUD** (matte obsidian + signal orange dot-matrix) that never steals window focus.

---

## 2. Master Feature List

### A. Dictation & Shortcut Ergonomics
* **Hold-to-Talk (Push-to-Talk):** Hold global hotkey (default: `Right Alt` or `Ctrl + Shift + Space`) to speak; release to instantly transcribe and inject.
* **Tap-to-Toggle (Hands-Free):** Dedicated toggle shortcut (`Ctrl + Alt + Space`) for long-form dictation.
* **Double-Tap Lock (Notype-Inspired):** Release and tap the Hold-to-Talk key again within `260 ms` to seamlessly latch into hands-free mode without cutting off audio.
* **Instant Cancel:** Press `Escape` while recording or processing to abort cleanly without pasting anything.
* **Per-Shortcut Mode Binding:**
  * *Polished Mode (Default):* Strips fillers ("um", "uh", "like"), fixes spacing/punctuation, and applies snippets.
  * *Raw / Verbatim Mode:* Preserves exact spoken words (ideal for terminal commands, code variables, or exact quotes).
* **Paste Again (`Ctrl + Alt + V`):** Instantly re-injects the most recent transcript if you switched windows too early or a target field rejected focus.

### B. Local-First AI & Speech Engine
* **Built-In Streaming Local ASR:**
  * **English Default:** **Moonshine v2** (`tiny` / `small` INT8 ONNX) for sub-200 ms CPU streaming with zero 30-second padding.
  * **Multilingual Fallback:** **`whisper.cpp`** (`tiny` / `base` GGML) for Hindi, Hinglish, and 90+ languages offline.
  * **Pro Tier (8 GB+ RAM Auto-Unlock):** Optional **NVIDIA Parakeet TDT 0.6B v3** (INT8 ONNX) for top-tier English/European accuracy.
* **Silero VAD v5 Gate:** Ultra-fast ONNX Voice Activity Detection trims leading/trailing silence and automatically discards accidental hotkey taps (`< 350 ms` of speech).
* **Hardware RAM Auto-Tiering:** Automatically detects system RAM on first launch (`sysinfo`) and configures the safest profile:
  * *Tier 1 (2 GB — Featherweight):* Moonshine Tiny + Rust Rule Cleanup (Local LLM disabled).
  * *Tier 2 (4 GB — Balanced):* Moonshine Small + Rust Rule Cleanup + optional on-demand local LLM.
  * *Tier 3 (8 GB+ — Pro):* Parakeet / Moonshine Medium + optional local LLM.
* **Smart Memory Lifecycle:** `mmap` model loading + automatic **120-second idle unload** so Crabb drops to `~40 MB` RAM when you aren't dictating.
* **Zero-Cost Model Manager:** One-click HTTPS downloads straight from Hugging Face with progress bars, resume support, and SHA-256 verification.

### C. Smart Text Injection & Windows Safety Rails
* **Hybrid Native Injection (Clipboard-Safe):**
  * Uses **Win32 `SendInput` Unicode injection** for short phrases so your clipboard is never touched or overwritten.
  * Automatically falls back to **Clipboard Snapshot → Write → `Ctrl+V` → 150ms Restore** for long multi-line text or stubborn Electron apps (VS Code, Discord, Slack).
* **Password-Field Guard (Windows UI Automation):** Queries the focused OS control before injecting; automatically blocks auto-injection if the cursor is inside a password field.
* **Original-Field Lock (Opt-In):** Tracks the window/control handle where dictation started. If you Alt+Tab mid-processing, Crabb refuses to dump text into the wrong app and holds it ready for `Paste Again`.

### D. Text Cleanup, Vocabulary & Edit Mode
* **Native Rust Rule Engine (`< 2 ms`):** Instant, zero-AI filler removal, smart spacing, capitalization fixes, and spoken punctuation (*"new line"*, *"period"*).
* **Custom Vocabulary:** User-defined word list (project names, Indian names, tech terms like `Tauri`, `cpal`, `ONNX`) injected into ASR/cleanup so jargon spells right on the first try.
* **Voice Snippets / Triggers:** Map short spoken phrases to full expansions (e.g., say *"my github"* → pastes your profile URL; *"standup template"* → pastes formatted bullets).
* **In-Place "Edit Mode" (Highlight & Command):** Highlight text in *any* app, trigger Edit Mode, and speak a command (*"make this shorter"*, *"turn into bullet points"*, *"fix grammar"*). Verifies the selection hasn't changed before replacing.
* **Optional BYOK / Local LLM Slot (For Edit Mode & Heavy Rewrites):**
  * **Local:** Optional `llama.cpp` (`Gemma 3 270M Q4`, 512-token cap, 60s auto-unload) on 4 GB+ machines.
  * **Cloud BYOK (Opt-In):** OpenAI-compatible endpoint slot (e.g., Groq free tier or local Ollama) strictly for users who want heavy AI rewriting without local RAM cost.

### E. Tactile Command HUD & UI Surfaces
* **Floating Command HUD (Vanilla HTML/CSS/Canvas2D, `< 15 KB`):**
  * Matte obsidian (`#0B0B0D`) with 1px hairline border and Signal Orange (`#FF4D00`) accents.
  * **7-column dot-matrix LED meter** reacting in real time to mic RMS volume.
  * **Live streaming partial transcript** + monospace telemetry badge (`REC 00:04`, `148ms · LOCAL`).
  * Strictly non-focusable (`WS_EX_NOACTIVATE`) and drops WebView2 to `LOW` memory mode when hidden.
* **Instant Tactile Audio Cues:** 25 ms muted mechanical *thock* on keydown and soft release click on keyup played directly from RAM via `rodio` (0 ms perceived lag, toggleable).
* **Built-In Scratchpad Desk (Notype-Inspired):** A clean, distraction-free local writing pad inside the Dashboard for long voice brain-dumps, notes, and drafts.
* **Lazy-Loaded Settings & History Dashboard (React + Tailwind):**
  * **Destroyed completely on close** (0 MB idle UI RAM).
  * **History Tab:** Searchable SQLite log of the last 500 dictations with timestamps, latency badges, and 1-click copy.
  * **Models & RAM Tab:** Live RAM usage gauge (`164 MB / 4.0 GB`) and 1-click model management.
  * **Dictionary & Snippets Tab:** Fast CRUD editor for custom words and triggers.
  * **Preferences Tab:** Hotkey recorder, mic selector, sound toggles, and Launch at Windows Startup.
* **System Tray Daemon:** Always-on monochrome tray icon with quick model switching, mic selection, RAM profile indicator, Pause Hotkey, and Quit.

### F. Privacy & Security Guarantees
* **In-RAM Audio Only:** Raw microphone audio is kept strictly in memory ring buffers—never written to temporary `.wav` files on disk.
* **Zero Telemetry:** No analytics, no crash-report uploads, no background network pings (network is only used when the user explicitly clicks "Download Model" or enables BYOK).
* **Secure Secret Storage:** Any optional BYOK API keys are stored exclusively in **Windows Credential Manager**, never in plaintext config files.
* **Opt-In Context Capture:** Reading surrounding text from the active app for better accuracy is strictly **OFF by default**.