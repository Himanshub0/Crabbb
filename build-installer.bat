@echo off
setlocal
set "ROOT=%~dp0"

echo [1/2] Building Crabb release binary...
cargo build --release --manifest-path "%ROOT%native\Cargo.toml"
if errorlevel 1 (
    echo Cargo build failed.
    exit /b 1
)

set "ISCC="
if exist "%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe" set "ISCC=%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe"
if not defined ISCC if exist "%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe" set "ISCC=%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe"
if not defined ISCC if exist "%ProgramFiles%\Inno Setup 6\ISCC.exe" set "ISCC=%ProgramFiles%\Inno Setup 6\ISCC.exe"

if not defined ISCC (
    echo ERROR: Inno Setup 6 ^(ISCC.exe^) not found.
    echo Install it with: winget install JRSoftware.InnoSetup
    exit /b 1
)

echo [2/2] Building Windows installer via Inno Setup...
"%ISCC%" "%ROOT%installer\crabb.iss"
if errorlevel 1 (
    echo Installer build failed.
    exit /b 1
)

echo.
echo Done! Installer created in "%ROOT%dist\"
dir /b "%ROOT%dist\*.exe"
