#Requires -RunAsAdministrator
$ErrorActionPreference = "Stop"

$serviceName = "TierBoltService"
if (Get-Service -Name $serviceName -ErrorAction SilentlyContinue) {
    Stop-Service -Name $serviceName -Force -ErrorAction SilentlyContinue
    sc.exe delete $serviceName
    Write-Host "TierBoltService stopped and removed."
} else {
    Write-Host "TierBoltService is not installed."
}
