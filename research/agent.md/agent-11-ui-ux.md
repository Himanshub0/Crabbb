# Project Crabb — UI/UX & Visual Design Research

> **Owner:** Agent 11 — UI/UX & Visual Design Research  
> **Visual Direction:** Apple-inspired minimalism, restrained hierarchy, clean typography, subtle motion, floating recording pill, minimal system tray, light & dark themes.  
> **References:** Wispr Flow, Raycast, Linear, Arc, macOS (Sonoma/Sequoia).  
> **Anti-Patterns:** Generic AI dashboard aesthetics, neon/purple-blue gradients, heavy drop shadows, cluttered sidebar widgets, ornamental animations.

---

## 1. Screen Inventory

Project Crabb is a utility-first desktop dictation app. The user should spend 95% of their time interacting with the **floating pill** and **never** opening the main window.

| # | Screen / Surface | Type | Purpose | Entry Point |
|---|---|---|---|---|
| 1 | **Floating Recording Pill** | Always-on-top frameless overlay | Live dictation feedback (idle/listening/transcribing/processing/done/error) | Global hotkey / tray click |
| 2 | **System Tray Menu** | Native OS popover / menu | Quick mic select, mode switch, pause/resume, open Settings, quit | Tray icon click |
| 3 | **Settings & Preferences** | Single-window desktop app | General, Hotkeys, Audio & Mic, Models/Engine, Dictionary/Snippets, Appearance | Tray menu / `Cmd/Ctrl+,` |
| 4 | **History / Transcript Log** | Tab inside main window | Searchable list of recent dictations with copy, re-paste, delete | Main window nav / `Cmd/Ctrl+2` |
| 5 | **Dictionary & Snippets** | Tab inside main window | Custom vocabulary, homophones, text-expansion triggers | Main window nav / `Cmd/Ctrl+3` |
| 6 | **First-Run Onboarding** | Modal wizard (3 steps max) | Mic permission, accessibility/paste permission, hotkey test | First launch only |
| 7 | **Model Manager** | Sub-view under Settings → Engine | Download, verify, switch, and delete local STT models (size/speed indicator) | Settings → Engine |
| 8 | **Inline Error / Toast** | Transient pill expansion or OS notification | Permission denied, mic disconnected, transcription timeout, paste fallback | Triggered automatically |

---

## 2. Navigation Structure

Keep navigation flat and keyboard-addressable — closer to **macOS System Settings** / **Raycast Preferences** than a multi-level web app.

```
[System Tray]
 ├── Status line (Ready / Listening / Offline)
 ├── Toggle Dictation          (Hotkey badge)
 ├── Microphone ▸              (Quick switcher)
 ├── Output Mode ▸             (Paste / Copy only / Raw / Formatted)
 ├── ────────────────────────
 ├── Open Crabb…               (Cmd/Ctrl+O)
 ├── Settings…                 (Cmd/Ctrl+,)
 └── Quit Crabb                (Cmd/Ctrl+Q)

[Main Window — Sidebar (180px fixed, macOS-style)]
 ├── General        (Cmd/Ctrl+1)  Startup, launch at login, default mode
 ├── History        (Cmd/Ctrl+2)  Recent transcripts, search, export/clear
 ├── Dictionary     (Cmd/Ctrl+3)  Custom terms, replacements, snippets
 ├── Audio & Input  (Cmd/Ctrl+4)  Mic selection, gain/VAD, sound cues
 ├── Shortcuts      (Cmd/Ctrl+5)  Hold-to-talk, toggle, cancel, paste last
 ├── Engine         (Cmd/Ctrl+6)  Local model picker, language, GPU/CPU
 └── Appearance     (Cmd/Ctrl+7)  Theme (System/Light/Dark), pill position/size
```

- **No top navbar** in the main window — use a unified title bar with the current view title and optional search field (Linear/Raycast style).
- **No nested drawers** beyond one drill-in level (e.g., Settings → Engine → Model Manager).

---

## 3. Design System & Color Tokens (Light / Dark)

Neutral monochrome foundation with a **single restrained accent** (used sparingly for active recording state, focus rings, and primary CTAs). Avoid multi-color gradients and high-saturation fills.

### Surface & Border Tokens

