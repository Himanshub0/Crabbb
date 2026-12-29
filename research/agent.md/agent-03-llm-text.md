# Agent 03 — AI Text Processing & Intelligence

> **Project:** Crabb (free, open-source, offline-first alternative to Wispr Flow)  
> **Scope:** Research only — no application code.  
> **Goal:** Define how raw ASR transcripts become polished, app-aware writing at low latency using a hybrid deterministic + lightweight local LLM pipeline.

---

## Executive Summary

1. **A hybrid two-stage pipeline beats pure-LLM or pure-regex designs.** Deterministic rules/FSTs handle non-lexical fillers (`um`, `uh`), stutter/duplicate n-grams, personal vocabulary replacements, and punctuation normalization in **< 5 ms** with **zero hallucination risk**; a lightweight quantized local LLM (`Q4_K_M` via `llama.cpp`) runs **only when semantic disfluency, restructuring, or formatting is needed**.
2. **Recommended local LLM sweet spot: 0.5B–1.7B (`Q4_K_M`) for always-on cleanup, 3B–4B optional for heavy command mode.** On modern laptops, `Qwen2.5 / Qwen3 (1.5B Q4_K_M)` (~1.0–1.1 GB file, ~1.5–2.0 GB RAM) runs at **40–60+ tok/s on Apple Silicon** and **10–25 tok/s on CPU**, keeping a 40-token dictation polish under ~1.0–2.5 s on CPU and < 1 s on Metal/CUDA.
3. **Never let an LLM silently rewrite simple dictations.** Gate the LLM behind a deterministic complexity classifier (self-correction cue words, long run-on utterances, explicit command-mode trigger, or email/bullet/code context) and constrain output with strict system prompts + diff/length guards to prevent over-cleaning and hallucination.

---

## 1. Transformation Capabilities: Rules vs. Local LLM

| Capability | Deterministic Approach | Local LLM Approach | Recommendation |
| :--- | :--- | :--- | :--- |
| **Filler removal** (`um`, `uh`, `er`, `hmm`, `you know`) | Lexicon + regex with word boundaries; POS-tag or context guard for ambiguous words (`like`, `so`, `right`, `well`). | Distinguishes filler `like` vs. verb `like` naturally. | **Rules first** for non-lexical fillers; **LLM** only when ambiguous discourse markers dominate. |
| **Duplicate phrase / stutter removal** (`I I think`, `we should we should`) | Exact n-gram deduplication (`n = 1..4`) with case/punctuation normalization. | Handles paraphrased restarts (`we should—actually let's`). | **Rules** for exact repeats; **LLM** for semantic restarts. |
| **Punctuation & capitalization** | Whisper/Parakeet already emit punctuated text; for unpunctuated engines, use **Sherpa-ONNX offline punctuation** (CT-Transformer / CNN-BiLSTM) or ONNX-exported `deepmultilingualpunctuation`. | Restores punctuation during cleanup pass, at higher latency. | **ASR-native or ONNX token classifier** (fast, deterministic). |
| **Self-correction detection** (`meet at 3 no 4 pm`, `scratch that`) | Cue-word regex (`no wait`, `actually`, `I mean`, `scratch that`) can only strip simple local spans. | Excels at multi-word and nested reparandum removal (`let's send it Tuesday—sorry, Wednesday morning`). | **LLM required** for non-trivial self-corrections; **rules** for explicit `scratch that` / undo commands. |
| **Grammar & sentence restructuring** | Brittle rule tables; poor generalization to spoken syntax. | Smooths run-on clauses, fixes agreement, preserves intent. | **LLM required** (opt-in or auto on long/messy utterances). |
| **Paragraphs & bullet lists** | Trigger phrases (`new paragraph`, `bullet point`, `number one`) mapped deterministically. | Infers list structure and topic breaks without spoken commands. | **Rules** for explicit triggers; **LLM** for implicit structuring. |
| **Email formatting** | Template wrapping (greeting, sign-off) from user prefs. | Formats subject line, salutation, body paragraphs, and tone adjustment. | **LLM** with user-configured signature template applied deterministically. |
| **Code dictation** | Deterministic spoken-token rules (`camel case`, `snake case`, `open paren`, `equals`) + identifier dictionary. | Converts natural-language intent (`a python function that sorts dicts by value`) into syntax. | **Hybrid:** rules for symbol/casing macros; **LLM (3B–4B)** for NL-to-code. |
| **Natural-language command mode** | Prefix/hotkey detection (`"rewrite this shorter"`, `"make it formal"`) routes out of dictation path. | Executes arbitrary editing instructions over selected text + voice command. | **LLM required** (always bypasses plain dictation). |
| **App-aware formatting** | OS active-window detection (bundle ID / exe name) selects a **profile** (Slack = casual/no period, Gmail = email, IDE = code/camelCase, Terminal = shell-safe). | Receives profile tag in system prompt for tone/format control. | **Deterministic profile router** driving both rule flags and LLM prompt. |
| **Personal vocabulary** | Exact + phonetic/fuzzy dictionary replacement (names, acronyms, jargon); also fed as ASR initial prompt/hotwords when supported. | Injects top relevant terms into prompt context for homophone disambiguation (`their`/`there`, brand names). | **Rules (exact + fuzzy)** guaranteed post-pass; **LLM context hint** when LLM runs. |

