<div align="center">
  <img src="assets/logo.png" alt="Crabb Logo" width="160" />

  # Crabb

  **100% Offline, Zero-Crate Native Windows Speech-to-Text Utility**

  [![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11-0078D6?style=flat-square)](#install-on-windows)
  [![Language](https://img.shields.io/badge/rust-zero%20external%20crates-DEA584?style=flat-square)](native/Cargo.toml)
  [![Runtime](https://img.shields.io/badge/inference-ONNX%20Runtime%20CPU-5C6BC0?style=flat-square)](#6-stage-offline-pipeline)
  [![Privacy](https://img.shields.io/badge/privacy-100%25%20offline-2C5A3E?style=flat-square)](#key-features)

  [Repository](https://github.com/Himanshub0/Crabbb) · [Releases](https://github.com/Himanshub0/Crabbb/releases) · [Architecture](crabb.md) · [Build from Source](#build-from-source) · [Copyright & License](#copyright--license)
</div>

---

## Overview

**Crabb** is a lightweight, privacy-first Windows dictation utility built in native Rust (`native/Cargo.toml`) directly against Win32 APIs, a floating typewriter HUD with mild radial screen blur, **Silero VAD**, and **Moonshine v2 (Tiny / Small / Medium INT8 ONNX)** running locally over `onnxruntime.dll` — with zero third-party Rust crates, zero cloud dependencies, and zero runtime network calls.

---

## What's New in Latest Update

- **Floating Typewriter HUD & Radial Screen Blur:** Pure white `Courier New` floating captions with character-by-character typewriter animation and a blinking `_` carriage cursor, paired with an instant background-thread center-to-border radial blur (`1%` subtle grain, zero input blocking).
- **Vintage Mechanical Typewriter Control Deck (`native/src/settings.rs`):** Enamel-chassis & cotton-paper UI with private in-memory font loading, beveled keycaps, carriage-ruler telemetry footer, and new tabs:
  - **History (`native/src/history.rs`):** Searchable local transcript history (up to 500 entries) with one-click copy.
  - **Scratchpad Desk (`scratchpad.md`):** Typewriter-ruled local pad with `INSERT LAST` and live dictation typewriter animation (`CARRIAGE: TYPING _`).
  - **Model Manager (`native/src/downloader.rs`):** Resumable WinHTTP + BCrypt SHA-256 downloads for **Moonshine v2 Tiny**, **Small**, and **Medium**, plus one-click `USE` / `DELETE` across discovered local models (with `for-tests-*` dummy stubs filtered out).
  - **Edit Mode & Optional BYOK Rewrite (`native/src/rewrite.rs`):** Voice-driven inline selection editing (`Ctrl+Shift+E`) with deterministic local transforms and optional BYOK OpenAI-compatible rewrite endpoint.
  - **PC Specs (`native/src/speccheck/mod.rs`) & Audio Cues (`native/src/sound.rs`):** Integrated system hardware/GPU inspection in Diagnostics and toggleable mechanical audio cues.
- **Transcription & Reliability Improvements:** Greedy decoder 1/2/3-token repetition-loop guard, 6-word overlap chunk merging, faster `420 ms` live partial cadence, key-release tail click trimming, Double-Tap `Right Alt` lock, Spoken Punctuation, and `Ctrl+Alt+V` modifier-release fixes.

---

## Install on Windows

Download `Crabb-Setup-0.1.0.exe` from the [Releases](https://github.com/Himanshub0/Crabbb/releases) tab and run it to install Crabb as a Windows app. The installer includes:

- Start Menu shortcut and optional Desktop shortcut
- Optional launch at Windows startup
- Bundled `onnxruntime.dll` + **Moonshine v2 Small** and **Silero VAD** models

---

## Key Features

- **100% Offline & Private:** All audio capture, voice activity detection, speech recognition, and text cleanup run locally on CPU. Zero audio touches disk unless diagnostic recording (`CRABB_DIAG=1`) is explicitly enabled.
- **Typewriter-Style Control Deck:** Built-in Win32 configuration window (`Crabb — Control Deck`) with tabs for **Engine & RAM**, **Audio & VAD**, **Controls & Safety**, **Words & Rules** (`vocab.txt`, `dictionary.txt`, `snippets.txt`), and **Diagnostics**.
- **Low-Memory Lifecycle:** Boots with ASR weights unloaded (`~26–45 MB` idle footprint), lazy-loads Moonshine asynchronously on hotkey press, and auto-unloads after inactivity (`CRABB_IDLE_UNLOAD_SECS`).
- **Floating Acrylic/GDI+ HUD:** Displays real-time audio levels and optional partial streaming words during dictation.
- **Safe Text Injection:** UI Automation password-field detection prevents accidental injection into password inputs, and **Lock Target Field** (`Ctrl+Alt+V` to paste again) protects against mid-speech focus changes.
- **Deterministic Post-Processing:** Strips filler words (`um`, `uh`, `er`, `ah`, `hmm`), collapses accidental stutters, removes noise tags, and applies custom vocabulary, dictionary replacements, and multi-word snippets.

---

## 6-Stage Offline Pipeline

1. **Audio Capture (`native/src/audio.rs`):** On-demand (or `CRABB_WARM_MIC=1` standby) WASAPI Shared Mode capture (`48 kHz` f32) with WinMM fallback into a lock-free `SpscRing` buffer.
2. **Resample & Pre-VAD Conditioning (`native/src/audio.rs`):** Blackman-Sinc resampling to `16 kHz` mono, `75 Hz` high-pass filter, and noise-floor-gated `StreamingAgc` (up to `6x` gain).
3. **Batched Silero VAD (`native/src/vad.rs`):** Runs `models/silero_vad.onnx` (`~2.2 MB`) across `96 ms` batches with `EnergyVadGate` fallback, rejecting brief key taps (`< 160 ms`) and splitting long dictations cleanly on pauses.
4. **Streaming ASR (`native/src/asr.rs`, `native/src/ort.rs`):** 5-graph incremental Moonshine v2 Small INT8 pipeline (`frontend`, `encoder_int8`, `adapter_int8`, `cross_kv_int8`, `decoder_kv_int8`) with per-token `Esc` cancellation.
5. **Deterministic Cleanup (`native/src/cleanup.rs`):** `RulePostProcessor` handles filler/tag removal, stutter collapsing, `dictionary.txt` / `snippets.txt` replacements, punctuation, and capitalization.
6. **Verified OS Injection (`native/src/injector.rs`, `native/src/main.rs`):** Hybrid Win32 `SendInput` Unicode typing / atomic clipboard-preserving `Ctrl+V` paste with immediate PCM buffer zeroing.

---

## Controls & Hotkeys

| Input | Action |
| --- | --- |
| **Hold `Right Alt`** | Hold-to-Talk dictation (finalizes on key-up) |
| **`Ctrl+Shift+Space`** | Toggle Hands-Free dictation |
| **`Ctrl+Alt+V`** | Paste Again (re-injects last transcript) |
| **`Esc`** (while dictating) | Cancel active utterance immediately |
| **Tray Right-Click** | Open Control Deck, Toggle Hands-Free, Paste Again, Copy Last, Test `jfk.wav`, Lock Target Field, Hide HUD, Quit |

---

## Configuration & Environment Variables

Settings can be managed visually in **Crabb — Control Deck** or overridden via environment variables:

| Variable | Description | Default |
| --- | --- | --- |
| `CRABB_IDLE_UNLOAD_SECS` | Seconds of inactivity before Moonshine ORT sessions unload (`0` disables) | `30` |
| `CRABB_WARM_MIC` | Set to `1` to keep WASAPI standby open with a `320 ms` pre-roll ring | `0` |
| `CRABB_LOCK_FOCUS` | Set to `1` to enable Original-Field Lock at startup | `0` |
| `CRABB_DIAG` | Set to `1` to enable local diagnostic WAV + `diag.jsonl` dumps under `%LOCALAPPDATA%\Crabb\diag\` | `0` |

Custom text rules are stored in `%LOCALAPPDATA%\Crabb\` and editable directly from the **Words & Rules** tab:
- `vocab.txt` — Custom vocabulary terms
- `dictionary.txt` — Word/phrase replacements (`trigger => replacement`)
- `snippets.txt` — Multi-word voice snippets (`trigger => replacement`)

---

## Build from Source

Compile `native\target\release\crabb.exe`, sync `onnxruntime.dll` and `models/`, and launch Crabb:

```bat
try-crabb.bat
```

To build the Windows installer (`dist\Crabb-Setup-0.1.0.exe`, requires Inno Setup 6):

```bat
build-installer.bat
```

### Test & Benchmark

```bat
cargo test --manifest-path native\Cargo.toml
python -m unittest -v
native\target\release\crabb.exe --bench <wav_truth_folder>
```

### Measured Release Baseline (`crabb.exe` + 6-Clip `--bench`, Ryzen 5 5600H CPU)

- **Startup Idle RAM (GUI + Tray + Silero VAD):** `45.45 MB` Working Set / `22.86 MB` Commit
- **Active Benchmark Peak RAM:** `382.0 MB` Peak Working Set / `367.1 MB` Peak Commit
- **Post-Unload Idle RAM (after `30 s` unload):** `41.7 MB` Working Set / `25.7 MB` Commit
- **Model Load Time (OS disk cache):** `1555.8 ms` initial / `1484.0 ms` warm reload
- **6-Clip Accuracy & Speed (`01_jfk` + 5 SAPI prompts):** `5.13%` aggregate WER (`4/78`), `578.0 ms` median release flush latency, `RTF = 0.328`

---

## Upcoming Features & Roadmap

From [goals.md](research/crabb_product_goals_master_feature_list.md), the next high-impact additions planned:

1. **Double-Tap Lock:** Release and tap `Right Alt` again within `260 ms` to latch into hands-free mode without cutting off audio.
2. **Spoken Punctuation:** Native rule-engine support for spoken formatting commands (*"new line"*, *"period"*, *"comma"*, *"question mark"*) in `cleanup.rs`.

**Cross-Platform Roadmap:** Bringing Crabb to **Android** and **Linux** next.

---

## Copyright & License

Copyright © 2026 **Himanshub0**. All rights reserved.

Official repository: [https://github.com/Himanshub0/Crabbb](https://github.com/Himanshub0/Crabbb)
