$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
$releaseDir = Join-Path $repoRoot "target\release"
$outDir = Join-Path $repoRoot "target\portable\TierBolt-Portable"

$uiExe = Join-Path $releaseDir "tier-ui.exe"
$svcExe = Join-Path $releaseDir "tier-service.exe"

if (-not (Test-Path $uiExe)) {
    Write-Error "tier-ui.exe not found at $uiExe. Run 'npm.cmd run tauri build' first."
}

New-Item -ItemType Directory -Force -Path $outDir | Out-Null
Copy-Item -Path $uiExe -Destination (Join-Path $outDir "TierBolt.exe") -Force

if (Test-Path $svcExe) {
    Copy-Item -Path $svcExe -Destination (Join-Path $outDir "tier-service.exe") -Force
}

Set-Content -Path (Join-Path $outDir "portable.flag") -Value "portable=true" -Encoding ASCII
Write-Host "Portable package created at: $outDir"