---

## 2. Lightweight Local LLM Evaluation (`Q4_K_M` GGUF via `llama.cpp`)

Because small-model decoding is **memory-bandwidth bound**, `tok/s` scales directly with system RAM/VRAM bandwidth.

| Model | Params | `Q4_K_M` File Size | Approx. RAM/VRAM (2K–4K ctx) | CPU Speed (laptop) | Apple Silicon (Metal) | Best Role in Crabb |
| :--- | :---: | :---: | :---: | :---: | :---: | :--- |
| **SmolLM2-360M** | ~0.36B | ~230 MB | ~500 MB | Very fast | 100+ tok/s | Ultra-low-spec / battery-saver fallback |
| **Qwen2.5 / Qwen3 0.5B–0.8B** | ~0.5B–0.8B | ~0.35–0.5 GB | ~0.8–1.2 GB | ~20–45 tok/s | ~60–100+ tok/s | Fast filler/self-correction cleanup on CPU |
| **Gemma 3 1B** | ~1.0B | ~0.6 GB | ~1.2–2.0 GB | ~35–45 tok/s (Pi 5 class) | 60+ tok/s | Minimal-RAM text-only cleanup (32K ctx) |
| **Llama 3.2 1B** | ~1.0B | ~0.8 GB | ~1.5–2.5 GB | ~35–40 tok/s | ~70–100+ tok/s | Widely supported baseline instruct model |
| **Qwen2.5 / Qwen3 1.5B** | ~1.5B | ~1.0–1.1 GB | ~1.5–2.0 GB | ~10–25 tok/s | ~40–60+ tok/s | **Default recommended cleanup model** |
| **SmolLM2-1.7B** | ~1.7B | ~1.1 GB | ~1.6 GB | ~10–25 tok/s | ~40–60+ tok/s | Alternative compact English model |
| **Qwen2.5 / Qwen3 3B** | ~3.0B | ~1.8–2.1 GB | ~2.5–3.5 GB | ~6–15 tok/s | ~25–45 tok/s | High-quality restructuring / email / command mode |
| **Phi-4-mini** | ~3.8B | ~2.3 GB | ~3.6–4.1 GB | ~12–15 tok/s (Pi 5 class) | ~25–50 tok/s | Heavy command mode / code dictation |
| **Gemma 3 4B** | ~4.0B | ~2.5–2.7 GB | ~4.0–5.5 GB | ~8–15 tok/s | ~25–50 tok/s | Optional power-user tier (8 GB+ RAM) |

### Runtime Tuning Notes (`llama.cpp`)
- **CPU threads (`-t`):** Match **physical** core count, not logical hyperthreads, to avoid cache thrashing.
- **GPU offload (`-ngl 99`):** Keep the entire `Q4_K_M` model inside VRAM or unified memory; partial PCIe spilling bottlenecks throughput.
- **KV cache quantization:** `--cache-type-k q8_0` (or `q4_0`) reduces memory overhead with negligible quality loss for short dictation contexts.
- **Warm residency:** Keep the selected model loaded in memory (or lazy-load on first LLM-routed utterance with a configurable idle unload timeout) to eliminate cold-start latency.

---

## 3. When Is an LLM Actually Required vs. When Are Rules Better?

**Use deterministic rules (skip the LLM) when:**
- Utterance is short (e.g., ≤ 8 words) with no self-correction cues or command trigger.
- Only non-lexical fillers (`um`, `uh`), exact stutters (`the the`), explicit voice macros (`new line`, `comma`), or personal vocabulary substitutions are needed.
- User is in **Raw / Verbatim** mode or **Terminal / Code Macro** mode where zero hallucination is mandatory.
- Device is on low battery / low RAM and cannot spare ~1.5 GB for an LLM.

