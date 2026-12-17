#Requires -RunAsAdministrator
$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
$sourceExe = Join-Path $repoRoot "target\release\tier-service.exe"

if (-not (Test-Path $sourceExe)) {
    Write-Error "tier-service.exe not found at $sourceExe. Run 'cargo build --release -p tier-service' first."
}

$serviceName = "TierBoltService"
if (Get-Service -Name $serviceName -ErrorAction SilentlyContinue) {
    Write-Host "Stopping existing $serviceName..."
    Stop-Service -Name $serviceName -Force -ErrorAction SilentlyContinue
    sc.exe delete $serviceName | Out-Null
    for ($i = 0; $i -lt 15; $i++) {
        if (-not (Get-Service -Name $serviceName -ErrorAction SilentlyContinue)) { break }
        Start-Sleep -Seconds 1
    }
}

# Install binary into %ProgramFiles%\TierBolt so non-admin users cannot replace a LocalSystem binary
$installDir = Join-Path $env:ProgramFiles "TierBolt"
New-Item -ItemType Directory -Path $installDir -Force | Out-Null
$installedExe = Join-Path $installDir "tier-service.exe"
Copy-Item -Path $sourceExe -Destination $installedExe -Force

sc.exe create $serviceName binPath= "`"$installedExe`"" start= auto obj= LocalSystem DisplayName= "TierBolt Storage Tiering Service"
if ($LASTEXITCODE -ne 0) { throw "sc.exe create failed with exit code $LASTEXITCODE" }

sc.exe description $serviceName "Privileged background service for TierBolt NTFS Symlinks, WOF compression, LRU watcher, and Shader Cache RAMDisk."
if ($LASTEXITCODE -ne 0) { throw "sc.exe description failed with exit code $LASTEXITCODE" }

sc.exe failure $serviceName reset= 86400 actions= restart/5000/restart/15000/restart/30000
if ($LASTEXITCODE -ne 0) { Write-Warning "sc.exe failure policy returned exit code $LASTEXITCODE" }

sc.exe start $serviceName
if ($LASTEXITCODE -ne 0) { throw "sc.exe start failed with exit code $LASTEXITCODE" }

Write-Host "TierBoltService installed at $installedExe and started."
