<#
.SYNOPSIS
  Removes the EzDeepAICodeProxy Windows service installed by install.ps1.

.DESCRIPTION
  Stops and deletes the service. By default the install directory (config,
  logs and data\deeplane.sqlite3 with your keys/transcripts) is kept;
  pass -RemoveData to delete it too.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File .\uninstall.ps1

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File .\uninstall.ps1 -RemoveData
#>
[CmdletBinding()]
param(
    [string]$InstallDir = (Join-Path $env:ProgramData "EzDeepAICodeProxy"),
    [string]$ServiceName = "EzDeepAICodeProxy",
    [switch]$RemoveData
)

$ErrorActionPreference = "Stop"

function Test-Admin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = New-Object Security.Principal.WindowsPrincipal($id)
    return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

if (-not (Test-Admin)) {
    Write-Host "Requesting Administrator rights to remove the Windows service..." -ForegroundColor Yellow
    $argList = @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "`"$PSCommandPath`"",
                "-InstallDir", "`"$InstallDir`"", "-ServiceName", $ServiceName)
    if ($RemoveData) { $argList += "-RemoveData" }
    $proc = Start-Process powershell.exe -ArgumentList $argList -Verb RunAs -Wait -PassThru
    exit $proc.ExitCode
}

$svc = Get-Service -Name $ServiceName -ErrorAction SilentlyContinue
if ($svc) {
    if ($svc.Status -ne "Stopped") {
        Write-Host "Stopping $ServiceName..."
        Stop-Service -Name $ServiceName -Force -ErrorAction SilentlyContinue
        $svc.WaitForStatus("Stopped", [TimeSpan]::FromSeconds(20))
    }
    Write-Host "Deleting service $ServiceName..."
    & sc.exe delete $ServiceName | Out-Null
    Write-Host "Service removed."
} else {
    Write-Host "Service $ServiceName is not installed; nothing to remove."
}

if ($RemoveData) {
    if (Test-Path $InstallDir) {
        Write-Host "Removing $InstallDir (including your stored keys and transcripts)..."
        Remove-Item $InstallDir -Recurse -Force
    }
    Write-Host "Done. EzDeepAI Code Proxy fully removed."
} else {
    Write-Host "Kept $InstallDir (config, logs, data\deeplane.sqlite3)."
    Write-Host "Reinstall with .\install.ps1, or delete that folder yourself to wipe everything."
}
