# Crabb — Look & Feel Specification (`look.md`)

## 1. Visual Identity: "Tactile Command HUD"
Crabb is **not** a generic white/gray pill like Wispr Flow. It blends **Raycast / Linear** matte-obsidian precision with **Teenage Engineering / Nothing OS** dot-matrix hardware tactility.

* **No bloat, no heavy shadows, no slow fades.**
* Every state transition is **120–150 ms** with crisp spring easing (`cubic-bezier(0.16, 1, 0.3, 1)`).
* Pure **Vanilla HTML + CSS + Canvas2D** for the HUD so it renders at 60fps on integrated GPUs with near-zero RAM.

---

## 2. Color Palette & Typography

### Palette (Dark Obsidian + Signal Orange)
| Token | Hex | Usage |
| :--- | :--- | :--- |
| `--bg-hud` | `#0B0B0D` (94% opacity) | Floating HUD body |
| `--bg-surface` | `#141418` | Dashboard cards & inputs |
| `--border-hairline` | `rgba(255, 255, 255, 0.10)` | 1px crisp outer border |
| `--text-primary` | `#F4F4F6` | Live transcript & headings |
| `--text-muted` | `#8A8A96` | Status metadata (`16kHz · LOCAL`) |
| `--accent-active` | `#FF4D00` | Signal Orange — recording dot & active LEDs |
| `--accent-process` | `#F59E0B` | Amber — transcribing shimmer |
| `--accent-success` | `#10B981` | Emerald — paste confirmed |
| `--accent-error` | `#EF4444` | Crimson — mic/model error |

### Typography
* **UI / Transcript:** `Inter` or Windows native `Segoe UI Variable` (fallback: `system-ui`).
* **Telemetry / Badges / Shortcuts:** `JetBrains Mono` or `Cascadia Mono` (11px uppercase, `letter-spacing: 0.06em`).

---

## 3. Floating HUD Overlay States
* **Position:** Bottom-center of active monitor (`32px` above taskbar) or top-center (configurable).
* **Window Flags (CRITICAL):** Transparent, frameless, always-on-top, **click-through**, and **non-focusable** (`WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` on Windows) so the user's cursor never leaves VS Code, Chrome, or Slack.
* **Dimensions:** Compact bar `280px–420px` wide (auto-expands cleanly with live text) × `42px` tall, `10px` border radius.

| State | Visual Behavior | Audio / Haptic Cue |
| :--- | :--- | :--- |
| **1. Idle** | Completely hidden (`display: none`, window hidden, WebView2 in LOW memory mode). 0% CPU/GPU. | None |
| **2. Listening** | Snaps in (120 ms). Left: pulsing `#FF4D00` dot + **7-column dot-matrix LED meter** driven by live mic RMS. Center: live streaming partial transcript (max 1 line, auto-scrolls horizontally). Right: `REC 00:04` monospace timer. | 25 ms muted mechanical *thock* on keydown |
| **3. Transcribing** | LED matrix switches to a smooth left-to-right `#F59E0B` amber scanline wave. Right badge shows `PROCESSING`. | Soft 15 ms release click on keyup |
| **4. Done** | Brief `#10B981` checkmark + latency badge (e.g., `142ms · LOCAL`) shown for **350 ms**, then snaps out. | None (instant paste is the feedback) |
| **5. Error** | Subtle 3px horizontal shake animation + `#EF4444` border flash + concise reason (e.g., `NO MIC INPUT` or `MODEL MISSING`) for **1.8s**, then hides. | Low double-blip tone |

---

## 4. System Tray Menu (Always-On Daemon)
Right-clicking the monochrome Crabb tray icon opens a native Windows context menu:
* `Crabb — Ready (142 MB RAM)` *(disabled status header)*
* `──────────────────`
* `Mode: Local (Moonshine Small)` ▸ *(submenu to switch models)*
* `Microphone: Default` ▸ *(submenu of `cpal` input devices)*
* `RAM Profile: 2 GB Featherweight` ▸ *(Auto / 2 GB / 4 GB)*
* `──────────────────`
* `Open Dashboard...`
* `Pause Hotkey`
* `Quit Crabb`

---

## 5. Minimal Settings Dashboard (Lazy-Loaded React)
Opens only when requested from the tray (`680×480px`, dark obsidian theme, destroyed completely on close). Four clean sidebar tabs:
1. **History:** Searchable list of past dictations with timestamp, duration, latency badge, and 1-click Copy button.
2. **Models & RAM:** Live RAM gauge (`164 MB / 4.0 GB`), one-click Download / Delete for Moonshine Tiny, Moonshine Small, and `whisper.cpp` Tiny.
3. **Dictionary & Snippets:** Add custom words (e.g., `Tauri`, `Crabb`, `Surat`) and trigger phrases (e.g., *"my email"* → `you@domain.com`).
4. **Preferences:** Hotkey recorder, Hold-to-Talk vs. Press-to-Toggle switch, Sound Effects toggle, Launch at Startup toggle.

---

## 6. Default Keyboard Shortcuts
* **Push-to-Talk (Default):** Hold `Right Alt` (or `Ctrl + Win`).
* **Toggle Recording (Hands-Free):** Double-tap `Right Alt` (or `Ctrl + Shift + Space`).
* **Cancel Current Dictation:** `Escape` while HUD is active (discards audio, pastes nothing).
* **Paste Last Transcript Again:** `Ctrl + Shift + V` *(optional v2)*.