**Invoke the local LLM when:**
- Self-correction cue words appear (`wait`, `no`, `actually`, `I mean`, `sorry`, `rather`).
- Utterance is long / run-on (e.g., > 25 words) and user enabled **Polish** or **Restructure**.
- Active app profile requests **Email**, **Formatted Notes/Bullets**, or **Tone Rewrite**.
- **Command mode** is active (transforming highlighted text via voice instruction).

---

## 4. Recommended Low-Latency Text-Processing Pipeline

```mermaid
flowchart LR
    A["Raw ASR Transcript"] --> B["Stage 1: Deterministic Pre-Pass (< 5 ms)"]
    B --> C{"Complexity & App-Profile Router (< 1 ms)"}
    C -- "Simple / Verbatim" --> D["Stage 3: Post-Pass Guards (< 2 ms)"]
    C -- "Complex / Email / Command" --> E["Stage 2: Local LLM (Q4_K_M, llama.cpp)"]
    E --> D
    D --> F["Personal Vocab & Casing Lock"]
    F --> G["OS Text Injection"]
```

### Stage-by-Stage Latency Budget
1. **Stage 1 — Deterministic Pre-Pass (`< 5 ms`, CPU):**
   - Unicode/whitespace normalization.
   - Non-lexical filler removal (`um`, `uh`, `ah`, `er`, `hmm`).
   - Exact duplicate n-gram collapse (`n = 1..4`).
   - Explicit spoken command parsing (`new paragraph`, `new line`, `scratch that`, `camel case ...`).
   - Optional ONNX punctuation restoration (**Sherpa-ONNX** offline CT-Transformer / CNN-BiLSTM) *only* if the chosen ASR backend outputs unpunctuated lowercase text.
2. **Router (`< 1 ms`):**
   - Reads active-app profile (Slack, Gmail, IDE, Terminal, Docs) + word count + self-correction cue regex + command-mode hotkey state.
   - Fast-paths simple dictations straight to Stage 3 (total post-ASR overhead **< 10 ms**).
3. **Stage 2 — Constrained Local LLM (`~150 ms – 1.5 s` depending on hardware & output length):**
   - Uses a short, deterministic prompt template with app profile + relevant personal vocabulary hints.
   - Runs at `temperature = 0` with `max_tokens` bounded relative to input length (e.g., `1.5×` input tokens for cleanup) so it cannot ramble.
4. **Stage 3 — Post-Pass Safety Guards (`< 2 ms`):**
   - **Personal vocabulary lock:** Re-apply exact casing/spelling for user-defined terms so the LLM cannot alter proper nouns or acronyms.
   - **Hallucination / runaway guard:** If output length exceeds threshold (e.g., `> 2.2×` input for cleanup mode) or drops too much content unexpectedly, fall back cleanly to the Stage 1 deterministic output.
   - **Clipboard/paste-safe output:** Apply app-specific trailing space / newline rules before OS injection.

---

## 5. Sources

- `llama.cpp` performance & memory-bandwidth characteristics: [GitHub — llama.cpp](https://github.com/ggml-org/llama.cpp)
- Small LLM `Q4_K_M` CPU/GPU benchmarks: [LlamaPerf](https://llamaperf.com), [LLMRun](https://llmrun.dev), [BenchGecko — Phi-4-mini](https://benchgecko.ai)
- Model cards & quantization specs: [Gemma 3 (Hugging Face)](https://huggingface.co/collections/google/gemma-3-release), [Phi-4-mini-instruct (Hugging Face)](https://huggingface.co/microsoft/Phi-4-mini-instruct), [Llama 3.2 1B (Hugging Face)](https://huggingface.co/meta-llama/Llama-3.2-1B-Instruct)
- ASR post-processing (deterministic vs. LLM & hallucination risks): [AssemblyAI — Disfluency/Post-processing](https://www.assemblyai.com), [ACL Anthology — LLM ASR Post-Editing](https://aclanthology.org), [arXiv — LLM Error Correction](https://arxiv.org)
- Offline ONNX punctuation restoration: [Sherpa-ONNX (GitHub)](https://github.com/k2-fsa/sherpa-onnx), [Sherpa-ONNX Punctuation Docs](https://k2-fsa.github.io/sherpa/onnx/punctuation/index.html), [deepmultilingualpunctuation (arXiv)](https://arxiv.org)
