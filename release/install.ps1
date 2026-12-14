<#
.SYNOPSIS
  Installs EzDeepAI Code Proxy as a Windows service (auto-start, no window).

.DESCRIPTION
  Copies ezdeepaicodeproxy.exe + deeplane.toml to the install directory,
  registers the EzDeepAICodeProxy service pointing at
  "<exe> --service --config <deeplane.toml>", sets crash-restart recovery,
  starts it, and waits until http://127.0.0.1:6967/healthz answers.

  Afterwards: open http://127.0.0.1:6967/ and add your DeepAI API key once
  on the Keys page (free models cost 0 Theos; no key = no upstream calls).
  Your client tools then use:
    OpenAI base     http://127.0.0.1:6967/v1
    Anthropic base  http://127.0.0.1:6967

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File .\install.ps1

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File .\install.ps1 -ApiKey sk-...

.NOTES
  Requires Administrator (it registers a service). It re-launches itself
  elevated when needed. Re-running it upgrades in place: your config edits
  and data\deeplane.sqlite3 (keys, transcripts) are preserved.
#>
[CmdletBinding()]
param(
    [string]$InstallDir = (Join-Path $env:ProgramData "EzDeepAICodeProxy"),
    [string]$ServiceName = "EzDeepAICodeProxy",
    [int]$Port = 6967,
    [string]$ApiKey = "",
    [switch]$NoStart
)

$ErrorActionPreference = "Stop"

# PowerShell 5.1 mangles literal quotes when passing arguments to native
# exes, and sc.exe chokes on that (exit 1639). Build the sc.exe command
# line ourselves so binPath= "..." reaches sc.exe exactly as written.
function Invoke-Sc {
    param([string[]]$ScArgs)
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = "$env:SystemRoot\System32\sc.exe"
    $psi.Arguments = ($ScArgs -join " ")
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $proc = [System.Diagnostics.Process]::Start($psi)
    $stdout = $proc.StandardOutput.ReadToEnd()
    $stderr = $proc.StandardError.ReadToEnd()
    $proc.WaitForExit()
    if ($stdout) { Write-Host $stdout.Trim() }
    if ($stderr) { Write-Host $stderr.Trim() -ForegroundColor DarkYellow }
    return $proc.ExitCode
}

function Test-Admin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = New-Object Security.Principal.WindowsPrincipal($id)
    return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

