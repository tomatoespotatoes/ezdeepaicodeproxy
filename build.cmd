@echo off
rem Build/run wrapper for deeplane.
rem
rem Why this exists: this machine has no MSVC (Visual Studio Build Tools are
rem blocked by machine policy), so Rust runs on the GNU target. Rust's bundled
rem GNU toolchain ships ld and dlltool but NOT as.exe, and crates that link via
rem `raw-dylib` (windows-sys, getrandom, parking_lot_core) need dlltool, which
rem in turn shells out to as.exe. Without a real mingw binutils the build fails
rem with "dlltool could not create import library ... CreateProcess".
rem
rem WinLibs provides a full mingw-w64 binutils + gcc; putting its bin directory
rem first on PATH fixes both the assembler and the C compiler rusqlite needs
rem for its bundled SQLite.
setlocal enabledelayedexpansion
set "MINGW="
for /d %%D in ("%LOCALAPPDATA%\Microsoft\WinGet\Packages\BrechtSanders.WinLibs*") do (
    if exist "%%~fD\mingw64\bin\as.exe" set "MINGW=%%~fD\mingw64\bin"
)
if defined MINGW (
    set "PATH=!MINGW!;%PATH%"
) else (
    echo [deeplane] mingw-w64 binutils not found.
    echo [deeplane] install it with:  winget install BrechtSanders.WinLibs.POSIX.UCRT
    exit /b 1
)
if not exist "%USERPROFILE%\.cargo\bin\cargo.exe" (
    echo [deeplane] cargo not found; install Rust first: winget install Rustlang.Rustup
    exit /b 1
)
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
cargo %*
