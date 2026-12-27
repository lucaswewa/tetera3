<#
.SYNOPSIS
Installs Tetera's server, from the release this script is in, as the Windows service Tetera.

.DESCRIPTION
Copies the release into the program folder, where only LocalSystem and the administrators may
change it, and restricts the data root alike, so that no ordinary user may make anything in it;
writes the release's configuration into the data root, unless one is there; installs the
service, which runs as LocalSystem, starts with Windows and is restarted after a failure; and
starts it. Run again, it upgrades what it installed, and keeps the configuration and the data.
It opens Windows Firewall only with -OpenFirewall.

Every step is said, with the command it runs, before it runs; -DryRun says them alone, and
changes nothing. A real run needs an elevated PowerShell. README.md says more.

.PARAMETER DryRun
Says each step, and the command it would run, and changes nothing. Needs no administrator.

.PARAMETER DataRoot
The data root, which holds the configuration, tetera.toml, and the instrument's data:
C:\ProgramData\Tetera.

.PARAMETER ProgramFolder
Where the release is copied, and the service runs from: C:\Program Files\Tetera.

.PARAMETER OpenFirewall
Opens the configuration's port in Windows Firewall, to the server alone, on domain and private
networks, for the lab to reach once the configuration's [network] names an address beyond
this PC.

.PARAMETER NoStart
Installs the service without starting it.

.EXAMPLE
powershell -ExecutionPolicy Bypass -File .\install.ps1 -DryRun

.EXAMPLE
powershell -ExecutionPolicy Bypass -File .\install.ps1
#>
[CmdletBinding()]
param(
    [switch] $DryRun,
    [string] $DataRoot = (Join-Path $env:ProgramData 'Tetera'),
    [string] $ProgramFolder = (Join-Path $env:ProgramFiles 'Tetera'),
    [switch] $OpenFirewall,
    [switch] $NoStart
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'steps.ps1')

$machine = Read-Machine -Release $PSScriptRoot -ProgramFolder $ProgramFolder -DataRoot $DataRoot
$plan = @(Get-InstallPlan -Release $PSScriptRoot -ProgramFolder $ProgramFolder -DataRoot $DataRoot -Machine $machine -OpenFirewall:$OpenFirewall -NoStart:$NoStart -DryRun:$DryRun)
if ($DryRun) {
    Write-Host 'A dry run of install.ps1, which changes nothing: a real run would do this.'
}
try {
    $ran = Invoke-Plan $plan -DryRun:$DryRun
} catch {
    Write-Host "install.ps1 didn't finish: $($_.Exception.Message)"
    exit 1
}
if (-not $ran) { exit 1 }
if ($DryRun) {
    if (-not $machine.Elevated) {
        Write-Host 'A real run needs an administrator: run it from an elevated PowerShell.'
    }
    exit 0
}

$configuration = Join-Path (Get-FullPath $DataRoot) $TeteraConfiguration
$log = Join-Path (Get-FullPath $DataRoot) 'logs\tetera-server.log'
if ($NoStart) {
    Write-Host "Installed the service $TeteraService, not started, on $configuration`: Start-Service $TeteraService starts it."
} else {
    Write-Host "Installed and started the service $TeteraService, on $configuration`: open http://127.0.0.1:$($machine.Port)/ on this PC. Its log is $log."
}
exit 0