if (-not (Test-Admin)) {
    Write-Host "Requesting Administrator rights to register the Windows service..." -ForegroundColor Yellow
    $argList = @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "`"$PSCommandPath`"",
                "-InstallDir", "`"$InstallDir`"", "-ServiceName", $ServiceName, "-Port", $Port)
    if ($ApiKey) { $argList += @("-ApiKey", "`"$ApiKey`"") }
    if ($NoStart) { $argList += "-NoStart" }
    $proc = Start-Process powershell.exe -ArgumentList $argList -Verb RunAs -Wait -PassThru
    exit $proc.ExitCode
}

$srcDir = $PSScriptRoot
$exeSrc = Join-Path $srcDir "ezdeepaicodeproxy.exe"
if (-not (Test-Path $exeSrc)) {
    $alt = Join-Path $srcDir "deeplane.exe"
    if (Test-Path $alt) { $exeSrc = $alt } else {
        throw "ezdeepaicodeproxy.exe not found next to install.ps1 (looked in $srcDir). Build it with scripts\build-release.ps1 first."
    }
}
$exeDst = Join-Path $InstallDir "ezdeepaicodeproxy.exe"
$cfgDst = Join-Path $InstallDir "deeplane.toml"
$cfgSrc = Join-Path $srcDir "deeplane.toml"

Write-Host "Installing EzDeepAI Code Proxy -> $InstallDir" -ForegroundColor Cyan

$existing = Get-Service -Name $ServiceName -ErrorAction SilentlyContinue
if ($existing -and $existing.Status -ne "Stopped") {
    Write-Host "Stopping existing $ServiceName service..."
    Stop-Service -Name $ServiceName -Force -ErrorAction SilentlyContinue
    $existing.WaitForStatus("Stopped", [TimeSpan]::FromSeconds(20))
}

New-Item -ItemType Directory -Force -Path $InstallDir, (Join-Path $InstallDir "data"), (Join-Path $InstallDir "logs") | Out-Null
Copy-Item $exeSrc $exeDst -Force
if (-not (Test-Path $cfgDst)) {
    if (Test-Path $cfgSrc) {
        Copy-Item $cfgSrc $cfgDst
    } else {
        @"
[server]
host = "127.0.0.1"
port = $Port
open_browser = false
trust_loopback = true
[guard]
context_cap = 40000
output_cap = 8192
[store]
path = "data/deeplane.sqlite3"
"@ | Set-Content $cfgDst -Encoding UTF8
    }
    if ($Port -ne 6967) {
        (Get-Content $cfgDst -Raw) -replace "(?m)^port\s*=\s*\d+", "port = $Port" | Set-Content $cfgDst -Encoding UTF8
    }
    Write-Host "Config written: $cfgDst"
} else {
    Write-Host "Keeping existing config: $cfgDst"
}

# The service runs as LocalSystem; it must be able to write data\ and logs\.
& icacls.exe $InstallDir /grant "*S-1-5-18:(OI)(CI)F" "*S-1-5-32-544:(OI)(CI)F" /T /Q | Out-Null

$binPathQuoted = 'binPath= "{0}"' -f ("$exeDst --service --config $cfgDst")
$displayQuoted = 'DisplayName= "EzDeepAI Code Proxy (free models only)"'
if ($existing) {
    Write-Host "Updating existing service $ServiceName..."
    $code = Invoke-Sc @("config", $ServiceName, $binPathQuoted, "start= auto", $displayQuoted)
    if ($code -ne 0) { throw "sc.exe config failed with exit code $code" }
} else {
    Write-Host "Creating service $ServiceName..."
    $code = Invoke-Sc @("create", $ServiceName, $binPathQuoted, "start= auto", $displayQuoted, "obj= LocalSystem")
    if ($code -ne 0) { throw "sc.exe create failed with exit code $code" }
}
$null = Invoke-Sc @("description", $ServiceName, '"Local gateway to the DeepAI Code lane. Serves free (0-Theos) models only on http://127.0.0.1:6967 (OpenAI and Anthropic dialects). No window needed."')
# Restart on crash, a few times, so a dead gateway does not stay dead.
$null = Invoke-Sc @("failure", $ServiceName, "reset=", "86400", "actions=", "restart/60000/restart/60000/restart/60000")

if ($ApiKey) {
    $regPath = "HKLM:\SYSTEM\CurrentControlSet\Services\$ServiceName"
    New-ItemProperty -Path $regPath -Name Environment -Value @("DEEPAI_API_KEY=$ApiKey") -PropertyType MultiString -Force | Out-Null
    Write-Host "DEEPAI_API_KEY set in the service environment (used on empty DB, then stored)."
}

if (-not $NoStart) {
    Write-Host "Starting $ServiceName..."
    Start-Service -Name $ServiceName
    $health = "http://127.0.0.1:$Port/healthz"
    $ok = $false
    foreach ($attempt in 1..30) {
        Start-Sleep -Seconds 1
        try {
            $resp = Invoke-RestMethod -Uri $health -TimeoutSec 2
            if ($resp.ok) { $ok = $true; break }
        } catch { }
    }
    if (-not $ok) {
        $svc = Get-Service -Name $ServiceName -ErrorAction SilentlyContinue
        throw "Service did not answer $health within 30s (status: $($svc.Status)). Log: $(Join-Path $InstallDir 'logs\deeplane-service.log')"
    }
    Write-Host ""
    Write-Host "EzDeepAI Code Proxy is running as the '$ServiceName' Windows service." -ForegroundColor Green
}

Write-Host ""
Write-Host "  Web UI / control room : http://127.0.0.1:$Port/"
Write-Host "  OpenAI base URL       : http://127.0.0.1:$Port/v1"
Write-Host "  Anthropic base URL    : http://127.0.0.1:$Port"
Write-Host "  Service               : $ServiceName (auto-start, LocalSystem)"
Write-Host "  Installed to          : $InstallDir"
Write-Host "  Log                   : $(Join-Path $InstallDir 'logs\deeplane-service.log')"
Write-Host ""
Write-Host "Next step (once): open the Web UI -> Keys -> add your DeepAI API key."
Write-Host "Only free (0-Theos) models are served; everything else is refused."
Write-Host "Manage with: sc.exe stop $ServiceName | sc.exe start $ServiceName | .\uninstall.ps1"
