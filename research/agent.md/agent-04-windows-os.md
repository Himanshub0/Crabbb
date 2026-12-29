# Agent 04 — Windows & Desktop OS Engineering (Project Crabb)

**Primary target:** Windows 10/11 (with macOS future compatibility notes).  
**Scope:** Research-only architecture brief for OS integration (no app code).

---

## 1. Global Hotkeys: `RegisterHotKey` vs `WH_KEYBOARD_LL`

| Dimension | `RegisterHotKey` | `SetWindowsHookEx(WH_KEYBOARD_LL)` |
| --- | --- | --- |
| **Mechanism** | OS intercepts exact combo and posts `WM_HOTKEY`. | Callback receives every low-level key event globally. |
| **Hold-to-talk / key-up** | **No** native key-up event; only key-down (`MOD_NOREPEAT`). | **Yes** — sees both `WM_KEYDOWN` and `WM_KEYUP`. |
| **Modifier-only shortcuts** (e.g. hold `Win` or `Ctrl+Space` quirks) | Limited; cannot bind bare modifiers cleanly. | Full support for tap/hold, double-tap, and suppression. |
| **Conflict handling** | Fails if another app registered the same combo. | Runs in hook chain; can suppress by returning non-zero. |
| **Reliability & overhead** | Zero typing overhead; never silently dropped. | Must return fast (Windows enforces a low-level hook timeout, typically ~300ms) or OS silently unhooks it. |
| **Message loop** | Needs a thread message queue / hidden `HWND`. | Requires a dedicated Win32 message pump on the installing thread. |

**Recommendation:** Use `RegisterHotKey` for simple toggle shortcuts where possible, and a minimal, non-blocking `WH_KEYBOARD_LL` hook on a dedicated high-priority thread solely for **push-to-talk (key-down/key-up)** or modifier-only hotkeys. Never run audio/UI/network work inside the hook callback—post a message or signal a channel immediately.

---

## 2. Microphone Capture (Windows 10/11)

- **Recommended API:** **WASAPI** (`IAudioClient` / `IAudioCaptureClient`) in **shared mode, event-driven** (`AUDCLNT_STREAMFLAGS_EVENTCALLBACK`). Low latency, works alongside other apps, supports resampling via `AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM` to 16 kHz mono PCM for STT.
- **Fallback / convenience:** `cpal` (Rust) wraps WASAPI directly on Windows and CoreAudio on macOS.
- **Permissions:** Windows 10/11 desktop apps are governed by *Settings → Privacy & security → Microphone* ("Let desktop apps access your microphone"). Handle denied access gracefully (detect zeroed samples or `E_ACCESSDENIED` / `AUDCLNT_E_DEVICE_INVALIDATED`).
- **Device hot-swap:** Implement `IMMNotificationClient` to handle default capture device changes (e.g. Bluetooth headset connect/disconnect) and `AUDCLNT_E_DEVICE_INVALIDATED` recovery.

---

## 3. Windows UI Automation (`IUIAutomation`) & Accessibility APIs

- **Modern stack:** `IUIAutomation` (UIA) via COM (`uiautomationclient.h`), preferred over legacy MSAA (`IAccessible`). Browsers (Chrome/Edge/Firefox) and Electron/Chromium apps expose accessibility trees (sometimes lazily—Chromium activates its full a11y tree when a UIA client queries it).
- **Focus retrieval:** `IUIAutomation::GetFocusedElement` returns the element with keyboard focus.
- **Key Control Patterns:**
  - `IUIAutomationValuePattern` (`ValuePattern`): Best for simple single-line inputs; supports `SetValue()` directly.
  - `IUIAutomationTextPattern` (`TextPattern` / `TextPattern2`): Used by rich text editors, documents, and browsers. Primarily read-only for extracting surrounding context / selection; **does not provide a universal `InsertText` method**.
- **Threading:** Call UIA on a dedicated MTA background thread with timeouts/caching (`IUIAutomationCacheRequest`). Calling UIA synchronously from the UI or hook thread risks deadlocks when a target app is hung.

---

## 4. Foreground App Detection

- **Snapshot:** `GetForegroundWindow()` → `GetWindowThreadProcessId()` → `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` → `QueryFullProcessImageNameW()` to get the executable path/name, plus `GetWindowTextW()` for window title.
- **Event-driven tracking:** `SetWinEventHook(EVENT_SYSTEM_FOREGROUND, ...)` with `WINEVENT_OUTOFCONTEXT` avoids polling and immediately tracks app context switches.
- **Use case:** Drives per-app profiles (e.g., code editor vs Slack vs terminal formatting) and paste strategy selection.

