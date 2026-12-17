#Requires -RunAsAdministrator
$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
$exePath = Join-Path $repoRoot "target\release\tier-service.exe"

if (-not (Test-Path $exePath)) {
    Write-Error "tier-service.exe not found at $exePath. Run 'cargo build --release -p tier-service' first."
}

$serviceName = "TierBoltService"
if (Get-Service -Name $serviceName -ErrorAction SilentlyContinue) {
    Write-Host "Stopping existing $serviceName..."
    Stop-Service -Name $serviceName -Force -ErrorAction SilentlyContinue
    sc.exe delete $serviceName | Out-Null
    Start-Sleep -Seconds 1
}

sc.exe create $serviceName binPath= "`"$exePath`"" start= auto DisplayName= "TierBolt Storage Tiering Service"
sc.exe description $serviceName "Privileged background service for TierBolt NTFS Symlinks, WOF compression, LRU watcher, and Shader Cache RAMDisk."
sc.exe start $serviceName
Write-Host "TierBoltService installed and started."
