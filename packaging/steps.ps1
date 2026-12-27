# What install.ps1 and uninstall.ps1 do, as data (P2.15, ADR-0031). Each plan is a list of
# steps, and each step says what it does and the command it runs: so a dry run prints what a
# real run would run, word for word, and the tests read the plans for PCs they make up. What
# a plan knows of the PC, Read-Machine reads first, reading alone.
#
# Dot-sourced by install.ps1, uninstall.ps1 and the tests. Written for Windows PowerShell 5.1,
# which every Windows 10 and 11 has, and in ASCII alone, as 5.1 reads a file without a byte
# order mark in the PC's own code page.

Set-StrictMode -Version 2.0

# The service's name, as tetera-server registers it (service::NAME).
$TeteraService = 'Tetera'
# The server, the configuration's file, and the port it listens on unless that file names
# another.
$TeteraProgram = 'tetera-server.exe'
$TeteraConfiguration = 'tetera.toml'
$TeteraPort = 5000
# How long the scripts wait for the service to answer, or to be gone.
$TeteraWaitSeconds = 60

# The accounts the data root and the program's folder grant, each by its SID, which Windows
# reads alike in every language: LocalSystem, which the service runs as, the administrators,
# and the PC's users.
$TeteraSystem = 'S-1-5-18'
$TeteraAdministrators = 'S-1-5-32-544'
$TeteraUsers = 'S-1-5-32-545'
# Full control for LocalSystem and the administrators, and reading for the users, each
# inherited by what the folder holds, its files (OI) and its folders (CI). No ordinary user
# may make anything in the folder, so none can make network\ in the data root before the
# service does (ADR-0033), nor change what the service runs or reads.
$TeteraGrants = @(
    '*S-1-5-18:(OI)(CI)F',
    '*S-1-5-32-544:(OI)(CI)F',
    '*S-1-5-32-545:(OI)(CI)RX'
)

# ---- Steps --------------------------------------------------------------------------------

function New-Step {
    # A step: what it does, in words, and, as a line, the command it runs or the condition it
    # waits for. Kind is run, wait, note (it does nothing) or refuse (nothing is done). Run is
    # given With, what the step acts on: it is no closure, so it finds these functions as the
    # script that dot-sourced them does.
    param(
        [Parameter(Mandatory = $true)] [string] $Kind,
        [Parameter(Mandatory = $true)] [string] $What,
        [string] $Line = '',
        [scriptblock] $Run = $null,
        [hashtable] $With = @{}
    )
    [pscustomobject]@{ Kind = $Kind; What = $What; Line = $Line; Run = $Run; With = $With }
}

function New-Note {
    param([Parameter(Mandatory = $true)] [string] $What)
    New-Step -Kind note -What $What
}

function New-Refusal {
    param([Parameter(Mandatory = $true)] [string] $What)
    New-Step -Kind refuse -What $What
}

function Format-Argument {
    # One argument as PowerShell reads it back: bare if it's plain, else in single quotes.
    param([AllowEmptyString()] [string] $Value)
    if ($Value -match '^[A-Za-z0-9_\-\.\\:/=,]+$') { return $Value }
    return "'" + $Value.Replace("'", "''") + "'"
}

function Format-CommandLine {
    # A program and its arguments as a line to paste into PowerShell.
    param([Parameter(Mandatory = $true)] [string] $Program, [string[]] $Arguments = @())
    $line = Format-Argument $Program
    if ($line.StartsWith("'")) { $line = '& ' + $line }
    foreach ($argument in $Arguments) { $line += ' ' + (Format-Argument $argument) }
    return $line
}

function New-ProgramStep {
    # A step that runs a program, by its full path, and fails if it ends with other than 0.
    param(
        [Parameter(Mandatory = $true)] [string] $What,
        [Parameter(Mandatory = $true)] [string] $Program,
        [string[]] $Arguments = @()
    )
    $run = {
        param($With)
        & $With.Program @($With.Arguments)
        if ($LASTEXITCODE -ne 0) {
            throw "$(Split-Path -Leaf $With.Program) ended with $LASTEXITCODE"
        }
    }
    New-Step -Kind run -What $What -Line (Format-CommandLine $Program $Arguments) -Run $run -With @{ Program = $Program; Arguments = $Arguments }
}

function Format-CmdletLine {
    # A cmdlet and its parameters, in their order, as a line to paste into PowerShell.
    param([Parameter(Mandatory = $true)] [string] $Command, $Parameters)
    $line = $Command
    foreach ($name in $Parameters.Keys) {
        $value = $Parameters[$name]
        if ($value -is [bool]) {
            if ($value) { $line += " -$name" }
            continue
        }
        $values = @($value | ForEach-Object { Format-Argument ([string]$_) })
        $line += " -$name " + ($values -join ',')
    }
    return $line
}