| Token | Light Theme | Dark Theme | Usage |
|---|---|---|---|
| `--bg-window` | `#F5F5F7` | `#161618` | Main window sidebar / chrome |
| `--bg-surface` | `#FFFFFF` | `#1E1E21` | Content panes, cards, list rows |
| `--bg-surface-elevated` | `#FFFFFF` (with 1px border) | `#26262A` | Popovers, dropdowns, modals |
| `--bg-pill` | `rgba(255, 255, 255, 0.88)` | `rgba(24, 24, 27, 0.86)` | Floating pill (with `backdrop-filter: blur(20px)`) |
| `--border-subtle` | `rgba(0, 0, 0, 0.08)` | `rgba(255, 255, 255, 0.08)` | Hairline dividers, pill edge |
| `--border-strong` | `rgba(0, 0, 0, 0.14)` | `rgba(255, 255, 255, 0.14)` | Inputs, focused containers |

### Text Tokens

| Token | Light Theme | Dark Theme | Contrast Target |
|---|---|---|---|
| `--text-primary` | `#111113` | `#F4F4F5` | ≥ 12:1 on surface |
| `--text-secondary` | `#5E5E66` | `#A1A1AA` | ≥ 5.5:1 on surface |
| `--text-tertiary` | `#8A8A93` | `#71717A` | ≥ 3.2:1 (metadata/hints only) |
| `--text-on-accent` | `#FFFFFF` | `#FFFFFF` | ≥ 4.5:1 |

### Semantic & State Tokens

| Token | Light Theme | Dark Theme | Usage |
|---|---|---|---|
| `--accent-primary` | `#0A66C2` (or `#2563EB`) | `#3B82F6` | Focus rings, selected nav, primary buttons |
| `--state-recording` | `#E11D48` | `#F43F5E` | Live mic dot & waveform peak |
| `--state-processing` | `#D97706` | `#F59E0B` | Transcribing / formatting spinner |
| `--state-success` | `#16A34A` | `#22C55E` | Copied / pasted checkmark flash |
| `--state-error` | `#DC2626` | `#EF4444` | Permission / mic / engine errors |
| `--focus-ring` | `rgba(37, 99, 235, 0.35)` | `rgba(59, 130, 246, 0.45)` | 2px keyboard focus outline |

### Elevation & Spacing Scale
- **Spacing:** 4px base grid (`4, 8, 12, 16, 20, 24, 32, 48`).
- **Radius:** `6px` (inputs/keys), `10px` (cards/menus), `14px` (windows/modals), `9999px` (floating pill & badges).
- **Shadows:** Pill only — `0 8px 28px rgba(0,0,0,0.12), 0 1px 2px rgba(0,0,0,0.08)` (light) / `0 10px 32px rgba(0,0,0,0.45), inset 0 1px 0 rgba(255,255,255,0.06)` (dark).

---

## 4. Typography Recommendations

Use the OS-native system stack for zero bundle bloat, instant legibility, and native macOS/Windows feel.

- **UI Sans:** `-apple-system, BlinkMacSystemFont, "SF Pro Text", "Inter", "Segoe UI Variable", "Segoe UI", system-ui, sans-serif`
- **Monospace (hotkeys, timing, raw logs):** `"SF Mono", "JetBrains Mono", "Cascadia Code", ui-monospace, monospace`
- **Numeric style:** `font-variant-numeric: tabular-nums` on durations, model sizes, and waveform timers.

| Role | Size | Weight | Line Height | Tracking |
|---|---|---|---|---|
| Window Title | `18px` | 600 | `24px` | `-0.02em` |
| Section Heading | `13px` | 600 | `18px` | `-0.01em` |
| Body / List Item | `13px` | 400 | `18px` | `0` |
| Setting Description | `12px` | 400 | `16px` | `0` |
| Pill Label / Status | `12px` | 500 | `16px` | `0` |
| Kbd / Badge | `11px` | 500 | `14px` | `+0.01em` |

---

## 5. Component Inventory

