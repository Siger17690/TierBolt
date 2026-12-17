#Requires -RunAsAdministrator
$ErrorActionPreference = "Stop"

$serviceName = "TierBoltService"
if (Get-Service -Name $serviceName -ErrorAction SilentlyContinue) {
    Stop-Service -Name $serviceName -Force -ErrorAction SilentlyContinue
    for ($i = 0; $i -lt 10; $i++) {
        $svc = Get-Service -Name $serviceName -ErrorAction SilentlyContinue
        if (-not $svc -or $svc.Status -eq 'Stopped') { break }
        Start-Sleep -Seconds 1
    }
    sc.exe delete $serviceName
    if ($LASTEXITCODE -ne 0) { throw "sc.exe delete failed with exit code $LASTEXITCODE" }
    Write-Host "TierBoltService stopped and removed."
} else {
    Write-Host "TierBoltService is not installed."
}