function New-CmdletStep {
    # A step that runs a cmdlet, stopping at its first error.
    param(
        [Parameter(Mandatory = $true)] [string] $What,
        [Parameter(Mandatory = $true)] [string] $Command,
        [Parameter(Mandatory = $true)] $Parameters
    )
    $run = {
        param($With)
        $splat = @{}
        foreach ($name in $With.Parameters.Keys) { $splat[$name] = $With.Parameters[$name] }
        # What it returns, such as the folder New-Item made, the step's line says already.
        & $With.Command @splat -ErrorAction Stop | Out-Null
    }
    New-Step -Kind run -What $What -Line (Format-CmdletLine $Command $Parameters) -Run $run -With @{ Command = $Command; Parameters = $Parameters }
}

function New-EndedStep {
    # A step that waits for the service's process, $ProcessId, to end once the service has
    # stopped, so that nothing holds its program when the next step replaces or removes it.
    param([Parameter(Mandatory = $true)] [int] $ProcessId)
    $wait = { param($With) Wait-Ended -ProcessId $With.ProcessId }
    New-Step -Kind wait -What "waits for the service's process to end, so that nothing holds its program" -Line "process $ProcessId ends, for up to $TeteraWaitSeconds s" -Run $wait -With @{ ProcessId = $ProcessId }
}

function Format-Step {
    # A step as a dry run or a real run says it.
    param([Parameter(Mandatory = $true)] $Step, [switch] $DryRun)
    switch ($Step.Kind) {
        'refuse' { return "refused: $($Step.What)" }
        'note' { return "- $($Step.What)" }
        'wait' {
            if ($DryRun) { $verb = 'would wait' } else { $verb = 'waits' }
            return "- $($Step.What)`n  ${verb}: $($Step.Line)"
        }
        default {
            if ($DryRun) { $verb = 'would run' } else { $verb = 'runs' }
            return "- $($Step.What)`n  ${verb}: $($Step.Line)"
        }
    }
}

function Format-Plan {
    # A plan as its dry run says it: each step, or what refuses it.
    param([Parameter(Mandatory = $true)] [object[]] $Plan, [switch] $DryRun)
    $refusals = @($Plan | Where-Object { $_.Kind -eq 'refuse' })
    if ($refusals.Count -gt 0) {
        foreach ($refusal in $refusals) { Format-Step $refusal }
        'Nothing was changed.'
        return
    }
    foreach ($step in $Plan) { Format-Step $step -DryRun:$DryRun }
}

function Invoke-Plan {
    # Runs a plan's steps in order, saying each first, and what its program says under it; or,
    # in a dry run, says them alone. Refused, it runs nothing, and says why. True if it ran, or
    # would run, to its end, and nothing else: what the steps say is shown, not returned.
    param([Parameter(Mandatory = $true)] [object[]] $Plan, [switch] $DryRun)
    $refusals = @($Plan | Where-Object { $_.Kind -eq 'refuse' })
    if ($refusals.Count -gt 0 -or $DryRun) {
        Format-Plan $Plan -DryRun:$DryRun | ForEach-Object { Write-Host $_ }
        return ($refusals.Count -eq 0)
    }
    foreach ($step in $Plan) {
        Write-Host (Format-Step $step)
        if ($null -ne $step.Run) {
            try { & $step.Run $step.With | ForEach-Object { Write-Host "    $_" } }
            catch {
                throw "it stopped at this step, '$($step.What)', with the steps before it done: $($_.Exception.Message)"
            }
        }
    }
    return $true
}

# ---- What the plans read of the PC ----------------------------------------------------------

