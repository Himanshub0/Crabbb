# Crabb

100% offline, native Windows speech-to-text utility built in Rust with Win32 APIs, an acrylic/GDI+ floating HUD, **Silero VAD**, and **Moonshine v2 Small (INT8 ONNX)** running locally over `onnxruntime.dll`.

## Install on Windows

Download `Crabb-Setup-0.1.0.exe` from the [Releases](https://github.com/Himanshub0/Crabbb/releases) tab and run it to install Crabb as a Windows app (includes the Start Menu shortcut, optional Desktop shortcut, optional launch at startup, bundled ONNX runtime, and Moonshine v2 Small + Silero VAD models).

## Build from Source

```bat
try-crabb.bat
```

To build the Windows installer (`dist\Crabb-Setup-0.1.0.exe`, requires Inno Setup 6):

```bat
build-installer.bat
```

## Test

```bat
cargo test --manifest-path native\Cargo.toml
python -m unittest -v
```

---

## Upcoming Features (Next Weeks)

From [goals.md](research/crabb_product_goals_master_feature_list.md), the two easiest high-impact additions planned next:

1. **Double-Tap Lock:** Release and tap `Right Alt` again within `260 ms` to latch into hands-free mode without cutting off audio.
2. **Spoken Punctuation:** Native rule-engine support for spoken formatting commands (*"new line"*, *"period"*, *"comma"*, *"question mark"*) in `cleanup.rs`.

---

## Roadmap

We will bring Crabb to **Android** and **Linux** next!
