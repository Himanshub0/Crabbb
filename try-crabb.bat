@echo off
setlocal
set "ROOT=%~dp0"
set "EXE=%ROOT%native\target\release\crabb.exe"
set "REL=%ROOT%native\target\release"
set "ORT_LIB=%ROOT%vendor\onnxruntime\lib"
set "MODELS=%ROOT%models"
set "APPDATA_MODELS=%LOCALAPPDATA%\Crabb\models"

taskkill /IM crabb.exe /F >nul 2>&1
timeout /t 1 /nobreak >nul

echo Building native Crabb with Moonshine v2 Small (INT8 ONNX)...
cargo build --release --manifest-path "%ROOT%native\Cargo.toml"
if errorlevel 1 (
    echo Build failed.
    pause
    exit /b 1
)

del /Q "%REL%\whisper.dll" "%REL%\parakeet.dll" "%REL%\ggml*.dll" >nul 2>&1

if exist "%ORT_LIB%\onnxruntime.dll" (
    copy /Y "%ORT_LIB%\onnxruntime.dll" "%REL%\" >nul
)
if exist "%ORT_LIB%\onnxruntime_providers_shared.dll" (
    copy /Y "%ORT_LIB%\onnxruntime_providers_shared.dll" "%REL%\" >nul
)

if exist "%MODELS%\silero_vad.onnx" (
    if not exist "%REL%\models" mkdir "%REL%\models"
    copy /Y "%MODELS%\silero_vad.onnx" "%REL%\models\" >nul
    if not exist "%APPDATA_MODELS%" mkdir "%APPDATA_MODELS%"
    copy /Y "%MODELS%\silero_vad.onnx" "%APPDATA_MODELS%\" >nul
)

if exist "%MODELS%\moonshine-v2-small\frontend.onnx" (
    if not exist "%REL%\models\moonshine-v2-small" mkdir "%REL%\models\moonshine-v2-small"
    copy /Y "%MODELS%\moonshine-v2-small\*" "%REL%\models\moonshine-v2-small\" >nul
    if not exist "%APPDATA_MODELS%\moonshine-v2-small" mkdir "%APPDATA_MODELS%\moonshine-v2-small"
    copy /Y "%MODELS%\moonshine-v2-small\*" "%APPDATA_MODELS%\moonshine-v2-small\" >nul
)

start "" "%EXE%"
