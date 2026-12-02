@echo off
setlocal
REM LOGIX - Windows native build (requires Rust MSVC toolchain + cargo).
REM Output: target\release\logix.exe (+ demos\ next to it)
REM
REM CARGO_TARGET_DIR is pinned to the project's own target/ dir so a global
REM cargo target-dir setting cannot silently redirect the output elsewhere.

set "CARGO_TARGET_DIR=%~dp0target"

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

set "EXE=%CARGO_TARGET_DIR%\release\logix.exe"
if not exist "%EXE%" (
    echo BUILD FAILED: expected output not found: %EXE%
    exit /b 1
)
echo.
echo Built: %EXE%

REM Bundle the demo circuits next to the exe.
if exist "%~dp0demos" (
    if not exist "%CARGO_TARGET_DIR%\release\demos" (
        mkdir "%CARGO_TARGET_DIR%\release\demos" >nul 2>nul
    )
    xcopy "%~dp0demos" "%CARGO_TARGET_DIR%\release\demos\" /E /I /Y >nul
    if errorlevel 1 (
        echo WARNING: could not copy demos\ next to the exe.
        exit /b 1
    )
    echo Demos: %CARGO_TARGET_DIR%\release\demos\
)