1. **Floating Pill (`PillOverlay`)** — Adaptive-width frosted capsule with dot/icon slot, animated waveform bars (5–7 bars, 2px wide), optional timer, and subtle cancel `×` button on hover.
2. **Waveform Visualizer (`AudioBars`)** — Audio-reactive vertical bars driven by RMS mic level; graceful flat pulse when muted or under `prefers-reduced-motion`.
3. **Keycap Badge (`Kbd`)** — Compact rounded-rect key display (`⌥ Space`, `Ctrl + Shift + D`) with hairline border.
4. **Hotkey Recorder (`ShortcutField`)** — Click to capture combo, displays live preview, warns on OS/global conflict.
5. **Settings Row (`SettingRow`)** — Left label + optional 1-line description; right-aligned control (Toggle, Select, Button, or ShortcutField).
6. **Segmented Control (`SegmentedControl`)** — Used for Theme (`System / Light / Dark`) and Mode (`Raw / Clean / Code`).
7. **Model Card (`ModelRow`)** — Compact row showing model name, size (`142 MB`), speed/accuracy dots, download progress bar, and active checkmark.
8. **Transcript Row (`HistoryRow`)** — Single-line truncated transcript, timestamp, word count, hover actions (`Copy`, `Paste`, `Delete`).
9. **Empty State (`EmptyState`)** — Minimal icon, 1 short sentence, single hotkey hint (no decorative illustrations).
10. **Toast / Banner (`StatusBanner`)** — Inline warning for missing permissions or disconnected mic with direct action button.

---

## 6. Interaction States: Floating Pill & Dictation Flow

The pill is the primary product surface. Every state transition should be **150–220ms**, ease-out (`cubic-bezier(0.22, 1, 0.36, 1)`), with subtle spring expansion on width changes.

| State | Visual Treatment | Duration / Trigger | User Action |
|---|---|---|---|
| **Hidden / Idle** | Invisible (0 opacity, click-through) or minimal dot if pinned | Default resting state | Press global hotkey |
| **Arming / Listening** | Pill fades + scales `0.94 → 1.0`. Red dot (`--state-recording`) pulses gently; 5–7 live waveform bars track mic level. | While hotkey held (PTT) or until toggled off | Release / press hotkey; `Esc` cancels |
| **Paused / Silence (VAD)** | Waveform settles to low flat bars; label subtly shifts to `Listening…` | Silence > 1.5s | Resume speaking or release |
| **Transcribing / Processing** | Waveform morphs into minimal indeterminate shimmer/spinner (`--state-processing`); pill width compacts slightly. | Audio capture end → engine output | `Esc` aborts |
| **Success / Pasted** | Brief checkmark flash (`--state-success`) + optional subtle sound cue; pill auto-hides after **650–800ms**. | Text inserted or copied | None required |
| **Copied Fallback** | Checkmark + micro-label `Copied` (when target app blocks direct paste). | Paste failure / copy-only mode | `Cmd/Ctrl+V` |
| **Error** | Pill turns subtly tinted with `--state-error` border; 1-line message (`Mic unavailable` / `No speech`). Auto-dismiss after **2.5s** or click to open Settings. | Device/engine/permission error | Click pill or retry hotkey |

**Motion Principles:**
- Transform & opacity only (GPU-composited, zero layout thrash).
- No bouncing, no confetti, no continuous distracting glow.
- Audio cue pairing: subtle low-volume chime on start/stop/error (independently toggleable in Settings).

---

## 7. Accessibility Requirements

- **WCAG 2.2 AA Contrast:** All body and secondary text ≥ `4.5:1` against resolved surface colors (both light & dark themes); UI boundaries and icons ≥ `3:1`.
- **Keyboard Navigation:**
  - Full `Tab` / `Shift+Tab` order across all Settings views, History rows, and modals.
  - Visible 2px `--focus-ring` on `:focus-visible` (never suppressed).
  - Global hotkey works independently of focus; `Esc` cancels active recording/modal; `Cmd/Ctrl+1..7` switches main window sections; `Cmd/Ctrl+F` focuses History search.
- **Screen Readers (ARIA / UI Automation):**
  - Live region (`aria-live="polite"`) announces state transitions (`Recording started`, `Transcribing`, `Pasted to clipboard`, `Recording cancelled`).
  - All icon-only buttons (`Copy`, `Delete`, `Cancel`) carry explicit `aria-label`s.
- **Reduced Motion:** Respect `prefers-reduced-motion: reduce` — disable scale/width spring transitions, replace live waveform animation with a static mic icon + subtle border opacity change, and use instant crossfades.
- **High Contrast & Scaling:** Support OS text scaling (100–200%) without clipping labels in `SettingRow` or `ModelRow`; rely on borders/shape in addition to color to distinguish Recording vs Processing vs Error states.
- **Window Click-Through:** When idle/hidden, the floating pill must not intercept pointer events or trap keyboard focus from the user's active application.
