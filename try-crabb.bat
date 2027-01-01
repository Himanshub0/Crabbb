@echo off
setlocal
set "ROOT=%~dp0"
set "EXE=%ROOT%native\target\release\crabb.exe"
set "REL=%ROOT%native\target\release"
set "MODELS=%ROOT%models"
set "APPDATA_MODELS=%LOCALAPPDATA%\Crabb\models"

taskkill /IM crabb.exe /F >nul 2>&1
timeout /t 1 /nobreak >nul

echo Building native Crabb with Telegram TinyASR (INT4 zero-dep)...
cargo build --release --manifest-path "%ROOT%native\Cargo.toml"
if errorlevel 1 (
    echo Build failed.
    pause
    exit /b 1
)

del /Q "%REL%\whisper.dll" "%REL%\parakeet.dll" "%REL%\ggml*.dll" "%REL%\onnxruntime*.dll" >nul 2>&1

if not exist "%REL%\models" mkdir "%REL%\models"
if not exist "%APPDATA_MODELS%" mkdir "%APPDATA_MODELS%"

if exist "%MODELS%\silero_vad.onnx" (
    copy /Y "%MODELS%\silero_vad.onnx" "%REL%\models\" >nul
    copy /Y "%MODELS%\silero_vad.onnx" "%APPDATA_MODELS%\" >nul
)

for %%F in ("%MODELS%\*.tzf") do (
    copy /Y "%%~fF" "%REL%\models\" >nul
    copy /Y "%%~fF" "%APPDATA_MODELS%\" >nul
)

start "" "%EXE%"
