<#
.SYNOPSIS
  Builds the Web UI + the gateway-only (service) exe and ships it organized
  into release\: ezdeepaicodeproxy.exe, install.ps1, uninstall.ps1,
  deeplane.toml, README.txt and SHA256SUMS.txt.

.DESCRIPTION
  Requires: Node 20+, Rust with the x86_64-pc-windows-gnu target, and
  mingw-w64 on PATH (winget install BrechtSanders.WinLibs.POSIX.UCRT).
  This machine has no MSVC linker, hence the GNU target, same as build.cmd.
#>
[CmdletBinding()]
param()

$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

# mingw-w64 binutils (as/dlltool/gcc) — mirrors build.cmd.
$mingw = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages" -Directory -ErrorAction SilentlyContinue |
    Where-Object Name -like "BrechtSanders.WinLibs*" |
    ForEach-Object { Join-Path $_.FullName "mingw64\bin" } |
    Where-Object { Test-Path (Join-Path $_ "as.exe") } |
    Select-Object -First 1
if (-not $mingw) {
    throw "mingw-w64 not found. Install it: winget install BrechtSanders.WinLibs.POSIX.UCRT"
}
$env:PATH = "$mingw;$env:USERPROFILE\.cargo\bin;$env:PATH"

Write-Host "[1/4] Building the Web UI (embedded into the exe)..."
Push-Location ui
try {
    if (-not (Test-Path node_modules)) { npm install }
    npm run build
    if ($LASTEXITCODE -ne 0) { throw "UI build failed" }
} finally { Pop-Location }

Write-Host "[2/4] Building ezdeepaicodeproxy.exe (gateway only, no window)..."
cargo build --release --no-default-features --target x86_64-pc-windows-gnu
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

Write-Host "[3/4] Shipping into release\..."
$dest = Join-Path $root "release"
New-Item -ItemType Directory -Force $dest | Out-Null
Copy-Item "target\x86_64-pc-windows-gnu\release\deeplane.exe" (Join-Path $dest "ezdeepaicodeproxy.exe") -Force

Write-Host "[4/4] Checksums..."
$hash = (Get-FileHash (Join-Path $dest "ezdeepaicodeproxy.exe") -Algorithm SHA256).Hash.ToLowerInvariant()
"$hash  ezdeepaicodeproxy.exe" | Set-Content (Join-Path $dest "SHA256SUMS.txt") -Encoding ASCII

Write-Host ""
Write-Host "Shipped to release\ :" -ForegroundColor Green
Get-ChildItem $dest | ForEach-Object { Write-Host ("  {0,-24} {1,10:N0} bytes" -f $_.Name, $_.Length) }
Write-Host ""
Write-Host "Install on this machine:  powershell -ExecutionPolicy Bypass -File release\install.ps1"
