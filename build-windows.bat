@echo off
setlocal enabledelayedexpansion

REM FasterMilender — 1-click Windows helper script
REM Usage:
REM   build-windows.bat init      (Generate sample English Shorts project)
REM   build-windows.bat dev       (Run Rust bridge + Vite dev viewport)
REM   build-windows.bat build     (Build CLI + Frontend + Tauri Windows installer)
REM   build-windows.bat release   (Same as build)

set CMD=%1
if "%CMD%"=="" set CMD=dev

if /I "%CMD%"=="init" (
    cargo run --release -p fastermilender -- init examples\the-locked-basement --title "The Locked Basement"
    exit /b %ERRORLEVEL%
)

if /I "%CMD%"=="dev" (
    echo [FasterMilender] Building fastermilender CLI and starting bridge on http://127.0.0.1:17420 ...
    start "FasterMilender Bridge" cmd /k "cargo run -p fastermilender -- serve examples\the-locked-basement"
    if not exist "node_modules" call npm install
    echo [FasterMilender] Starting Vite dev server on http://localhost:5173 ...
    call npm run dev
    exit /b %ERRORLEVEL%
)

if /I "%CMD%"=="build" goto do_build
if /I "%CMD%"=="release" goto do_build

echo Unknown command: %CMD%
exit /b 1

:do_build
echo [FasterMilender] Installing frontend dependencies...
call npm install
echo [FasterMilender] Building TypeScript + Vite bundle...
call npm run build
echo [FasterMilender] Building fastermilender.exe CLI/MCP server...
cargo build --release -p fastermilender
echo [FasterMilender] Building Tauri v2 Windows Desktop App...
npx @tauri-apps/cli@2 build
echo [FasterMilender] Done! Check target\release\fastermilender.exe and src-tauri\target\release\bundle\
exit /b %ERRORLEVEL%
