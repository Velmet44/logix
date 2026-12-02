@echo off
setlocal
REM LOGIX - Windows native build (requires Rust MSVC toolchain + cargo).
REM Output: target\release\logix.exe

where cargo >nul 2>nul
if errorlevel 1 (
    echo ERROR: cargo not found. Install Rust from https://rustup.rs/ and reopen this shell.
    exit /b 1
)

echo Building logix (release)...
cargo build --release
if errorlevel 1 (
    echo BUILD FAILED.
    exit /b 1
)

if exist "target\release\logix.exe" (
    echo.
    echo Built: target\release\logix.exe
) else (
    echo WARNING: build reported success but target\release\logix.exe was not found.
    exit /b 1
)
