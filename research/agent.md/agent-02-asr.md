# Agent 02 — Speech Recognition & ASR Research (Project Crabb)

> **Scope:** Research-only evaluation of free, open-source, offline-first ASR engines and model families for Project Crabb (Windows desktop alternative to Wispr Flow). All metrics are from official repositories, model cards, and published benchmarks. No benchmarks were fabricated; gaps requiring local Windows measurement are called out explicitly.

## 1. Executive Summary

For an offline-first Windows desktop dictation app targeting ordinary laptops (CPU-only and mid-range GPUs) with strong **English, Indian English, and Hinglish** requirements:

1. **Best single-binary C++ runtime (CPU-only & cross-vendor GPU):** [`whisper.cpp`](https://github.com/ggml-org/whisper.cpp) (MIT) with `Q5_0` / `Q8_0` quantized Whisper models (`small`, `base`, or `large-v3-turbo` on stronger hardware). Zero Python dependency, native MSVC/CMake builds, AVX/AVX2/AVX512 CPU paths, plus CUDA, Vulkan, and OpenVINO backends.
2. **Fastest Whisper inference (Python/CTranslate2):** [`faster-whisper`](https://github.com/SYSTRAN/faster-whisper) (MIT) — up to ~4× faster than reference OpenAI Whisper with `int8` quantization cutting RAM/VRAM substantially while preserving identical Whisper weights.
3. **Strongest English-first / ultra-fast alternative (when Hinglish is not required):** **NVIDIA Parakeet TDT 0.6B (`v2`/`v3`)** (CC BY 4.0) via [`sherpa-onnx`](https://github.com/k2-fsa/sherpa-onnx) (Apache 2.0). Very high RTFx and low WER on English; `v3` covers 25 **European** languages (no Hindi/Hinglish).
4. **Best native streaming toolkit:** [`sherpa-onnx`](https://github.com/k2-fsa/sherpa-onnx) (Apache 2.0) with pre-built Windows x64/x86/ARM64 binaries and bindings (C++, C, C#, Python, Go, Java). Supports both streaming (Zipformer) and non-streaming (SenseVoice, Parakeet) plus Silero VAD.

---

## 2. Comparison Matrix

| Engine / Model | License | Model Size (approx.) | Accuracy / WER Notes | Speed / Latency Notes | RAM / VRAM Notes | CPU / GPU Accel (Windows) | Native Streaming | Multilingual | Hinglish & Indian English | Offline |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **whisper.cpp** (`ggml-org/whisper.cpp`) | MIT | Tiny ~75 MB, Base ~142 MB, Small ~466 MB, Medium ~1.5 GB, Large-v3 ~3.0 GB, Turbo ~1.6 GB (unquantized; smaller w/ `Q4_0`/`Q5_0`/`Q8_0`) | Matches OpenAI Whisper weights; minimal degradation at `Q5_0`/`Q8_0` | Fast C/C++ `ggml` inference; near-realtime on CPU for `base`/`small` | Very low footprint with quantization (exact RAM depends on model & ctx) | CPU (AVX/AVX2/AVX512/FMA), CUDA, Vulkan, OpenVINO | Chunked/VAD-driven (not natively causal streaming) | Yes (99+ langs; `.en` variants English-only) | **Strong** on `small`/`medium`/`large-v3-turbo` (handles Indian accents & Hindi/English code-switching better than Kaldi/European-only models) | Yes |
| **faster-whisper** (`SYSTRAN/faster-whisper`, CTranslate2) | MIT | Same OpenAI Whisper weights (`tiny`–`large-v3`, `turbo`) | Identical WER to OpenAI Whisper (same weights) | Official benchmark (13 min audio, beam=5): GPU RTX 3070 Ti `large-v2` `int8` **59s** (vs 2m23s PyTorch `fp16`); `batch_size=8` **16s**. CPU i7-12700K `small` `int8` **1m42s** (vs 6m58s PyTorch `fp32`) | GPU `large-v2` `int8`: **2,926 MB** VRAM (vs 4,708 MB PyTorch `fp16`). CPU `small` `int8`: **1,477 MB** RAM (vs 2,335 MB `fp32`) | CPU (INT8/FP32) & NVIDIA CUDA (FP16/INT8) | Chunked/VAD-driven | Yes (99+ langs) | **Strong** (same Whisper backbone; `large-v3-turbo` recommended if HW allows) | Yes |
| **OpenAI Whisper (PyTorch ref.)** | MIT | Same as above (~75 MB – 3.0 GB) | Reference baseline | Slowest (see `faster-whisper` comparison above) | Highest (e.g., 4,708 MB VRAM for `large-v2` `fp16`, 2,335 MB RAM for `small` `fp32`) | CPU / CUDA (PyTorch) | No (30s window) | Yes (99+ langs) | **Strong** (reference quality) | Yes |
| **Whisper Large-v3-Turbo** (`~809M`) | MIT | ~1.6 GB unquantized (smaller quantized) | Near `large-v2`/`large-v3` accuracy; decoder pruned from 32→4 layers | Much faster than `large-v3` (often cited ~8× realtime on proper GPUs) | Medium–High; benefits heavily from `int8` or `Q5_0`/`Q8_0` | Via `whisper.cpp`, `faster-whisper`, or PyTorch | Chunked/VAD-driven | Yes (multilingual-only) | **Excellent** for open-source baseline; handles Indian English and mixed Hindi/English naturally | Yes |
| **Distil-Whisper** (`distil-large-v3`) | MIT | Smaller than full `large-v3` | ~99% of Whisper `large-v3` accuracy on English | Up to ~6× faster than base Whisper | Medium | Via `faster-whisper`, `whisper.cpp`, or Transformers | Chunked/VAD-driven | **No** (`distil-large-v3` is English-only) | High on Indian **English**; **poor on Hinglish** (forces Hindi into English) | Yes |
| **NVIDIA Parakeet TDT 0.6B (`v2` / `v3`)** | CC BY 4.0 | ~600M params | Very low English WER on LibriSpeech/TED-LIUM (competitive with `large-v3`); auto-punctuation & capitalization | Extremely high RTFx on Open ASR Leaderboard; much faster than Whisper-large | Compact (~0.6B) | ONNX (via `sherpa-onnx`), NeMo (CUDA/CPU) | Mostly offline (cache-aware FastConformer streaming variants exist) | `v2`: English only. `v3`: **25 European languages** (no Hindi) | Unverified on Indian English; **no Hindi/Hinglish support** | Yes |
| **Sherpa-ONNX** (`k2-fsa/sherpa-onnx`) | Apache 2.0 | Depends on model (Zipformer, SenseVoice, Parakeet, etc.) | Depends on chosen model | Low-latency CPU-friendly ONNX Runtime | Low–Medium depending on model | CPU (ONNX Runtime), cross-platform Windows x64/x86/ARM64; pre-built binaries | **Yes** (native causal Zipformer streaming + VAD chunking for offline models) | Depends on model (SenseVoice: ZH/EN/JA/KO/YUE; Zipformer: EN/ZH/multi) | Depends on underlying model; no dedicated Hinglish flagship model listed in standard packs | Yes |
| **Vosk** (Kaldi-based) | Apache 2.0 | Very small (varies by acoustic model) | Lower than Whisper-class on complex accents, noise, and code-switching | Extremely fast & lightweight on CPU | **Very low** (runs on mobile / Raspberry Pi) | CPU-only | **Yes** (native real-time streaming) | Yes (per-language models, incl. Indian English) | Moderate on Indian English (dedicated model exists); **weak on dynamic Hinglish** without custom LM | Yes |

---

## 3. Recommended Candidates for Project Crabb

### Tier 1 — Primary Default (Recommended Architecture)
- **`whisper.cpp` (MIT)** as the embedded C/C++ runtime (no Python runtime required on user Windows machines, easy packaging with Tauri/Rust/C#).
- **Tiered model selector** so users on ordinary laptops can balance speed vs accuracy:
  - **Low-end / CPU-only laptops:** `whisper-small` (`Q5_0` or `Q8_0`) or `whisper-base` (`Q5_0`) for fast English/Indian English.
  - **Mid-range laptops / GPU (CUDA, Vulkan, or OpenVINO):** `whisper-large-v3-turbo` (`Q5_0` / `Q8_0`) for best **Hinglish & Indian English** accuracy.

### Tier 2 — Fast English-Only Optional Engine
- **`sherpa-onnx` (Apache 2.0) + Parakeet TDT 0.6B v2** (CC BY 4.0) or **Zipformer streaming**:
  - Best if Project Crabb adds a "Fast English Mode" with true low-latency partial transcripts or ultra-fast dictation with built-in punctuation/capitalization.

### Tier 3 — Alternative Backend (if Python sidecar is acceptable)
- **`faster-whisper` (MIT)** with `compute_type="int8"`:
  - Strongest documented CPU/GPU throughput for Whisper weights if a Python environment or bundled CTranslate2 runtime is preferred over `whisper.cpp`.

### Not Recommended as Primary
- **OpenAI Whisper (PyTorch reference):** Too slow and memory-heavy for ordinary laptops.
- **Distil-Whisper (`distil-large-v3`):** English-only constraint breaks Hinglish code-switching.
- **Vosk:** Outclassed by Whisper-class models on accents, punctuation, and Hinglish code-switching.

---

## 4. Hinglish & Indian English Considerations

- **Why Whisper leads here:** OpenAI Whisper's weakly-supervised multilingual training corpus includes substantial Hindi, English, and accented speech, allowing `large-v3-turbo` and `small`/`medium` to transcribe **Indian English** and **Hinglish** (code-switching) more gracefully than English-only or European-only models (`distil-large-v3`, `parakeet-tdt-0.6b-v3`).
- **Script ambiguity:** For Hinglish, Whisper can output Devanagari, romanized Hindi, or mixed scripts depending on context and prompting. Product UX should test prompting/decoding options (`--prompt` / initial prompt) and whether post-processing (e.g., local LLM cleanup in Crabb) normalizes script style.

---

## 5. Benchmark Gap Notes (Requires Local Windows Testing)

No verified public benchmark in our sources directly measures all candidates head-to-head on:
1. **Hinglish & Indian English dictation WER** (short, conversational, laptop-mic utterances with background fan/traffic noise).
2. **Real-world dictation latency (time-to-first-text & time-to-paste)** on typical **CPU-only Windows laptops** (e.g., Intel i5/i7 11th–13th gen U-series or AMD Ryzen 5/7) using `whisper.cpp` `Q5_0`/`Q8_0` vs `sherpa-onnx` Parakeet/Zipformer.
3. **Exact peak RAM** of `whisper.cpp` quantized `small` / `large-v3-turbo` on Windows.
4. **Vulkan vs OpenVINO vs CUDA** speedup parity on mid-range Windows GPUs/iGPUs.

**Next step before locking model defaults:** Build a small 20–50 clip evaluation set (clean English, Indian English, Hinglish, noisy mic) and benchmark `whisper.cpp` (`base`, `small`, `large-v3-turbo` at `Q5_0`/`Q8_0`) and `sherpa-onnx` (`parakeet-tdt-0.6b-v2`, `zipformer`) on a target CPU-only Windows laptop.

---

## 6. Sources

- `whisper.cpp` GitHub repository (ggml-org): https://github.com/ggml-org/whisper.cpp
- `faster-whisper` GitHub repository & official benchmarks (SYSTRAN): https://github.com/SYSTRAN/faster-whisper
- NVIDIA `parakeet-tdt-0.6b-v2` Hugging Face model card: https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2
- NVIDIA `parakeet-tdt-0.6b-v3` Hugging Face model card: https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3
- `sherpa-onnx` GitHub repository & releases (k2-fsa): https://github.com/k2-fsa/sherpa-onnx
- `sherpa-onnx` Windows releases: https://github.com/k2-fsa/sherpa-onnx/releases
- OpenAI Whisper / Large-v3-Turbo & Distil-Whisper overview: https://arxiv.org/abs/2212.04356 (Whisper paper) and https://github.com/openai/whisper