---

## 5. Clipboard Operations & Restoration

- **Safe sequence for paste-based insertion:**
  1. Snapshot current clipboard state (especially `CF_UNICODETEXT` and `GetClipboardSequenceNumber()`).
  2. Call `OpenClipboard()` with a short retry loop (other apps/clipboard managers briefly lock it).
  3. Set `CF_UNICODETEXT` payload, and set the **`ExcludeClipboardContentFromMonitorProcessing`** format (and `CanIncludeInClipboardHistory = 0`) so Windows Clipboard History (`Win+V`) and cloud sync ignore transient dictation payloads.
  4. Send `Ctrl+V` via `SendInput`.
  5. Wait briefly (50–150 ms; longer for slow Electron/web apps) so the target reads the clipboard before restoring.
  6. Restore previous clipboard only if `GetClipboardSequenceNumber()` matches our write (avoids clobbering a concurrent user copy).

---

## 6. `SendInput` (Unicode vs Shortcuts)

- **`SendInput` (`winuser.h`):** Synthesizes keyboard events into the OS input stream.
  - **Paste chord (`Ctrl+V`):** Fastest and most reliable for multi-line/Unicode text, emojis, and long transcriptions. Must account for active modifier state (wait for or release user-held hotkey modifiers like `Alt`/`Shift`/`Win` before sending `Ctrl+V`, or it becomes `Ctrl+Alt+V`).
  - **Direct Unicode (`KEYEVENTF_UNICODE`):** Avoids touching the clipboard, works for short ASCII/Unicode strings, but is slower for long dictations and can drop/reorder characters in some Electron apps, VMs, and terminals.

---

## 7. System Tray & Floating Overlays

- **System Tray:** `Shell_NotifyIcon(NIM_ADD, &nid)` with a hidden message window (`HWND_MESSAGE` or invisible top-level window) handling callback messages for left/right click context menus, status icons (idle / listening / transcribing), and clean removal on `WM_DESTROY`. Also handle `TaskbarCreated` message to re-add the icon if `explorer.exe` restarts.
- **Floating Overlay ("Ghost Window"):**
  - Extended styles: `WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`.
  - `WS_EX_TOPMOST`: Stays above normal windows.
  - `WS_EX_LAYERED`: Enables per-pixel alpha transparency / translucency.
  - `WS_EX_TRANSPARENT`: Click-through (mouse events pass to the app underneath).
  - `WS_EX_NOACTIVATE`: Never steals keyboard focus from the target app and stays hidden from Taskbar / Alt+Tab.
  - Edge case: Intercept `WM_MOUSEACTIVATE` and return `MA_NOACTIVATE` for hover-to-activate accessibility settings.

---

## 8. Background Execution & Startup

- **User-level auto-start (no admin):** `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` or a shortcut in `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Startup`.
- **MSIX / packaged apps:** Use the `StartupTask` manifest extension (`windows.startupTask`).
- **Elevated auto-start (if needed):** Task Scheduler (`LogonTrigger` with `RunLevel=Highest`).
- **Single-instance enforcement:** Named Mutex (`CreateMutexW`) so re-launching brings up settings instead of spawning a second tray process.

---

## 9. Elevated / Admin App Restrictions (UIPI)

- **UIPI (User Interface Privilege Isolation):** Blocks a Medium-integrity (standard user) process from sending `SendInput`, window messages, or hooks to a High-integrity (Administrator) window (e.g., Admin PowerShell, Task Manager, elevated VS Code).
- **Mitigation options:**
  1. **Graceful detection:** Compare target process integrity/elevation; if blocked, show a non-intrusive toast/overlay with the transcript copied to clipboard so the user can press `Ctrl+V` manually.
  2. **`uiAccess="true"` manifest:** Allows crossing UIPI boundaries legally for assistive tools, **but requires** code signing with a trusted certificate and installation in a trusted directory (`C:\Program Files\...`).
  3. **Do not** run the entire app as Admin by default (poor UX, UAC prompt on every launch, breaks drag-and-drop).

---

## 10. Password-Field Detection

- **Primary check (UIA):** Query `UIA_IsPasswordPropertyId` on `GetFocusedElement()`. If `true`, **abort insertion** (or refuse dictation/copy only with explicit user confirmation) to avoid leaking or injecting text into password prompts.
- **Secondary heuristic (Win32):** Check `GetWindowLongPtr(hwnd, GWL_STYLE)` for `ES_PASSWORD` on classic Edit controls.
- **Caveat:** Some custom-rendered Electron/web password fields may not set `IsPassword` properly—pair detection with user-controlled "never auto-paste in password managers" allow/deny lists (e.g. Bitwarden, 1Password, KeePass).

