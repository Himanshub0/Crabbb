# Agent 07 — Hardware & Performance Optimization (Project Crabb)

> **Scope:** Research-only architecture and performance analysis for local, offline-first voice dictation on Windows laptops. **No benchmarks are fabricated** in this document; where published metrics are absent or hardware-dependent, we provide architectural trade-offs and a reproducible benchmark methodology.

---

## 1. CPU-Only vs. GPU Inference & Acceleration Backends

Local voice dictation runs two distinct workloads:
1. **ASR (Speech-to-Text):** Encoder–decoder or transducer models (e.g., `whisper.cpp`, `sherpa-onnx` / ONNX Runtime). Audio encoding is relatively **compute-bound** (matrix multiplications over Mel spectrograms); autoregressive decoding is short-sequence and latency-sensitive.
2. **Optional Local LLM Post-Processing:** Small instruct models (e.g., 1B–3B parameters via `llama.cpp`). Token generation is **memory-bandwidth-bound** (weights streamed from RAM/VRAM per generated token), whereas prompt prefill is compute-bound.

### Execution Backend Comparison (Windows Focus)

| Backend | Target Hardware | Integration Path | Strengths | Caveats / Risks |
| :--- | :--- | :--- | :--- | :--- |
| **CPU (AVX2 / AVX-512)** | All x86-64 laptops | `whisper.cpp`, `llama.cpp`, ORT `CPUExecutionProvider` | Zero driver setup; predictable fallback; no VRAM limits; lowest idle power | Slowest for large models (`whisper-large-v3`); competes with foreground apps for cores and L3 cache |
| **NVIDIA CUDA** | NVIDIA RTX/GTX dGPUs | `whisper.cpp` (CUDA), `llama.cpp` (CUDA), ORT `CUDAExecutionProvider` (`onnxruntime-gpu`) | Fastest raw throughput; mature kernels; low-latency decoding | Requires CUDA/cuDNN version alignment or bundled runtime DLLs; significantly increases installer size; higher power draw |
| **DirectML (`DmlExecutionProvider`)** | Any DirectX 12 GPU (AMD, Intel, NVIDIA) | ONNX Runtime (`onnxruntime-directml`) | Cross-vendor Windows acceleration without vendor toolkits | Higher dispatch overhead than native CUDA; variable driver behavior on older iGPUs |
| **Vulkan** | Cross-vendor GPUs (AMD, Intel Arc, NVIDIA, iGPUs) | `whisper.cpp` (Vulkan), `llama.cpp` (Vulkan), ORT custom build | Broad multi-vendor support; avoids CUDA lock-in; strong speedup over CPU-only on modern GPUs | Shader compilation / first-run latency; driver quirks on older integrated GPUs; ORT Vulkan typically needs custom builds |
| **Intel OpenVINO** | Intel CPUs, iGPUs, Arc dGPUs, NPUs | `whisper.cpp` (OpenVINO), ORT Plugin EP (`onnxruntime-ep-openvino`) | Optimizes Intel CPU/iGPU/NPU; supports model compilation caching (`cache_dir`) | Intel-only; legacy built-in ORT OpenVINO EP is deprecated in favor of the standalone plugin EP |

### Practical Backend Selection Policy for Project Crabb
1. **Default Safe Baseline:** CPU with SIMD (AVX2 detection at startup) so every Windows laptop works out of the box.
2. **Opportunistic GPU Acceleration:**
   - **NVIDIA dGPU present:** Prefer CUDA (if runtime present) or Vulkan.
   - **AMD / Intel Arc / modern iGPU:** Prefer Vulkan (for `whisper.cpp` / `llama.cpp`) or DirectML / OpenVINO (for ONNX Runtime).
   - **Fallback:** Always allow automatic or user-toggled fallback to CPU if GPU initialization fails or VRAM is exhausted.

---

## 2. Quantization Trade-Offs (GGML / ONNX)

Quantization reduces weight bit-width, shrinking RAM/VRAM footprint and easing memory-bandwidth pressure.

