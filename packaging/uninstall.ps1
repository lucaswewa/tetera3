<#
.SYNOPSIS
Uninstalls the Windows service Tetera, and removes its program folder. Keeps the data root.

.DESCRIPTION
Stops the service, uninstalls it, removes Windows Firewall's rule Tetera if install.ps1 made
one, and removes the program folder install.ps1 copied the release into. The data root, with
the configuration, the settings, the datasets, the logs and the lab's token, is kept, for the
next install: remove it by hand once nothing in it is wanted.

Every step is said, with the command it runs, before it runs; -DryRun says them alone, and
changes nothing. A real run needs an elevated PowerShell. README.md says more.

.PARAMETER DryRun
Says each step, and the command it would run, and changes nothing. Needs no administrator.

.PARAMETER ProgramFolder
The program folder install.ps1 copied the release into: C:\Program Files\Tetera.

.PARAMETER DataRoot
The data root, which is kept, if the service isn't installed to name it: C:\ProgramData\Tetera.

.EXAMPLE
powershell -ExecutionPolicy Bypass -File .\uninstall.ps1 -DryRun
#>
[CmdletBinding()]
param(
    [switch] $DryRun,
    [string] $ProgramFolder = (Join-Path $env:ProgramFiles 'Tetera'),
    [string] $DataRoot = (Join-Path $env:ProgramData 'Tetera')
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'steps.ps1')

$machine = Read-Machine -Release $PSScriptRoot -ProgramFolder $ProgramFolder -DataRoot $DataRoot
$plan = @(Get-UninstallPlan -ProgramFolder $ProgramFolder -DataRoot $DataRoot -Machine $machine -DryRun:$DryRun)
if ($DryRun) {
    Write-Host 'A dry run of uninstall.ps1, which changes nothing: a real run would do this.'
}
try {
    $ran = Invoke-Plan $plan -DryRun:$DryRun
} catch {
    Write-Host "uninstall.ps1 didn't finish: $($_.Exception.Message)"
    exit 1
}
if (-not $ran) { exit 1 }
if ($DryRun) {
    if (-not $machine.Elevated) {
        Write-Host 'A real run needs an administrator: run it from an elevated PowerShell.'
    }
    exit 0
}
Write-Host "Uninstalled the service $TeteraService. Its data root is kept."
exit 0