---

## 11. Text Insertion Reliability: Direct UIA vs Clipboard + Paste

| Target App Class | Direct UIA (`ValuePattern::SetValue`) | `SendInput` (`KEYEVENTF_UNICODE`) | Clipboard + `Ctrl+V` (Recommended Default) |
| --- | --- | --- | --- |
| **Browsers (Chrome/Edge/Firefox)** | Unreliable in rich editors (`contenteditable`, Google Docs); overwrites whole value. | Works for short text; flaky on fast/long bursts. | **High** reliability across forms, Gmail, Docs, Notion. |
| **Electron (Slack, Discord, VS Code, Notion)** | Often unsupported or read-only (`TextPattern`). | Moderate; can drop chars under load. | **High** reliability. |
| **Terminals (Windows Terminal, PowerShell, cmd)** | Unsupported. | Works well for short single-line commands. | **High** (`Ctrl+Shift+V` or `Ctrl+V` depending on terminal config). |
| **Native Win32 (Notepad, Office)** | Works on plain `Edit` controls. | High for short text. | **High** reliability. |

**Comparison Verdict:**
- **Clipboard + `Ctrl+V` (with clipboard history exclusion + safe restore)** is the **most reliable universal default** across browsers, Electron, and native apps, with terminal-aware handling (`Ctrl+Shift+V` fallback when needed).
- **Direct UIA `ValuePattern`** is a poor primary insertion strategy because it frequently replaces the entire field instead of inserting at the caret and fails on rich editors. Use UIA primarily for **context reading, focus detection, and password-field checks**.

---

## 12. macOS Future Compatibility Notes

- **Global hotkeys:** `CGEventTap` (requires **Accessibility** permission) or Carbon `RegisterEventHotKey` for simple combos.
- **Mic capture:** CoreAudio / `AVAudioEngine` (via `cpal`), requires `NSMicrophoneUsageDescription` + TCC prompt.
- **Text insertion & focus:** Accessibility API (`AXUIElement`) for focused element/password (`AXSecureTextField`) check + `NSPasteboard` (using `org.nspasteboard.TransientType` to skip clipboard history) + `CGEvent` (`Cmd+V`).
- **Floating overlay:** `NSWindow` / `NSPanel` with `nonactivatingPanel`, `floating` window level, and `ignoresMouseEvents = true`.
- **Architecture tip:** Abstract OS integrations behind a small platform trait (`HotkeyProvider`, `AudioCapture`, `FocusInspector`, `TextInserter`, `OverlayWindow`, `TrayController`) so Windows and macOS implementations stay cleanly decoupled.

---

## 13. Sources

- [RegisterHotKey (Microsoft Learn)](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registerhotkey)
- [SetWindowsHookEx / WH_KEYBOARD_LL (Microsoft Learn)](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowshookexw)
- [LowLevelKeyboardProc (Microsoft Learn)](https://learn.microsoft.com/en-us/windows/win32/winmsg/lowlevelkeyboardproc)
- [IUIAutomation::GetFocusedElement (Microsoft Learn)](https://learn.microsoft.com/en-us/windows/win32/api/uiautomationclient/nf-uiautomationclient-iuiautomation-getfocusedelement)
- [IUIAutomationValuePattern (Microsoft Learn)](https://learn.microsoft.com/en-us/windows/win32/api/uiautomationclient/nn-uiautomationclient-iuiautomationvaluepattern)
- [IUIAutomationTextPattern (Microsoft Learn)](https://learn.microsoft.com/en-us/windows/win32/api/uiautomationclient/nn-uiautomationclient-iuiautomationtextpattern)
- [SendInput (Microsoft Learn)](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-sendinput)
- [Extended Window Styles — WS_EX_NOACTIVATE / WS_EX_LAYERED / WS_EX_TRANSPARENT (Microsoft Learn)](https://learn.microsoft.com/en-us/windows/win32/winmsg/extended-window-styles)
- [Shell_NotifyIcon (Microsoft Learn)](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shell_notifyiconw)
- [UI Automation Security Overview / UIPI / uiAccess (Microsoft Learn)](https://learn.microsoft.com/en-us/windows/win32/winauto/uiauto-securityoverview)