| Format | Avg. Bits / Weight | Relative Size vs. FP16 | Characteristics & Role |
| :--- | :---: | :---: | :--- |
| **FP16 / BF16** | 16 bits | ~100% | Reference accuracy; high memory footprint and bandwidth demand; viable mainly on dGPUs or Apple Silicon. |
| **INT8 (`Q8_0`)** | ~8.5 bits | ~53% | Nearly lossless vs. FP16; halves memory bandwidth vs. FP16; strong accuracy sweet spot for ASR (`whisper.cpp`) and small LLMs when RAM permits. |
| **Q5_0 / Q5_K_M** | ~5.5 bits | ~35% | `Q5_0` is widely used in `whisper.cpp` (good balance of footprint and Word Error Rate); `Q5_K_M` generally outperforms `Q5_0` on LLM perplexity-to-size. |
| **Q4_K_M** | ~4.8–4.9 bits | ~30% | Mixed-precision K-quant keeping sensitive layers at higher bit-width. Widely considered the default sweet spot for local LLM cleanup (`llama.cpp`). |
| **INT4 (`Q4_0`)** | ~4.5 bits | ~28% | Uniform 4-bit quantization. Smallest footprint and highest raw bandwidth efficiency, but noticeable quality degradation on ASR and reasoning tasks. |

### Architectural Notes
- **ASR (`whisper.cpp`):** Prefer **`Q5_0` or `Q8_0`** over aggressive 4-bit quants to avoid WER degradation on accented speech, technical terms, or Hinglish code-switching.
- **LLM Cleanup (`llama.cpp`):** Prefer **`Q4_K_M`** for memory-bandwidth-bound token generation on laptops; step up to `Q5_K_M` / `Q8_0` only on high-memory machines.
- **CPU vs. GPU sensitivity:** Quantization yields the largest relative speedup on **memory-bandwidth-bound CPUs and iGPUs**. On fast dGPUs, it primarily reduces VRAM consumption and allows larger models to stay resident.

---

## 3. Memory Optimization, Model Loading & Cold-Start Latency

For a hotkey-triggered dictation app, **perceived latency** depends heavily on whether models are already resident in memory when the user presses push-to-talk.

### Optimization Strategies
1. **Memory Mapping (`mmap`):** `whisper.cpp` and `llama.cpp` support mmap-backed GGUF loading. Benefits include faster initial load and OS page-cache sharing. Risk: first inference after idle may hit page faults if the OS evicted pages under memory pressure.
2. **Resident Warm Model vs. Lazy Unload:**
   - Keep **VAD** (tiny, a few MB) permanently resident.
   - Keep the **ASR model** resident during active desktop sessions to eliminate cold-start disk I/O.
   - On 8GB systems, optionally unload the **LLM cleanup model** after an idle timeout (e.g., 5–10 minutes) or skip it entirely.
3. **Startup Warm-Up:** Run a minimal dummy inference pass (e.g., short silent audio buffer for ASR; 1-token prefill for LLM) asynchronously after app launch or model switch so shader/graph compilation (especially Vulkan/DirectML/OpenVINO) happens off the critical path.
4. **Compiled Graph Caching:** For OpenVINO EP, configure `cache_dir` so compiled model binaries persist across restarts instead of recompiling on every launch.
5. **Pre-Allocated Ring Buffers & Zero-Copy Audio:** Use a fixed-size 16 kHz mono PCM ring buffer in RAM to avoid per-utterance heap allocations and disk writes.

---

## 4. Battery & Thermal Behavior on Laptops

- **Short Bursts vs. Sustained Load:** Dictation is typically bursty (2–20 seconds of speech followed by idle). Burst CPU/GPU spikes cause brief power draws but minimal sustained thermal throttling if models unload/idle cleanly.
- **dGPU Wake Penalty:** On hybrid-graphics Windows laptops (Optimus / SmartShift), waking a sleeping discrete GPU for a tiny 2-second utterance can waste more energy and add latency than running a small quantized model on the CPU or iGPU.
- **Battery-Aware Profile (Recommended):**
  - When **on battery** (or Windows Battery Saver is active), offer an automatic option to switch to a smaller ASR model (e.g., `base`/`small` or distilled variant) and disable or defer heavy LLM cleanup.
  - Use fewer CPU threads on battery/efficiency cores to avoid aggressive clock boosting and fan spin-up.
- **Thermal Throttling Mitigation:** Cap thread count below logical core count (e.g., physical cores minus 1–2) so the foreground editor/browser stays responsive and thin-and-light laptops do not hit thermal limits during back-to-back dictation sessions.