function Get-FullPath {
    # A path in full, without a trailing backslash unless it's a drive's root.
    param([Parameter(Mandatory = $true)] [string] $Path)
    $full = [System.IO.Path]::GetFullPath($Path)
    if ($full.Length -gt 3) { $full = $full.TrimEnd('\') }
    return $full
}

function Test-SamePath {
    param([string] $Left, [string] $Right)
    if (-not $Left -or -not $Right) { return $false }
    return [string]::Equals((Get-FullPath $Left), (Get-FullPath $Right), [StringComparison]::OrdinalIgnoreCase)
}

function Test-Inside {
    # Whether $Path is in $Folder, or is it.
    param([string] $Path, [string] $Folder)
    $path = Get-FullPath $Path
    $folder = Get-FullPath $Folder
    return (Test-SamePath $path $folder) -or $path.StartsWith($folder.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase)
}

function Get-CommandLineProgram {
    # The program a service's command line runs: quoted, or up to its first space.
    param([string] $CommandLine)
    if ($CommandLine -match '^\s*"([^"]+)"') { return $Matches[1] }
    if ($CommandLine -match '^\s*(\S+)') { return $Matches[1] }
    return ''
}

function Get-CommandLineConfiguration {
    # The configuration a service's command line names with --config, if it names one.
    param([string] $CommandLine)
    if ($CommandLine -match '\s--config\s+"([^"]+)"') { return $Matches[1] }
    if ($CommandLine -match '\s--config\s+(\S+)') { return $Matches[1] }
    return ''
}

function Get-ConfiguredPort {
    # The port a configuration's [server] names, or 5000, the server's own.
    param([AllowEmptyString()] [string] $Text)
    $table = ''
    foreach ($line in ($Text -split "`r?`n")) {
        $bare = ($line -replace '#.*$', '').Trim()
        if ($bare -match '^\[\s*([^\]]+?)\s*\]$') { $table = $Matches[1]; continue }
        if ($table -eq 'server' -and $bare -match '^port\s*=\s*(\d+)$') { return [int]$Matches[1] }
    }
    return $TeteraPort
}

function ConvertTo-Configuration {
    # The release's configuration, its data root named as $DataRoot.
    param([Parameter(Mandatory = $true)] [string] $Text, [Parameter(Mandatory = $true)] [string] $DataRoot)
    $pattern = "(?m)^root[ \t]*=[ \t]*'[^'\r\n]*'(?=[ \t]*\r?$)"
    $found = [regex]::Matches($Text, $pattern).Count
    if ($found -ne 1) {
        throw "the release's $TeteraConfiguration names the data root $found times, not once"
    }
    return [regex]::Replace($Text, $pattern, ("root = '" + $DataRoot.Replace('$', '$$') + "'"))
}

function Write-Configuration {
    # Writes the release's configuration, $Template, to $Path, naming the data root: in
    # UTF-8 without a byte order mark, as TOML is read.
    param(
        [Parameter(Mandatory = $true)] [string] $Template,
        [Parameter(Mandatory = $true)] [string] $Path,
        [Parameter(Mandatory = $true)] [string] $DataRoot
    )
    $text = ConvertTo-Configuration -Text ([System.IO.File]::ReadAllText($Template)) -DataRoot $DataRoot
    [System.IO.File]::WriteAllText($Path, $text, (New-Object System.Text.UTF8Encoding($false)))
}

function New-Machine {
    # A PC as the plans read it, with nothing of Tetera's on it: an administrator's elevated
    # PowerShell, a whole release, no service, no program folder and no data root, port 5000
    # free, and no firewall rule. Read-Machine fills it in from the PC; the tests change what
    # their PC has. Every key is always there, as strict mode refuses one that isn't.
    @{
        Elevated = $true
        Installer = 'S-1-5-21-1-2-3-1001'
        Release = @{ Program = $true; App = $true; Template = $true }
        ProgramFolder = @{ Exists = $false; Program = $false; Web = $false }
        # $null, or the service: its CommandLine, whether it is Running, and its ProcessId.
        Service = $null
        # Items: each thing in the data root, its Name and whether it is a Folder.
        # NetworkOwner: the SID of network\'s owner, '' without it, '?' if it can't be read.
        DataRoot = @{ Exists = $false; Items = @(); NetworkOwner = ''; Configuration = $false }
        Port = $TeteraPort
        # $null, or what listens on the port: its ProcessId and its Name.
        Listening = $null
        FirewallRule = $false
    }
}

function Read-Machine {
    # What the plans need to know of this PC, read without changing anything: who runs the
    # script, what the release holds, the service, the program's folder, the data root, the
    # port and the firewall's rule.
    param(
        [Parameter(Mandatory = $true)] [string] $Release,
        [Parameter(Mandatory = $true)] [string] $ProgramFolder,
        [Parameter(Mandatory = $true)] [string] $DataRoot
    )
    $identity = [System.Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = New-Object System.Security.Principal.WindowsPrincipal($identity)
    $template = Join-Path $Release $TeteraConfiguration
    $configuration = Join-Path $DataRoot $TeteraConfiguration
    $machine = New-Machine
    $machine.Elevated = $principal.IsInRole([System.Security.Principal.WindowsBuiltInRole]::Administrator)
    $machine.Installer = $identity.User.Value
    $machine.Release = @{
        Program = Test-Path -LiteralPath (Join-Path $Release $TeteraProgram) -PathType Leaf
        App = Test-Path -LiteralPath (Join-Path $Release 'web\dist\index.html') -PathType Leaf
        Template = Test-Path -LiteralPath $template -PathType Leaf
    }
    $machine.ProgramFolder = @{
        Exists = Test-Path -LiteralPath $ProgramFolder -PathType Container
        Program = Test-Path -LiteralPath (Join-Path $ProgramFolder $TeteraProgram) -PathType Leaf
        Web = Test-Path -LiteralPath (Join-Path $ProgramFolder 'web') -PathType Container
    }
    $machine.DataRoot = @{
        Exists = Test-Path -LiteralPath $DataRoot -PathType Container
        Items = @()
        NetworkOwner = ''
        Configuration = Test-Path -LiteralPath $configuration -PathType Leaf
    }
    $service = Get-CimInstance -ClassName Win32_Service -Filter "Name='$TeteraService'" -ErrorAction SilentlyContinue
    if ($service) {
        $machine.Service = @{
            CommandLine = [string]$service.PathName
            Running = ($service.State -ne 'Stopped')
            ProcessId = [int]$service.ProcessId
        }
    }
    if ($machine.DataRoot.Exists) {
        $machine.DataRoot.Items = @(Get-ChildItem -LiteralPath $DataRoot -Force | ForEach-Object {
                @{ Name = $_.Name; Folder = [bool]$_.PSIsContainer }
            })
        $network = Join-Path $DataRoot 'network'
        if (Test-Path -LiteralPath $network) {
            try {
                $owner = (Get-Acl -LiteralPath $network).GetOwner([System.Security.Principal.SecurityIdentifier])
                $machine.DataRoot.NetworkOwner = $owner.Value
            } catch {
                $machine.DataRoot.NetworkOwner = '?'
            }
        }
    }
    # The port the configuration names: the one in the data root, kept, or else the release's.
    if ($machine.DataRoot.Configuration) {
        $machine.Port = Get-ConfiguredPort ([System.IO.File]::ReadAllText($configuration))
    } elseif ($machine.Release.Template) {
        $machine.Port = Get-ConfiguredPort ([System.IO.File]::ReadAllText($template))
    }
    if ($machine.Port -ne 0) {
        $listening = @(Get-NetTCPConnection -State Listen -LocalPort $machine.Port -ErrorAction SilentlyContinue)
        if ($listening.Count -gt 0) {
            $id = [int]$listening[0].OwningProcess
            $process = Get-Process -Id $id -ErrorAction SilentlyContinue
            $name = '?'
            if ($process) { $name = $process.ProcessName }
            $machine.Listening = @{ ProcessId = $id; Name = $name }
        }
    }
    $machine.FirewallRule = [bool](Get-NetFirewallRule -Name $TeteraService -ErrorAction SilentlyContinue)
    return $machine
}

# ---- The plans -----------------------------------------------------------------------------

function Get-FolderRefusals {
    # Why the program's folder or the data root won't do, if either won't: each must be a
    # folder of its own, as uninstall.ps1 removes the program's folder whole, and its name
    # plain enough to write in the configuration and in a path PowerShell reads as it is.
    param([Parameter(Mandatory = $true)] [string] $ProgramFolder, [string] $DataRoot = '')
    $why = New-Object System.Collections.Generic.List[string]
    $shared = @(($env:SystemDrive + '\'), $env:SystemRoot, $env:ProgramFiles, ${env:ProgramFiles(x86)},
        $env:ProgramData, $env:USERPROFILE, $env:PUBLIC) | Where-Object { $_ }
    $folders = @(@{ Name = 'program folder'; Path = $ProgramFolder })
    if ($DataRoot) { $folders += @{ Name = 'data root'; Path = $DataRoot } }
    foreach ($folder in $folders) {
        $path = $folder.Path
        if ($path -match "['\[\]]") {
            $why.Add("the $($folder.Name), $path, has ' or [ or ] in its name, which the scripts don't take: name another")
            continue
        }
        if (-not [System.IO.Path]::IsPathRooted($path) -or $path -notmatch '^[A-Za-z]:\\') {
            $why.Add("the $($folder.Name), $path, isn't a full path on a drive, such as C:\Tetera: name one")
            continue
        }
        $full = Get-FullPath $path
        if ([System.IO.Path]::GetPathRoot($full) -eq $full -or @($shared | Where-Object { Test-SamePath $_ $full }).Count -gt 0) {
            $why.Add("the $($folder.Name), $full, is a folder Windows or others share, not one of its own: name a folder in it, such as $(Join-Path $full 'Tetera')")
        }
    }
    if ($why.Count -eq 0 -and $DataRoot -and ((Test-Inside $DataRoot $ProgramFolder) -or (Test-Inside $ProgramFolder $DataRoot))) {
        $why.Add("the program folder, $ProgramFolder, and the data root, $DataRoot, must be apart, as an upgrade replaces the one and keeps the other")
    }
    return $why.ToArray()
}

function Get-InstallPlan {
    # What install.ps1 does on the PC $Machine says, to install the release in $Release into
    # $ProgramFolder, with its data in $DataRoot; or, if it won't do, why. Elevation is only
    # refused in a real run.
    param(
        [Parameter(Mandatory = $true)] [string] $Release,
        [Parameter(Mandatory = $true)] [string] $ProgramFolder,
        [Parameter(Mandatory = $true)] [string] $DataRoot,
        [Parameter(Mandatory = $true)] [hashtable] $Machine,
        [switch] $OpenFirewall,
        [switch] $NoStart,
        [switch] $DryRun
    )
    $plan = New-Object System.Collections.Generic.List[object]
    $refusals = @(Get-FolderRefusals -ProgramFolder $ProgramFolder -DataRoot $DataRoot)
    foreach ($why in $refusals) { $plan.Add((New-Refusal $why)) }
    if ($refusals.Count -gt 0) { return $plan.ToArray() }
    $ProgramFolder = Get-FullPath $ProgramFolder
    $DataRoot = Get-FullPath $DataRoot
    $Release = Get-FullPath $Release
    $program = Join-Path $ProgramFolder $TeteraProgram
    $configuration = Join-Path $DataRoot $TeteraConfiguration
    $network = Join-Path $DataRoot 'network'
    $port = $Machine.Port

    if (-not $Machine.Elevated -and -not $DryRun) {
        $plan.Add((New-Refusal 'it needs an administrator: run it from an elevated PowerShell'))
    }
    if (-not $Machine.Release.Program -or -not $Machine.Release.App -or -not $Machine.Release.Template) {
        $plan.Add((New-Refusal "$Release isn't a whole release: it needs $TeteraProgram, the app in web\dist and $TeteraConfiguration beside this script; packaging\release.ps1 makes one"))
    }
    $service = $Machine.Service
    if ($null -ne $service) {
        $registered = Get-CommandLineProgram $service.CommandLine
        $named = Get-CommandLineConfiguration $service.CommandLine
        if (-not (Test-SamePath $registered $program)) {
            $plan.Add((New-Refusal "the service $TeteraService is installed already, from $registered, not from $program`: uninstall it with the uninstall.ps1 beside it, which keeps its data root, and run this again"))
        } elseif (-not (Test-SamePath $named $configuration)) {
            $plan.Add((New-Refusal "the service $TeteraService is installed already on the configuration $named, not on $configuration`: uninstall it with uninstall.ps1, which keeps its data root, and run this again with -DataRoot naming the one wanted"))
        }
    }
    $owner = $Machine.DataRoot.NetworkOwner
    if ($owner -eq '?') {
        if ($DryRun) {
            $plan.Add((New-Note "who made $network can't be read without an administrator: a real run reads it first, and refuses one another account made"))
        } else {
            $plan.Add((New-Refusal "who made $network can't be read, so it can't be told that no other account made it"))
        }
    } elseif ($owner -and @($TeteraSystem, $TeteraAdministrators, $Machine.Installer) -notcontains $owner) {
        $plan.Add((New-Refusal "$network was made by another account, $owner, which can read the lab's token there or put its own in: look at it, remove it if nothing in it is wanted, and run this again; the server makes it again on its first start (ADR-0033)"))
    }
    $ours = ($null -ne $service) -and $service.Running -and ($null -ne $Machine.Listening) -and ($Machine.Listening.ProcessId -eq $service.ProcessId)
    if (-not $NoStart -and $null -ne $Machine.Listening -and -not $ours) {
        $plan.Add((New-Refusal "port $port is taken already, by $($Machine.Listening.Name) (process $($Machine.Listening.ProcessId)), such as a server started in a console: stop it, or name another port in $configuration, and run this again"))
    }
    if (@($plan | Where-Object { $_.Kind -eq 'refuse' }).Count -gt 0) { return $plan.ToArray() }

    # The program, in a folder only LocalSystem and the administrators may change, as the
    # service runs it as LocalSystem.
    if (-not $Machine.ProgramFolder.Exists) {
        $plan.Add((New-CmdletStep -What "makes the program folder $ProgramFolder" -Command 'New-Item' -Parameters ([ordered]@{ ItemType = 'Directory'; Path = $ProgramFolder })))
    }
    $icacls = Join-Path $env:SystemRoot 'System32\icacls.exe'
    $plan.Add((New-ProgramStep -What "lets only LocalSystem and the administrators change the program folder, and the PC's users read it" -Program $icacls -Arguments (@($ProgramFolder, '/inheritance:r', '/grant:r') + $TeteraGrants)))
    if (Test-SamePath $Release $ProgramFolder) {
        $plan.Add((New-Note "runs the release where it is, as it is in the program folder"))
    } else {
        if ($null -ne $service -and $service.Running) {
            $plan.Add((New-CmdletStep -What "stops the service $TeteraService, to replace what it runs" -Command 'Stop-Service' -Parameters ([ordered]@{ Name = $TeteraService })))
            if ($service.ProcessId -gt 0) { $plan.Add((New-EndedStep -ProcessId $service.ProcessId)) }
        }
        if ($Machine.ProgramFolder.Web) {
            $plan.Add((New-CmdletStep -What 'removes the app installed before, so that none of its files stays' -Command 'Remove-Item' -Parameters ([ordered]@{ LiteralPath = (Join-Path $ProgramFolder 'web'); Recurse = $true; Force = $true })))
        }
        $plan.Add((New-CmdletStep -What "copies the release into the program folder" -Command 'Copy-Item' -Parameters ([ordered]@{ Path = (Join-Path $Release '*'); Destination = $ProgramFolder; Recurse = $true; Force = $true })))
    }

    # The data root: no ordinary user may make anything in it, and what's there already is
    # given to the administrators, but network\, the server's own (ADR-0033).
    if (-not $Machine.DataRoot.Exists) {
        $plan.Add((New-CmdletStep -What "makes the data root $DataRoot" -Command 'New-Item' -Parameters ([ordered]@{ ItemType = 'Directory'; Path = $DataRoot })))
    }
    $plan.Add((New-ProgramStep -What "lets only LocalSystem and the administrators change the data root, and the PC's users read it: cache\kernels, and all it holds, inherit it" -Program $icacls -Arguments (@($DataRoot, '/inheritance:r', '/grant:r') + $TeteraGrants)))
    $plan.Add((New-ProgramStep -What 'gives the data root to the administrators' -Program $icacls -Arguments @($DataRoot, '/setowner', "*$TeteraAdministrators", '/Q')))
    foreach ($item in @($Machine.DataRoot.Items | Sort-Object { $_.Name })) {
        if ($item.Name -eq 'network') { continue }
        $path = Join-Path $DataRoot $item.Name
        $below = @()
        if ($item.Folder) { $below = @('/T') }
        $plan.Add((New-ProgramStep -What "lets $($item.Name) inherit the data root's permissions alone" -Program $icacls -Arguments (@($path, '/reset') + $below + @('/C', '/Q'))))
        $plan.Add((New-ProgramStep -What "gives $($item.Name) to the administrators" -Program $icacls -Arguments (@($path, '/setowner', "*$TeteraAdministrators") + $below + @('/C', '/Q'))))
    }
    if (@($Machine.DataRoot.Items | Where-Object { $_.Name -eq 'network' }).Count -gt 0) {
        $plan.Add((New-Note "leaves $network to the server, which restricts it on every start, and keeps the lab's token in it"))
    }
    if ($Machine.DataRoot.Configuration) {
        $plan.Add((New-Note "keeps the configuration $configuration as it is"))
    } else {
        $template = Join-Path $Release $TeteraConfiguration
        $write = { param($With) Write-Configuration -Template $With.Template -Path $With.Path -DataRoot $With.DataRoot }
        $with = @{ Template = $template; Path = $configuration; DataRoot = $DataRoot }
        $plan.Add((New-Step -Kind run -What "writes the configuration $configuration, the release's, naming its data root" -Line (Format-CmdletLine 'Write-Configuration' ([ordered]@{ Template = $template; Path = $configuration; DataRoot = $DataRoot })) -Run $write -With $with))
    }

    # The service.
    if ($null -eq $service) {
        $plan.Add((New-ProgramStep -What "installs the service $TeteraService, run as LocalSystem, started with Windows and restarted after a failure, on the configuration" -Program $program -Arguments @('--install', '--config', $configuration)))
    } else {
        $plan.Add((New-Note "keeps the service $TeteraService as it is installed, from $program on $configuration"))
    }
    if ($OpenFirewall) {
        if ($Machine.FirewallRule) {
            $plan.Add((New-CmdletStep -What "removes Windows Firewall's rule $TeteraService, to make it again" -Command 'Remove-NetFirewallRule' -Parameters ([ordered]@{ Name = $TeteraService })))
        }
        $plan.Add((New-CmdletStep -What "opens port $port in Windows Firewall, to $TeteraProgram alone, on domain and private networks" -Command 'New-NetFirewallRule' -Parameters ([ordered]@{
                        Name = $TeteraService; DisplayName = $TeteraService
                        Description = "The Tetera service's app and API, for the lab, which install.ps1 opened"
                        Direction = 'Inbound'; Action = 'Allow'; Protocol = 'TCP'; LocalPort = [string]$port
                        Program = $program; Profile = @('Domain', 'Private')
                    })))
    } elseif ($Machine.FirewallRule) {
        $plan.Add((New-Note "keeps Windows Firewall's rule $TeteraService as it is"))
    } else {
        $plan.Add((New-Note "opens nothing in Windows Firewall: with -OpenFirewall, the lab could reach port $port, once [network] names an address beyond this PC"))
    }
    if ($NoStart) {
        $plan.Add((New-Note "doesn't start the service: Start-Service $TeteraService does, as Windows does at its next start"))
    } else {
        $plan.Add((New-CmdletStep -What "starts the service $TeteraService" -Command 'Start-Service' -Parameters ([ordered]@{ Name = $TeteraService })))
        if ($port -eq 0) {
            $plan.Add((New-Note 'the configuration names port 0, one the system picks: the log in the data root says which'))
        } else {
            $wait = { param($With) Wait-Answer -Port $With.Port }
            $plan.Add((New-Step -Kind wait -What 'waits for the service to answer' -Line "127.0.0.1:$port answers, for up to $TeteraWaitSeconds s" -Run $wait -With @{ Port = $port }))
        }
    }
    return $plan.ToArray()
}

function Get-UninstallPlan {
    # What uninstall.ps1 does on the PC $Machine says, to uninstall the service installed from
    # $ProgramFolder; or, if it won't do, why. It keeps the data root.
    param(
        [Parameter(Mandatory = $true)] [string] $ProgramFolder,
        [Parameter(Mandatory = $true)] [string] $DataRoot,
        [Parameter(Mandatory = $true)] [hashtable] $Machine,
        [switch] $DryRun
    )
    $plan = New-Object System.Collections.Generic.List[object]
    $service = $Machine.Service
    if ($null -ne $service) {
        $named = Get-CommandLineConfiguration $service.CommandLine
        if ($named) { $DataRoot = Split-Path -Parent $named }
    }
    $refusals = @(Get-FolderRefusals -ProgramFolder $ProgramFolder -DataRoot $DataRoot)
    foreach ($why in $refusals) { $plan.Add((New-Refusal $why)) }
    if ($refusals.Count -gt 0) { return $plan.ToArray() }
    $ProgramFolder = Get-FullPath $ProgramFolder
    $DataRoot = Get-FullPath $DataRoot
    $program = Join-Path $ProgramFolder $TeteraProgram

    if (-not $Machine.Elevated -and -not $DryRun) {
        $plan.Add((New-Refusal 'it needs an administrator: run it from an elevated PowerShell'))
    }
    if ($null -ne $service) {
        $registered = Get-CommandLineProgram $service.CommandLine
        if (-not (Test-SamePath $registered $program)) {
            $plan.Add((New-Refusal "the service $TeteraService runs $registered, not $program`: uninstall it with the uninstall.ps1 beside it"))
        }
    }
    if (@($plan | Where-Object { $_.Kind -eq 'refuse' }).Count -gt 0) { return $plan.ToArray() }

    if ($null -eq $service) {
        $plan.Add((New-Note "the service $TeteraService isn't installed"))
    } else {
        if ($service.Running) {
            $plan.Add((New-CmdletStep -What "stops the service $TeteraService" -Command 'Stop-Service' -Parameters ([ordered]@{ Name = $TeteraService })))
            if ($service.ProcessId -gt 0) { $plan.Add((New-EndedStep -ProcessId $service.ProcessId)) }
        }
        if ($Machine.ProgramFolder.Program) {
            $plan.Add((New-ProgramStep -What "uninstalls the service $TeteraService" -Program $program -Arguments @('--uninstall')))
        } else {
            $plan.Add((New-ProgramStep -What "uninstalls the service $TeteraService, as its program is gone" -Program (Join-Path $env:SystemRoot 'System32\sc.exe') -Arguments @('delete', $TeteraService)))
        }
        $plan.Add((New-Step -Kind wait -What 'waits for Windows to let the service go' -Line "Windows lists no service $TeteraService, for up to $TeteraWaitSeconds s" -Run { param($With) Wait-Gone }))
    }
    if ($Machine.FirewallRule) {
        $plan.Add((New-CmdletStep -What "removes Windows Firewall's rule $TeteraService" -Command 'Remove-NetFirewallRule' -Parameters ([ordered]@{ Name = $TeteraService })))
    }
    if ($Machine.ProgramFolder.Program) {
        $away = $env:SystemRoot
        $remove = {
            param($With)
            Set-Location -LiteralPath $With.Away
            [System.Environment]::CurrentDirectory = $With.Away
            Remove-Item -LiteralPath $With.Folder -Recurse -Force -ErrorAction Stop
        }
        $line = (Format-CmdletLine 'Set-Location' ([ordered]@{ LiteralPath = $away })) + '; ' + (Format-CmdletLine 'Remove-Item' ([ordered]@{ LiteralPath = $ProgramFolder; Recurse = $true; Force = $true }))
        $plan.Add((New-Step -Kind run -What "removes the program folder $ProgramFolder, from outside it" -Line $line -Run $remove -With @{ Away = $away; Folder = $ProgramFolder }))
    } elseif ($Machine.ProgramFolder.Exists) {
        $plan.Add((New-Note "keeps $ProgramFolder, as it holds no $TeteraProgram"))
    }
    $plan.Add((New-Note "keeps the data root $DataRoot, with its configuration, settings, datasets, logs and the lab's token, for the next install: remove it by hand once nothing in it is wanted"))
    return $plan.ToArray()
}

# ---- Waiting -------------------------------------------------------------------------------

function Test-Answer {
    # Whether something accepts a connection on 127.0.0.1:$Port within a second.
    param([Parameter(Mandatory = $true)] [int] $Port)
    $client = New-Object System.Net.Sockets.TcpClient
    try {
        $connecting = $client.BeginConnect('127.0.0.1', $Port, $null, $null)
        if (-not $connecting.AsyncWaitHandle.WaitOne(1000)) { return $false }
        $client.EndConnect($connecting)
        return $true
    } catch {
        return $false
    } finally {
        $client.Close()
    }
}

function Wait-Answer {
    # Waits for the service to answer on 127.0.0.1:$Port, and fails if it stops first.
    param([Parameter(Mandatory = $true)] [int] $Port)
    $until = [DateTime]::UtcNow.AddSeconds($TeteraWaitSeconds)
    while ([DateTime]::UtcNow -lt $until) {
        $service = Get-Service -Name $TeteraService -ErrorAction SilentlyContinue
        if ($null -eq $service -or $service.Status -eq 'Stopped') {
            throw "the service $TeteraService stopped before it answered: logs\tetera-server.log in its data root says why"
        }
        if (Test-Answer -Port $Port) { return }
        Start-Sleep -Milliseconds 500
    }
    throw "the service $TeteraService didn't answer on 127.0.0.1:$Port within $TeteraWaitSeconds s: if the configuration's [network] names another address, that's why; else logs\tetera-server.log in its data root says why"
}

function Wait-Ended {
    # Waits for the service's process, $ProcessId, to end: Windows says a service has stopped
    # once it says so itself, while its process may still be ending, its program held. A
    # process of that id by another name than $Name is another's, so the service's has ended.
    param([Parameter(Mandatory = $true)] [int] $ProcessId, [string] $Name = 'tetera-server')
    $until = [DateTime]::UtcNow.AddSeconds($TeteraWaitSeconds)
    while ([DateTime]::UtcNow -lt $until) {
        $process = Get-Process -Id $ProcessId -ErrorAction SilentlyContinue
        if ($null -eq $process -or $process.ProcessName -ne $Name) { return }
        Start-Sleep -Milliseconds 250
    }
    throw "the service's process, $ProcessId, hadn't ended $TeteraWaitSeconds s after the service stopped: Stop-Process -Id $ProcessId ends it, and then this can run again"
}

function Wait-Gone {
    # Waits for Windows to let the service go once it is uninstalled.
    $until = [DateTime]::UtcNow.AddSeconds($TeteraWaitSeconds)
    while ([DateTime]::UtcNow -lt $until) {
        if ($null -eq (Get-Service -Name $TeteraService -ErrorAction SilentlyContinue)) { return }
        Start-Sleep -Milliseconds 500
    }
    throw "Windows still lists the service $TeteraService after $TeteraWaitSeconds s: it lets it go once each program holding it, such as the Services window, is closed"
}
