# The build's record (P2.15, P1.18): what a release of Tetera is built from, written into it
# as BUILD.md. It names the commit the release was built from, and the licences of what it
# is made of: the server's crates, as `cargo metadata` gives them for the target built, as
# Tetera's build script did (Tetera at 407aeb6, crates/tetera-server/build.rs), and the
# app's packages, as npm's lock gives them. THIRD_PARTY_NOTICES.md gives the C libraries
# built in.
#
# The functions read what git, cargo and npm say, as text: release.ps1 runs the tools, and
# the tests give them text they make up. Dot-sourced by release.ps1 and the tests. Written for
# Windows PowerShell 5.1, in ASCII alone.

Set-StrictMode -Version 2.0

function Read-Json {
    # JSON as dictionaries and arrays, by .NET's own reader: 5.1's ConvertFrom-Json refuses
    # the empty key that npm's lock names the app itself by.
    param([Parameter(Mandatory = $true)] [string] $Text)
    Add-Type -AssemblyName System.Web.Extensions
    $serializer = New-Object System.Web.Script.Serialization.JavaScriptSerializer
    $serializer.MaxJsonLength = [int]::MaxValue
    $serializer.RecursionLimit = 1000
    return , $serializer.DeserializeObject($Text)
}

function Get-PackageLicence {
    # A package's licence as it names it, or where its own text is, or that it names none.
    param([Parameter(Mandatory = $true)] $Package, [string] $Key = 'license')
    $licence = $Package[$Key]
    if ($licence -is [string] -and $licence) { return $licence }
    if ($null -ne $licence -and -not ($licence -is [string])) {
        $named = @($licence | ForEach-Object {
                if ($_ -is [string]) { $_ } elseif ($null -ne $_['type']) { [string]$_['type'] }
            }) | Where-Object { $_ }
        if (@($named).Count -gt 0) { return (@($named) -join ' OR ') }
    }
    $file = $Package['license_file']
    if ($file) { return "its own, in $(Split-Path -Leaf ([string]$file))" }
    return 'none named'
}

function Get-ServerCrates {
    # The crates outside the workspace that the server's normal dependencies reach, each once,
    # with its version and its licence, sorted: from what `cargo metadata --filter-platform`
    # says, which holds the dependencies of the target built alone. Build and development
    # dependencies aren't built into the server, so they aren't followed.
    param([Parameter(Mandatory = $true)] $Metadata, [string] $Server = 'tetera-server')
    $members = @($Metadata['workspace_members'])
    $me = @(@($Metadata['packages']) | Where-Object { $_['name'] -eq $Server -and $members -contains $_['id'] })
    if ($me.Count -eq 0) { throw "cargo metadata names no $Server in the workspace" }
    $nodes = @{}
    foreach ($node in @($Metadata['resolve']['nodes'])) { $nodes[[string]$node['id']] = $node }
    $reached = New-Object System.Collections.Generic.List[string]
    $seen = New-Object 'System.Collections.Generic.HashSet[string]'
    [void]$seen.Add([string]$me[0]['id'])
    $reached.Add([string]$me[0]['id'])
    for ($at = 0; $at -lt $reached.Count; $at++) {
        $node = $nodes[$reached[$at]]
        if ($null -eq $node) { continue }
        foreach ($dep in @($node['deps'])) {
            $normal = @(@($dep['dep_kinds']) | Where-Object { $null -eq $_['kind'] }).Count -gt 0
            if ($normal -and $seen.Add([string]$dep['pkg'])) { $reached.Add([string]$dep['pkg']) }
        }
    }
    $crates = @(@($Metadata['packages']) | Where-Object {
            $seen.Contains([string]$_['id']) -and $members -notcontains $_['id']
        } | ForEach-Object {
            [pscustomobject]@{ Name = [string]$_['name']; Version = [string]$_['version']; Licence = (Get-PackageLicence $_) }
        })
    return @($crates | Sort-Object Name, Version)
}