---

## 5. Evaluation Across 3 Laptop Hardware Tiers

| Tier | Typical Hardware Profile | Recommended ASR Strategy | Optional LLM Cleanup Strategy | Backend Priority | Key Constraints |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Tier 1: Low-End** | 8 GB RAM, CPU-only or older iGPU (4–8 threads) | Small/fast ASR (`whisper-tiny`/`base` `Q5_0`/`Q8_0` or lightweight ONNX/sherpa-onnx) | **Off by default**; use deterministic rule-based cleanup (punctuation, filler regex) | CPU (AVX2) | Tight RAM budget (<1–1.5 GB total app budget); avoid page thrashing; fast cold start required |
| **Tier 2: Mid-Range** | 16 GB RAM, modern CPU + capable iGPU (Iris Xe / Radeon 700M / Arc) | `whisper-small` / `large-v3-turbo` (`Q5_0` or `Q8_0`) | Lightweight 1B–3B model (`Q4_K_M`) with idle unload | Vulkan / OpenVINO / DirectML -> CPU fallback | Battery vs. latency trade-off; shader compilation warm-up needed on first GPU run |
| **Tier 3: High-Perf** | 16–32 GB RAM, discrete GPU (NVIDIA RTX / AMD RX) | `whisper-large-v3-turbo` or `large-v3` (`Q5_0` / `Q8_0` / FP16) | Resident 3B–7B model (`Q4_K_M`) for context-aware formatting | CUDA -> Vulkan -> CPU fallback | Watch hybrid-GPU wake latency on battery; manage VRAM arena limits when games/IDEs share GPU |

---

## 6. Reproducible Benchmark Methodology (No Fabricated Numbers)

To generate trustworthy numbers on real hardware before committing to model defaults, Project Crabb should run a standardized harness across all 3 tiers:

### Test Corpus & Conditions
- **Audio Set:** 15 fixed clips (5 short: 3s, 5 medium: 10s, 5 long: 30s) covering clean English, fast speech, technical jargon, noisy background, and Hinglish code-switching.
- **System States:** Run each test under (a) plugged-in / balanced power mode, (b) on battery / battery saver, (c) cold start (fresh process), and (d) warm start (after 1 dummy pass).
- **Repetitions:** 10 iterations per clip; report **median (p50)** and **p95** (never single-run cherry-picks).

### Metrics to Collect
1. **Cold-Start Load Time (ms):** Process start -> model ready for inference.
2. **End-of-Speech to Text Insertion Latency (ms):** Measured from VAD end-of-speech event to final injected text callback.
3. **Real-Time Factor (RTF):** `processing_time_sec / audio_duration_sec` (target: `< 0.3x` for crisp push-to-talk UX).
4. **Peak & Idle Memory (MB):** Working set RAM and dedicated VRAM.
5. **Accuracy:** Word Error Rate (WER) on reference transcripts for each quantization level (`FP16` vs `Q8_0` vs `Q5_0` vs `Q4_0`).
6. **Power / Thermal Delta:** CPU/GPU package temperature and discharge rate delta on battery over a 10-minute scripted dictation session.

---

## 7. Sources

- ONNX Runtime Execution Providers (CUDA, DirectML, OpenVINO, Vulkan):
  - https://onnxruntime.ai/docs/execution-providers/
  - https://onnxruntime.ai/docs/execution-providers/CUDA-ExecutionProvider.html
  - https://onnxruntime.ai/docs/execution-providers/OpenVINO-ExecutionProvider.html
  - https://gpuopen.com/learn/onnx-runtime-directml-ep/
  - https://pypi.org/project/onnxruntime-ep-openvino/
- `llama.cpp` / GGML Quantization & Memory Bandwidth:
  - https://llamabuilds.ai/ (llama.cpp quantization comparisons)
  - https://arxiv.org/abs/2308.07633 (GGML / LLM quantization research)
  - https://vdf.ai/ (GGUF quantization quality/size tradeoffs)
- `whisper.cpp` Hardware Backends & Quantization:
  - https://github.com/ggml-org/whisper.cpp
  - https://openwhispr.com/ (whisper.cpp backend overview: CUDA, Vulkan, CoreML, OpenVINO)
  - https://amical.ai/ (OpenVINO and Vulkan in whisper.cpp)
