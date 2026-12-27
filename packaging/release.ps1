<#
.SYNOPSIS
Builds a release of Tetera into a folder of its own: the server, the app, the configuration,
the install and uninstall scripts, and the build's record.

.DESCRIPTION
Builds the server with Cargo, from Cargo.lock as it is, and the app with npm, from its lock;
then lays out Tetera-<version> in -Out:

    tetera-server.exe        the server, which runs as the service
    web\dist\                the app it serves at /
    tetera.toml              the configuration install.ps1 writes into the data root
    install.ps1, uninstall.ps1, steps.ps1
    README.md                how to install, upgrade and uninstall it
    BUILD.md                 the commit it was built from, and the licences of what it is made of
    LICENSE, THIRD_PARTY_NOTICES.md, licenses\

It runs from the repository it is in, and changes nothing outside it but -Out. README.md says
more.

.PARAMETER Out
Where the release's folder is made: target\release-package in the repository. A release of
the same version made there before is replaced.

.PARAMETER CargoProfile
Cargo's profile for the server: release, or debug for a quicker build to try the scripts on.

.PARAMETER NoBuild
Lays out what was built before, without building again.

.EXAMPLE
powershell -ExecutionPolicy Bypass -File packaging\release.ps1
#>
[CmdletBinding()]
param(
    [string] $Out = '',
    [ValidateSet('release', 'debug')] [string] $CargoProfile = 'release',
    [switch] $NoBuild
)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'record.ps1')
$root = Split-Path -Parent $PSScriptRoot
$web = Join-Path $root 'web'
if (-not $Out) { $Out = Join-Path $root 'target\release-package' }

function Invoke-Tool {
    # Runs a tool in $In, saying it first, and stops if it fails.
    param([string] $In, [string] $Program, [string[]] $Arguments)
    Write-Host "- in $In, runs: $Program $($Arguments -join ' ')"
    Push-Location -LiteralPath $In
    try {
        & $Program @Arguments
        if ($LASTEXITCODE -ne 0) { throw "$Program $($Arguments -join ' ') ended with $LASTEXITCODE" }
    } finally {
        Pop-Location
    }
}

function Get-ToolOutput {
    # What a tool prints, run in $In, as one text; it stops if the tool fails.
    param([string] $In, [string] $Program, [string[]] $Arguments)
    Push-Location -LiteralPath $In
    try {
        $said = & $Program @Arguments
        if ($LASTEXITCODE -ne 0) { throw "$Program $($Arguments -join ' ') ended with $LASTEXITCODE" }
        return (@($said) -join "`n")
    } finally {
        Pop-Location
    }
}

try {
    if (-not $NoBuild) {
        $build = @('build', '--package', 'tetera-server', '--bin', 'tetera-server', '--locked')
        if ($CargoProfile -eq 'release') { $build += '--release' }
        Invoke-Tool -In $root -Program 'cargo' -Arguments $build
        Invoke-Tool -In $web -Program 'npm.cmd' -Arguments @('ci')
        Invoke-Tool -In $web -Program 'npm.cmd' -Arguments @('run', 'gen')
        Invoke-Tool -In $web -Program 'npm.cmd' -Arguments @('run', 'build')
    }

    # What it is built from.
    $target = ((Get-ToolOutput -In $root -Program 'rustc' -Arguments @('-vV')) -split "`n" | Where-Object { $_ -match '^host: ' }) -replace '^host: ', ''
    $metadata = Read-Json (Get-ToolOutput -In $root -Program 'cargo' -Arguments @('metadata', '--format-version', '1', '--locked', '--offline', '--filter-platform', $target.Trim()))
    $server = @(@($metadata['packages']) | Where-Object { $_['name'] -eq 'tetera-server' -and @($metadata['workspace_members']) -contains $_['id'] })[0]
    $version = [string]$server['version']
    $record = Format-BuildRecord -Version $version `
        -Commit (Get-ToolOutput -In $root -Program 'git' -Arguments @('rev-parse', 'HEAD')) `
        -Committed (Get-ToolOutput -In $root -Program 'git' -Arguments @('log', '-1', '--format=%cI')) `
        -Built (Get-Date -Format 'yyyy-MM-dd') -CargoProfile $CargoProfile `
        -Changes (Get-Changes (Get-ToolOutput -In $root -Program 'git' -Arguments @('status', '--porcelain'))) `
        -Crates (Get-ServerCrates -Metadata $metadata) `
        -Packages (Get-AppPackages -Lock (Read-Json ([System.IO.File]::ReadAllText((Join-Path $web 'package-lock.json')))))

    # The release's folder.
    $program = Join-Path ([string]$metadata['target_directory']) "$CargoProfile\tetera-server.exe"
    $app = Join-Path $web 'dist'
    foreach ($needed in @($program, (Join-Path $app 'index.html'))) {
        if (-not (Test-Path -LiteralPath $needed -PathType Leaf)) { throw "$needed isn't built: run this without -NoBuild" }
    }
    $release = Join-Path $Out "Tetera-$version"
    if (Test-Path -LiteralPath $release) {
        Write-Host "- removes the release made before, $release"
        Remove-Item -LiteralPath $release -Recurse -Force
    }
    Write-Host "- lays out $release"
    New-Item -ItemType Directory -Path (Join-Path $release 'web') | Out-Null
    Copy-Item -LiteralPath $program -Destination $release
    Copy-Item -LiteralPath $app -Destination (Join-Path $release 'web') -Recurse
    foreach ($file in @('tetera.toml', 'install.ps1', 'uninstall.ps1', 'steps.ps1', 'README.md')) {
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot $file) -Destination $release
    }
    foreach ($file in @('LICENSE', 'THIRD_PARTY_NOTICES.md')) {
        Copy-Item -LiteralPath (Join-Path $root $file) -Destination $release
    }
    Copy-Item -LiteralPath (Join-Path $root 'licenses') -Destination $release -Recurse
    [System.IO.File]::WriteAllText((Join-Path $release 'BUILD.md'), $record, (New-Object System.Text.UTF8Encoding($false)))
} catch {
    Write-Host "release.ps1 didn't finish: $($_.Exception.Message)"
    exit 1
}
Write-Host "Made the release $release. Its install.ps1, from an elevated PowerShell, installs it; with -DryRun, it says what it would do."
exit 0