function Get-AppPackages {
    # The packages the app's build is made from, each once, with its version and its licence,
    # sorted: each in npm's lock but the app itself and the tools that build and test it,
    # which the lock marks dev.
    param([Parameter(Mandatory = $true)] $Lock)
    $packages = $Lock['packages']
    if ($null -eq $packages) { throw "npm's lock has no packages: it isn't lockfileVersion 2 or 3" }
    $found = @{}
    foreach ($key in @($packages.Keys)) {
        if (-not $key) { continue }
        $entry = $packages[$key]
        if ($entry['dev'] -or $entry['link']) { continue }
        $name = [string]$entry['name']
        if (-not $name) {
            $at = $key.LastIndexOf('node_modules/')
            if ($at -ge 0) { $name = $key.Substring($at + 'node_modules/'.Length) } else { $name = $key }
        }
        $version = [string]$entry['version']
        $found["$name@$version"] = [pscustomobject]@{ Name = $name; Version = $version; Licence = (Get-PackageLicence $entry) }
    }
    return @($found.Values | Sort-Object Name, Version)
}

function Get-Changes {
    # What `git status --porcelain` lists as changed and not committed, a line each.
    param([AllowEmptyString()] [string] $Status)
    return @(($Status -split "`r?`n") | Where-Object { $_.Trim() })
}

function Format-Cell {
    param([AllowEmptyString()] [string] $Text)
    return $Text.Replace('|', '\|')
}

function Format-BuildRecord {
    # BUILD.md: what the release was built from.
    param(
        [Parameter(Mandatory = $true)] [string] $Version,
        [Parameter(Mandatory = $true)] [string] $Commit,
        [Parameter(Mandatory = $true)] [string] $Committed,
        [Parameter(Mandatory = $true)] [string] $Built,
        [Parameter(Mandatory = $true)] [string] $CargoProfile,
        [AllowEmptyCollection()] [string[]] $Changes = @(),
        [AllowEmptyCollection()] [object[]] $Crates = @(),
        [AllowEmptyCollection()] [object[]] $Packages = @()
    )
    # A list a function gave as nothing is bound as $null: each is a list again.
    $Changes = @($Changes | Where-Object { $_ })
    $Crates = @($Crates | Where-Object { $null -ne $_ })
    $Packages = @($Packages | Where-Object { $null -ne $_ })
    $lines = New-Object System.Collections.Generic.List[string]
    $lines.Add('# What this release of Tetera is built from')
    $lines.Add('')
    $lines.Add("Tetera $Version, built on $Built in Cargo's $CargoProfile profile, from the commit ``$Commit``, committed $Committed.")
    $lines.Add('')
    if ($Changes.Count -eq 0) {
        $lines.Add('Nothing was changed since that commit.')
    } else {
        $changed = "$($Changes.Count) changes"
        if ($Changes.Count -eq 1) { $changed = 'a change' }
        $lines.Add("It was built with $changed not committed, as ``git status --porcelain`` listed them, so the commit alone doesn't make it again:")
        $lines.Add('')
        foreach ($change in $Changes) { $lines.Add("    $change") }
    }
    $lines.Add('')
    $lines.Add("Tetera's own code is under the MIT licence, in LICENSE. What it is made of besides:")
    $lines.Add('')
    $lines.Add("- **The server's crates,** $($Crates.Count) of them, below, each with the licence its own Cargo.toml names.")
    $lines.Add("- **The app's packages,** $($Packages.Count) of them, below, each with the licence npm's lock names. The tools that build and test the app aren't in it, and aren't listed.")
    $lines.Add('- **The C libraries built into the server, and the API pages it serves,** in THIRD_PARTY_NOTICES.md, with their licences in licenses\.')
    $lines.Add('')
    $lines.Add("## The server's crates")
    $lines.Add('')
    $lines.Add('| Crate | Version | Licence |')
    $lines.Add('|---|---|---|')
    foreach ($crate in $Crates) {
        $lines.Add("| $(Format-Cell $crate.Name) | $(Format-Cell $crate.Version) | $(Format-Cell $crate.Licence) |")
    }
    $lines.Add('')
    $lines.Add("## The app's packages")
    $lines.Add('')
    $lines.Add('| Package | Version | Licence |')
    $lines.Add('|---|---|---|')
    foreach ($package in $Packages) {
        $lines.Add("| $(Format-Cell $package.Name) | $(Format-Cell $package.Version) | $(Format-Cell $package.Licence) |")
    }
    return (($lines.ToArray()) -join "`n") + "`n"
}
