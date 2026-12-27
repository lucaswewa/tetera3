//! The release's packaging (P2.15, ADR-0031), tested without changing anything: what
//! `install.ps1` and `uninstall.ps1` would do, as plans for PCs the tests make up; each script
//! whole, as a dry run on this PC, which it reads alone; the build's record, from what git,
//! cargo and npm would say, made up; and the configuration the release installs.
//!
//! The scripts are Windows PowerShell 5.1's, run as the release's README runs them, by its
//! full path, with `-ExecutionPolicy Bypass`, which changes the policy for that run alone.
//! Each test has a scratch folder of its own: none touches `C:\ProgramData\Tetera`, a program
//! folder, the service or Windows Firewall.

mod common;

use common::Scratch;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tetera_server::config::Config;

/// The repository's `packaging` folder.
fn packaging() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("packaging")
}

/// Windows' own folder, as the scripts name it.
fn system_root() -> String {
    std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned())
}

/// `icacls`, by the full path the scripts run it by.
fn icacls() -> String {
    format!(r"{}\System32\icacls.exe", system_root())
}

/// Windows PowerShell 5.1, by its full path.
fn powershell() -> PathBuf {
    Path::new(&system_root()).join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
}

/// `path` quoted for PowerShell.
fn quoted(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "''"))
}

/// Runs the script file `file` with `args`, as the README runs them.
fn run_file(file: &Path, args: &[&str]) -> Output {
    Command::new(powershell())
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(file)
        .args(args)
        .output()
        .expect("Windows PowerShell runs")
}

/// Runs `case`, PowerShell, after the packaging's `steps.ps1` and `record.ps1`: what it
/// printed. It fails the test if the case fails.
fn case(scratch: &Scratch, case: &str) -> String {
    let file = scratch.0.join("case.ps1");
    let text = format!(
        "$ErrorActionPreference = 'Stop'\n. {}\n. {}\n{case}\n",
        quoted(&packaging().join("steps.ps1")),
        quoted(&packaging().join("record.ps1")),
    );
    std::fs::write(&file, text).unwrap();
    let output = run_file(&file, &[]);
    let (out, err) = said(&output);
    assert!(
        output.status.success(),
        "the case failed: {}\n{out}\n{err}",
        output.status
    );
    out
}

/// What a run printed, and said on its standard error.
fn said(output: &Output) -> (String, String) {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    (text(&output.stdout), text(&output.stderr))
}

/// The plan for a PC with nothing of Tetera's on it, with the release in `D:\Releases`, into
/// the folders the scripts take unless told otherwise.
const FRESH: &str = r"
$machine = New-Machine
$plan = @(Get-InstallPlan -Release 'D:\Releases\Tetera-0.1.0' -ProgramFolder 'C:\Program Files\Tetera' -DataRoot 'C:\ProgramData\Tetera' -Machine $machine -DryRun)
Format-Plan $plan -DryRun
";

#[test]
fn a_fresh_pc_is_installed_step_by_step_and_its_dry_run_says_each_command() {
    let scratch = Scratch::new("packaging-fresh");
    let icacls = icacls();
    let grants = "'*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' '*S-1-5-32-545:(OI)(CI)RX'";
    let expected = format!(
        r"- makes the program folder C:\Program Files\Tetera
  would run: New-Item -ItemType Directory -Path 'C:\Program Files\Tetera'
- lets only LocalSystem and the administrators change the program folder, and the PC's users read it
  would run: {icacls} 'C:\Program Files\Tetera' /inheritance:r /grant:r {grants}
- copies the release into the program folder
  would run: Copy-Item -Path 'D:\Releases\Tetera-0.1.0\*' -Destination 'C:\Program Files\Tetera' -Recurse -Force
- makes the data root C:\ProgramData\Tetera
  would run: New-Item -ItemType Directory -Path C:\ProgramData\Tetera
- lets only LocalSystem and the administrators change the data root, and the PC's users read it: cache\kernels, and all it holds, inherit it
  would run: {icacls} C:\ProgramData\Tetera /inheritance:r /grant:r {grants}
- gives the data root to the administrators
  would run: {icacls} C:\ProgramData\Tetera /setowner '*S-1-5-32-544' /Q
- writes the configuration C:\ProgramData\Tetera\tetera.toml, the release's, naming its data root
  would run: Write-Configuration -Template D:\Releases\Tetera-0.1.0\tetera.toml -Path C:\ProgramData\Tetera\tetera.toml -DataRoot C:\ProgramData\Tetera
- installs the service Tetera, run as LocalSystem, started with Windows and restarted after a failure, on the configuration
  would run: & 'C:\Program Files\Tetera\tetera-server.exe' --install --config C:\ProgramData\Tetera\tetera.toml
- opens nothing in Windows Firewall: with -OpenFirewall, the lab could reach port 5000, once [network] names an address beyond this PC
- starts the service Tetera
  would run: Start-Service -Name Tetera
- waits for the service to answer
  would wait: 127.0.0.1:5000 answers, for up to 60 s
"
    );
    assert_eq!(case(&scratch, FRESH), expected);
}

#[test]
fn an_upgrade_replaces_the_program_and_keeps_the_configuration_the_service_and_network() {
    let scratch = Scratch::new("packaging-upgrade");
    let out = case(
        &scratch,
        r#"
$machine = New-Machine
$machine.ProgramFolder = @{ Exists = $true; Program = $true; Web = $true }
$machine.Service = @{ CommandLine = '"C:\Program Files\Tetera\tetera-server.exe" --config C:\ProgramData\Tetera\tetera.toml'; Running = $true; ProcessId = 4242 }
$machine.Listening = @{ ProcessId = 4242; Name = 'tetera-server' }
$machine.DataRoot = @{ Exists = $true; Configuration = $true; NetworkOwner = 'S-1-5-18'; Items = @(
    @{ Name = 'tetera.toml'; Folder = $false }, @{ Name = 'network'; Folder = $true },
    @{ Name = 'logs'; Folder = $true }, @{ Name = 'cache'; Folder = $true }) }
$plan = @(Get-InstallPlan -Release 'D:\Releases\Tetera-0.2.0' -ProgramFolder 'C:\Program Files\Tetera' -DataRoot 'C:\ProgramData\Tetera' -Machine $machine)
Format-Plan $plan
"#,
    );
    let at = |what: &str| {
        out.find(what)
            .unwrap_or_else(|| panic!("the upgrade has no `{what}`: {out}"))
    };
    // Stopped only to replace what it runs, and started again.
    assert!(
        at("runs: Stop-Service -Name Tetera") < at("runs: Copy-Item"),
        "{out}"
    );
    assert!(
        at(r"Remove-Item -LiteralPath 'C:\Program Files\Tetera\web' -Recurse -Force")
            < at("runs: Copy-Item"),
        "{out}"
    );
    assert!(
        at("runs: Copy-Item") < at("runs: Start-Service -Name Tetera"),
        "{out}"
    );
    // Its process waited for, once it is stopped, so that nothing holds what it replaces.
    let ended = at("waits: process 4242 ends, for up to 60 s");
    assert!(
        at("runs: Stop-Service -Name Tetera") < ended && ended < at("runs: Remove-Item"),
        "{out}"
    );
    assert!(!out.contains("New-Item"), "both folders are there: {out}");
    // What the data root holds is given to the administrators, its folders all through, but
    // network\, which is the server's.
    let icacls = icacls();
    for line in [
        format!(r"runs: {icacls} C:\ProgramData\Tetera\cache /reset /T /C /Q"),
        format!(r"runs: {icacls} C:\ProgramData\Tetera\cache /setowner '*S-1-5-32-544' /T /C /Q"),
        format!(r"runs: {icacls} C:\ProgramData\Tetera\logs /reset /T /C /Q"),
        format!(r"runs: {icacls} C:\ProgramData\Tetera\tetera.toml /reset /C /Q"),
        format!(
            r"runs: {icacls} C:\ProgramData\Tetera\tetera.toml /setowner '*S-1-5-32-544' /C /Q"
        ),
    ] {
        assert!(out.contains(&line), "{line}: {out}");
    }
    assert!(
        !out.contains(r"Tetera\network /"),
        "network\\ is left alone: {out}"
    );
    assert!(
        out.contains(r"- leaves C:\ProgramData\Tetera\network to the server"),
        "{out}"
    );
    // The data root's own permissions aren't granted over all it holds.
    assert!(!out.contains(r"C:\ProgramData\Tetera /inheritance:r /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' '*S-1-5-32-545:(OI)(CI)RX' /T"), "{out}");
    assert!(
        out.contains(r"- keeps the configuration C:\ProgramData\Tetera\tetera.toml as it is"),
        "{out}"
    );
    assert!(!out.contains("Write-Configuration"), "{out}");
    assert!(
        out.contains(r"- keeps the service Tetera as it is installed"),
        "{out}"
    );
    assert!(!out.contains("--install"), "{out}");
}

#[test]
fn run_from_its_program_folder_it_repairs_without_copying_or_stopping() {
    let scratch = Scratch::new("packaging-repair");
    let out = case(
        &scratch,
        r#"
$machine = New-Machine
$machine.ProgramFolder = @{ Exists = $true; Program = $true; Web = $true }
$machine.Service = @{ CommandLine = '"C:\Program Files\Tetera\tetera-server.exe" --config C:\ProgramData\Tetera\tetera.toml'; Running = $true; ProcessId = 4242 }
$machine.Listening = @{ ProcessId = 4242; Name = 'tetera-server' }
$machine.DataRoot = @{ Exists = $true; Configuration = $true; NetworkOwner = ''; Items = @() }
$plan = @(Get-InstallPlan -Release 'C:\Program Files\Tetera' -ProgramFolder 'C:\Program Files\Tetera' -DataRoot 'C:\ProgramData\Tetera' -Machine $machine)
Format-Plan $plan
"#,
    );
    assert!(
        out.contains("- runs the release where it is, as it is in the program folder"),
        "{out}"
    );
    for absent in ["Copy-Item", "Remove-Item", "Stop-Service"] {
        assert!(!out.contains(absent), "{absent}: {out}");
    }
    assert!(
        out.contains(r"C:\Program Files\Tetera' /inheritance:r"),
        "restricted again: {out}"
    );
    assert!(
        out.contains(r"C:\ProgramData\Tetera /inheritance:r"),
        "restricted again: {out}"
    );
}

#[test]
fn a_service_installed_from_elsewhere_or_on_another_configuration_is_refused_and_nothing_runs() {
    let scratch = Scratch::new("packaging-elsewhere");
    let out = case(
        &scratch,
        r#"
foreach ($line in @('"D:\Old\tetera-server.exe" --config C:\ProgramData\Tetera\tetera.toml',
                    '"C:\Program Files\Tetera\tetera-server.exe" --config "D:\Lab Data\tetera.toml"')) {
    $machine = New-Machine
    $machine.Service = @{ CommandLine = $line; Running = $false; ProcessId = 0 }
    $plan = @(Get-InstallPlan -Release 'D:\Releases\Tetera-0.1.0' -ProgramFolder 'C:\Program Files\Tetera' -DataRoot 'C:\ProgramData\Tetera' -Machine $machine -DryRun)
    Format-Plan $plan -DryRun
    '---'
}
"#,
    );
    let cases: Vec<&str> = out.split("---\n").collect();
    assert!(
        cases[0].starts_with(r"refused: the service Tetera is installed already, from D:\Old\tetera-server.exe, not from C:\Program Files\Tetera\tetera-server.exe: uninstall it with the uninstall.ps1 beside it"),
        "{out}"
    );
    assert!(
        cases[1].starts_with(r"refused: the service Tetera is installed already on the configuration D:\Lab Data\tetera.toml, not on C:\ProgramData\Tetera\tetera.toml"),
        "{out}"
    );
    for refused in &cases[..2] {
        assert!(refused.ends_with("Nothing was changed.\n"), "{refused}");
        assert!(!refused.contains("would run"), "{refused}");
    }
}

#[test]
fn a_network_folder_another_account_made_is_refused_as_it_could_hold_their_token() {
    let scratch = Scratch::new("packaging-network");
    let out = case(
        &scratch,
        r"
foreach ($owner in @('S-1-5-21-9-9-9-1002', 'S-1-5-18', 'S-1-5-32-544', 'S-1-5-21-1-2-3-1001', '?')) {
    $machine = New-Machine
    $machine.DataRoot = @{ Exists = $true; Configuration = $false; NetworkOwner = $owner; Items = @(@{ Name = 'network'; Folder = $true }) }
    foreach ($dry in @($true, $false)) {
        $plan = @(Get-InstallPlan -Release 'D:\Releases\Tetera-0.1.0' -ProgramFolder 'C:\Program Files\Tetera' -DataRoot 'C:\ProgramData\Tetera' -Machine $machine -DryRun:$dry)
        $refused = @($plan | Where-Object { $_.Kind -eq 'refuse' } | ForEach-Object { $_.What })
        $noted = @($plan | Where-Object { $_.What -like 'who made*' } | ForEach-Object { $_.Kind })
        '{0} dry={1}: refused={2} {3}; noted={4}' -f $owner, $dry, $refused.Count, ($refused -join ''), ($noted -join '')
    }
}
",
    );
    let lines: Vec<&str> = out.lines().collect();
    // Another user's folder: refused, dry or not.
    for line in &lines[..2] {
        assert!(
            line.contains(r"refused=1 C:\ProgramData\Tetera\network was made by another account, S-1-5-21-9-9-9-1002, which can read the lab's token there or put its own in"),
            "{out}"
        );
    }
    // LocalSystem's, the administrators', and the installer's own: kept.
    for line in &lines[2..8] {
        assert!(line.contains("refused=0 ;"), "{out}");
    }
    // Unreadable: a dry run, not elevated, says a real run reads it; a real run refuses it.
    assert!(
        lines[8].starts_with("? dry=True: refused=0 ; noted=note"),
        "{out}"
    );
    assert!(
        lines[9].starts_with(
            r"? dry=False: refused=1 who made C:\ProgramData\Tetera\network can't be read"
        ),
        "{out}"
    );
}

#[test]
fn a_taken_port_is_refused_unless_the_service_holds_it_or_isnt_started() {
    let scratch = Scratch::new("packaging-port");
    let out = case(
        &scratch,
        r#"
function Show($machine, [switch] $NoStart) {
    $plan = @(Get-InstallPlan -Release 'D:\Releases\Tetera-0.1.0' -ProgramFolder 'C:\Program Files\Tetera' -DataRoot 'C:\ProgramData\Tetera' -Machine $machine -NoStart:$NoStart -DryRun)
    'refused: ' + (@($plan | Where-Object { $_.Kind -eq 'refuse' } | ForEach-Object { $_.What }) -join ' | ')
}
$machine = New-Machine
$machine.Port = 5004
$machine.Listening = @{ ProcessId = 777; Name = 'tetera-server' }
Show $machine
Show $machine -NoStart
$machine.Service = @{ CommandLine = '"C:\Program Files\Tetera\tetera-server.exe" --config C:\ProgramData\Tetera\tetera.toml'; Running = $true; ProcessId = 777 }
Show $machine
"#,
    );
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines[0],
        r"refused: port 5004 is taken already, by tetera-server (process 777), such as a server started in a console: stop it, or name another port in C:\ProgramData\Tetera\tetera.toml, and run this again",
        "{out}"
    );
    assert_eq!(
        lines[1], "refused: ",
        "not started, it needs no port: {out}"
    );
    assert_eq!(lines[2], "refused: ", "the service's own: {out}");
}

#[test]
fn windows_firewall_is_opened_only_when_asked_to_the_server_alone() {
    let scratch = Scratch::new("packaging-firewall");
    let out = case(
        &scratch,
        r"
foreach ($rule in @($false, $true)) {
    foreach ($open in @($false, $true)) {
        $machine = New-Machine
        $machine.FirewallRule = $rule
        $plan = @(Get-InstallPlan -Release 'D:\Releases\Tetera-0.1.0' -ProgramFolder 'C:\Program Files\Tetera' -DataRoot 'C:\ProgramData\Tetera' -Machine $machine -OpenFirewall:$open -DryRun)
        Format-Plan $plan -DryRun | Where-Object { $_ -match 'Firewall' }
        '---'
    }
}
",
    );
    let cases: Vec<&str> = out.split("---\n").collect();
    let open = r"would run: New-NetFirewallRule -Name Tetera -DisplayName Tetera -Description 'The Tetera service''s app and API, for the lab, which install.ps1 opened' -Direction Inbound -Action Allow -Protocol TCP -LocalPort 5000 -Program 'C:\Program Files\Tetera\tetera-server.exe' -Profile Domain,Private";
    assert!(
        cases[0].contains("- opens nothing in Windows Firewall"),
        "{out}"
    );
    assert!(!cases[0].contains("NetFirewallRule"), "{out}");
    assert!(
        cases[1].contains(open) && !cases[1].contains("Remove-NetFirewallRule"),
        "{out}"
    );
    assert!(
        cases[2].contains("- keeps Windows Firewall's rule Tetera as it is"),
        "{out}"
    );
    assert!(!cases[2].contains("NetFirewallRule"), "{out}");
    let removed = (cases[3].find("Remove-NetFirewallRule -Name Tetera")).expect(&out);
    let made = cases[3].find(open).expect(&out);
    assert!(removed < made, "made again: {out}");
}

#[test]
fn folders_that_arent_its_own_are_refused() {
    let scratch = Scratch::new("packaging-folders");
    let out = case(
        &scratch,
        r"
$pairs = @(
    @('C:\', 'C:\ProgramData\Tetera'),
    @($env:ProgramFiles, 'C:\ProgramData\Tetera'),
    @('C:\Program Files\Tetera', $env:ProgramData),
    @('Tetera', 'C:\ProgramData\Tetera'),
    @('\\lab\share\Tetera', 'C:\ProgramData\Tetera'),
    @('C:\Program Files\Tetera', 'C:\Program Files\Tetera\data'),
    @('C:\Lab\Tetera', 'C:\Lab'),
    @('C:\Program Files\Tetera', 'C:\Lab''s data'),
    @('C:\Program Files\Tetera', 'C:\Lab\[data]'),
    @('C:\Program Files\Tetera', 'C:\ProgramData\Tetera'),
    @('D:\Tetera\Program', 'D:\Tetera\Data'))
foreach ($pair in $pairs) { @(Get-FolderRefusals -ProgramFolder $pair[0] -DataRoot $pair[1]).Count }
",
    );
    let counts: Vec<&str> = out.lines().collect();
    assert_eq!(
        counts,
        ["1", "1", "1", "1", "1", "1", "1", "1", "1", "0", "0"],
        "{out}"
    );
}

#[test]
fn a_real_run_needs_an_administrator_and_a_whole_release() {
    let scratch = Scratch::new("packaging-administrator");
    let out = case(
        &scratch,
        r"
$machine = New-Machine
$machine.Elevated = $false
foreach ($dry in @($true, $false)) {
    $plan = @(Get-InstallPlan -Release 'D:\Releases\Tetera-0.1.0' -ProgramFolder 'C:\Program Files\Tetera' -DataRoot 'C:\ProgramData\Tetera' -Machine $machine -DryRun:$dry)
    'install dry={0}: {1}' -f $dry, (@($plan | Where-Object { $_.Kind -eq 'refuse' } | ForEach-Object { $_.What }) -join ' | ')
    $plan = @(Get-UninstallPlan -ProgramFolder 'C:\Program Files\Tetera' -DataRoot 'C:\ProgramData\Tetera' -Machine $machine -DryRun:$dry)
    'uninstall dry={0}: {1}' -f $dry, (@($plan | Where-Object { $_.Kind -eq 'refuse' } | ForEach-Object { $_.What }) -join ' | ')
}
$machine = New-Machine
$machine.Release = @{ Program = $true; App = $false; Template = $true }
$plan = @(Get-InstallPlan -Release 'D:\Releases\Tetera-0.1.0' -ProgramFolder 'C:\Program Files\Tetera' -DataRoot 'C:\ProgramData\Tetera' -Machine $machine -DryRun)
'part: ' + (@($plan | Where-Object { $_.Kind -eq 'refuse' } | ForEach-Object { $_.What }) -join ' | ')
",
    );
    let lines: Vec<&str> = out.lines().collect();
    let elevated = "it needs an administrator: run it from an elevated PowerShell";
    assert_eq!(lines[0], "install dry=True: ", "{out}");
    assert_eq!(lines[1], "uninstall dry=True: ", "{out}");
    assert_eq!(lines[2], format!("install dry=False: {elevated}"), "{out}");
    assert_eq!(
        lines[3],
        format!("uninstall dry=False: {elevated}"),
        "{out}"
    );
    assert_eq!(
        lines[4],
        r"part: D:\Releases\Tetera-0.1.0 isn't a whole release: it needs tetera-server.exe, the app in web\dist and tetera.toml beside this script; packaging\release.ps1 makes one",
        "{out}"
    );
}

#[test]
fn uninstalling_stops_and_removes_the_service_and_its_program_and_keeps_the_data_root() {
    let scratch = Scratch::new("packaging-uninstall");
    let system_root = system_root();
    let out = case(
        &scratch,
        r#"
function Show($machine) {
    $plan = @(Get-UninstallPlan -ProgramFolder 'C:\Program Files\Tetera' -DataRoot 'C:\ProgramData\Tetera' -Machine $machine -DryRun)
    Format-Plan $plan -DryRun
    '---'
}
$machine = New-Machine
$machine.ProgramFolder = @{ Exists = $true; Program = $true; Web = $true }
$machine.Service = @{ CommandLine = '"C:\Program Files\Tetera\tetera-server.exe" --config "D:\Lab Data\tetera.toml"'; Running = $true; ProcessId = 4242 }
$machine.FirewallRule = $true
Show $machine
$machine.ProgramFolder = @{ Exists = $true; Program = $false; Web = $false }
$machine.Service.Running = $false
$machine.FirewallRule = $false
Show $machine
$machine.Service = $null
Show $machine
$machine = New-Machine
$machine.Service = @{ CommandLine = '"D:\Old\tetera-server.exe" --config C:\ProgramData\Tetera\tetera.toml'; Running = $true; ProcessId = 4242 }
Show $machine
"#,
    );
    let cases: Vec<&str> = out.split("---\n").collect();
    let expected = format!(
        r"- stops the service Tetera
  would run: Stop-Service -Name Tetera
- waits for the service's process to end, so that nothing holds its program
  would wait: process 4242 ends, for up to 60 s
- uninstalls the service Tetera
  would run: & 'C:\Program Files\Tetera\tetera-server.exe' --uninstall
- waits for Windows to let the service go
  would wait: Windows lists no service Tetera, for up to 60 s
- removes Windows Firewall's rule Tetera
  would run: Remove-NetFirewallRule -Name Tetera
- removes the program folder C:\Program Files\Tetera, from outside it
  would run: Set-Location -LiteralPath {system_root}; Remove-Item -LiteralPath 'C:\Program Files\Tetera' -Recurse -Force
- keeps the data root D:\Lab Data, with its configuration, settings, datasets, logs and the lab's token, for the next install: remove it by hand once nothing in it is wanted
"
    );
    assert_eq!(
        cases[0], expected,
        "the data root is the one it was installed on"
    );
    // Its program gone, Windows' own sc.exe uninstalls it; a folder without the program stays.
    assert!(
        cases[1].contains(&format!(
            r"would run: {system_root}\System32\sc.exe delete Tetera"
        )),
        "{out}"
    );
    assert!(!cases[1].contains("Stop-Service"), "it was stopped: {out}");
    assert!(
        !cases[1].contains("process 4242 ends"),
        "a stopped service's process has ended: {out}"
    );
    assert!(
        cases[1].contains(r"- keeps C:\Program Files\Tetera, as it holds no tetera-server.exe"),
        "{out}"
    );
    assert!(
        cases[2].starts_with("- the service Tetera isn't installed\n"),
        "{out}"
    );
    assert!(
        cases[2].contains(r"- keeps the data root C:\ProgramData\Tetera,"),
        "{out}"
    );
    assert!(
        cases[3].starts_with(r"refused: the service Tetera runs D:\Old\tetera-server.exe, not C:\Program Files\Tetera\tetera-server.exe"),
        "{out}"
    );
}

#[test]
fn a_real_run_shows_what_each_step_says_and_stops_at_the_first_that_fails() {
    // Steps that change nothing, run for real: what each says is shown under it, not
    // returned, so the run gives true alone; a step that fails stops the run there.
    let scratch = Scratch::new("packaging-real-run");
    let out = case(
        &scratch,
        r#"
$cmd = Join-Path $env:SystemRoot 'System32\cmd.exe'
$plan = @(
    (New-Step -Kind run -What 'says two things' -Line 'Write-Output' -Run { param($With) 'said by the step'; 42 } -With @{}),
    (New-Note 'a note, which runs nothing'),
    (New-ProgramStep -What 'runs a program' -Program $cmd -Arguments @('/c', 'echo', 'said-by-cmd')),
    (New-CmdletStep -What 'runs a cmdlet' -Command 'Get-Item' -Parameters ([ordered]@{ LiteralPath = $cmd }))
)
$ran = Invoke-Plan $plan
"returned: $($ran.GetType().Name) $ran"
$failing = @(
    (New-ProgramStep -What 'runs a program that fails' -Program $cmd -Arguments @('/c', 'exit', '3')),
    (New-Step -Kind run -What 'comes after it' -Line 'Write-Output' -Run { param($With) 'ran after the failure' } -With @{})
)
try { $ran = Invoke-Plan $failing; "returned: $ran" } catch { "failed: $($_.Exception.Message)" }
"#,
    );
    let expected = r"- says two things
  runs: Write-Output
    said by the step
    42
- a note, which runs nothing
- runs a program
  runs: C:\WINDOWS\System32\cmd.exe /c echo said-by-cmd
    said-by-cmd
- runs a cmdlet
  runs: Get-Item -LiteralPath C:\WINDOWS\System32\cmd.exe
returned: Boolean True
- runs a program that fails
  runs: C:\WINDOWS\System32\cmd.exe /c exit 3
failed: it stopped at this step, 'runs a program that fails', with the steps before it done: cmd.exe ended with 3
";
    let system_root = system_root();
    assert_eq!(out, expected.replace(r"C:\WINDOWS", &system_root));
}

#[test]
fn the_service_stopped_its_process_is_waited_for_until_it_ends() {
    // On a second's limit: a process that has ended is waited for no longer, nor one of its
    // id by another name, which is another's; one still running is given up on, and said.
    let scratch = Scratch::new("packaging-ended");
    let out = case(
        &scratch,
        r#"
$TeteraWaitSeconds = 1
"pid: $PID"
$cmd = Join-Path $env:SystemRoot 'System32\cmd.exe'
$ended = Start-Process -FilePath $cmd -ArgumentList '/c', 'exit' -WindowStyle Hidden -PassThru
$ended.WaitForExit()
Wait-Ended -ProcessId $ended.Id -Name 'cmd'
'ended: waited for no longer'
Wait-Ended -ProcessId $PID
'another: waited for no longer'
try { Wait-Ended -ProcessId $PID -Name 'powershell'; 'running: returned' } catch { "running: $($_.Exception.Message)" }
"#,
    );
    let pid = (out.lines().next())
        .and_then(|line| line.strip_prefix("pid: "))
        .unwrap_or_else(|| panic!("no pid: {out}"));
    assert_eq!(
        out,
        format!(
            "pid: {pid}\nended: waited for no longer\nanother: waited for no longer\nrunning: the \
             service's process, {pid}, hadn't ended 1 s after the service stopped: Stop-Process \
             -Id {pid} ends it, and then this can run again\n"
        )
    );
}

#[test]
fn the_scripts_dry_runs_read_this_pc_and_change_nothing() {
    let scratch = Scratch::new("packaging-dry-run");
    // A release, the server a placeholder, as a dry run never runs it.
    let release = scratch.0.join("release");
    std::fs::create_dir_all(release.join("web").join("dist")).unwrap();
    for file in ["install.ps1", "uninstall.ps1", "steps.ps1", "tetera.toml"] {
        std::fs::copy(packaging().join(file), release.join(file)).unwrap();
    }
    std::fs::write(release.join("tetera-server.exe"), b"").unwrap();
    std::fs::write(
        release.join("web").join("dist").join("index.html"),
        b"<!doctype html>",
    )
    .unwrap();
    let program = scratch.0.join("program");
    let data = scratch.0.join("data");
    let listing = || {
        let mut names: Vec<String> = (std::fs::read_dir(&scratch.0).unwrap())
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let before = listing();
    let folders = [
        "-DataRoot",
        data.to_str().unwrap(),
        "-ProgramFolder",
        program.to_str().unwrap(),
    ];
    let install = run_file(
        &release.join("install.ps1"),
        &[&["-DryRun", "-OpenFirewall"][..], &folders[..]].concat(),
    );
    let (out, err) = said(&install);
    assert!(
        out.starts_with("A dry run of install.ps1, which changes nothing"),
        "{out}\n{err}"
    );
    // This PC's service and port are as they are: the plan is the fresh one, or a refusal
    // for one of them, and in neither does anything change.
    let fresh = out.contains(&format!("- makes the program folder {}", program.display()));
    let refused = out.contains("refused: the service Tetera is installed already")
        || out.contains("refused: port 5000 is taken already");
    assert!(fresh != refused, "{out}\n{err}");
    if fresh {
        assert!(install.status.success(), "{out}\n{err}");
        assert!(
            out.contains(&format!("- makes the data root {}", data.display())),
            "{out}"
        );
        assert!(
            out.contains("would run: New-NetFirewallRule -Name Tetera"),
            "{out}"
        );
        assert!(
            out.contains("  would wait: 127.0.0.1:5000 answers"),
            "{out}"
        );
    } else {
        assert_eq!(install.status.code(), Some(1), "{out}\n{err}");
        assert!(out.contains("Nothing was changed."), "{out}");
    }
    let uninstall = run_file(
        &release.join("uninstall.ps1"),
        &[&["-DryRun"][..], &folders[..]].concat(),
    );
    let (out, err) = said(&uninstall);
    assert!(
        out.starts_with("A dry run of uninstall.ps1, which changes nothing"),
        "{out}\n{err}"
    );
    assert!(
        out.contains("- the service Tetera isn't installed")
            || out.contains("refused: the service Tetera runs"),
        "{out}\n{err}"
    );
    assert_eq!(listing(), before, "a dry run makes nothing");
}

#[test]
fn the_scripts_parse_as_windows_powershell_5_1_reads_them_in_ascii_alone() {
    let scratch = Scratch::new("packaging-parse");
    let scripts = [
        "steps.ps1",
        "record.ps1",
        "install.ps1",
        "uninstall.ps1",
        "release.ps1",
    ];
    for script in scripts {
        let text = std::fs::read(packaging().join(script)).unwrap();
        // 5.1 reads a file without a byte order mark in the PC's own code page.
        assert!(text.is_ascii(), "{script} isn't ASCII alone");
    }
    let list = (scripts.iter())
        .map(|script| quoted(&packaging().join(script)))
        .collect::<Vec<_>>()
        .join(", ");
    let out = case(
        &scratch,
        &format!(
            r"
foreach ($file in @({list})) {{
    $tokens = $null; $errors = $null
    [void][System.Management.Automation.Language.Parser]::ParseFile($file, [ref]$tokens, [ref]$errors)
    '{{0}}: {{1}}' -f (Split-Path -Leaf $file), (@($errors | ForEach-Object {{ $_.Message }}) -join ' | ')
}}
$PSVersionTable.PSVersion.Major
"
        ),
    );
    let lines: Vec<&str> = out.lines().collect();
    for (line, script) in lines.iter().zip(scripts) {
        assert_eq!(*line, format!("{script}: "), "{out}");
    }
    assert_eq!(
        lines[scripts.len()],
        "5",
        "Windows PowerShell 5.1 read them: {out}"
    );
}

/// What `cargo metadata --format-version 1 --filter-platform` would say of a workspace of two
/// crates, the server and a library it depends on, made up: the server depends on `alpha`,
/// which depends on `delta`; on `beta` only to test, and `gamma` only to build; the library
/// depends on `epsilon`, which names a licence file, not a licence; `zeta` is reached by none.
const METADATA: &str = r#"{
  "packages": [
    {"name": "tetera-server", "version": "0.1.0", "id": "path+file:///D:/t/crates/tetera-server#0.1.0", "license": "MIT", "license_file": null},
    {"name": "tetera-core", "version": "0.1.0", "id": "path+file:///D:/t/crates/tetera-core#0.1.0", "license": "MIT", "license_file": null},
    {"name": "alpha", "version": "1.0.0", "id": "registry+https://github.com/rust-lang/crates.io-index#alpha@1.0.0", "license": "MIT", "license_file": null},
    {"name": "beta", "version": "2.0.0", "id": "registry+https://github.com/rust-lang/crates.io-index#beta@2.0.0", "license": "Apache-2.0", "license_file": null},
    {"name": "gamma", "version": "0.3.0", "id": "registry+https://github.com/rust-lang/crates.io-index#gamma@0.3.0", "license": "MIT", "license_file": null},
    {"name": "delta", "version": "1.1.0", "id": "registry+https://github.com/rust-lang/crates.io-index#delta@1.1.0", "license": "MIT OR Apache-2.0", "license_file": null},
    {"name": "delta", "version": "0.9.0", "id": "registry+https://github.com/rust-lang/crates.io-index#delta@0.9.0", "license": "MIT", "license_file": null},
    {"name": "epsilon", "version": "0.1.0", "id": "registry+https://github.com/rust-lang/crates.io-index#epsilon@0.1.0", "license": null, "license_file": "LICENSE.txt"},
    {"name": "zeta", "version": "5.0.0", "id": "registry+https://github.com/rust-lang/crates.io-index#zeta@5.0.0", "license": "MIT", "license_file": null}
  ],
  "workspace_members": ["path+file:///D:/t/crates/tetera-server#0.1.0", "path+file:///D:/t/crates/tetera-core#0.1.0"],
  "resolve": {
    "nodes": [
      {"id": "path+file:///D:/t/crates/tetera-server#0.1.0", "deps": [
        {"pkg": "path+file:///D:/t/crates/tetera-core#0.1.0", "dep_kinds": [{"kind": null, "target": null}]},
        {"pkg": "registry+https://github.com/rust-lang/crates.io-index#alpha@1.0.0", "dep_kinds": [{"kind": null, "target": null}]},
        {"pkg": "registry+https://github.com/rust-lang/crates.io-index#beta@2.0.0", "dep_kinds": [{"kind": "dev", "target": null}]},
        {"pkg": "registry+https://github.com/rust-lang/crates.io-index#gamma@0.3.0", "dep_kinds": [{"kind": "build", "target": null}]}
      ]},
      {"id": "path+file:///D:/t/crates/tetera-core#0.1.0", "deps": [
        {"pkg": "registry+https://github.com/rust-lang/crates.io-index#epsilon@0.1.0", "dep_kinds": [{"kind": null, "target": null}]}
      ]},
      {"id": "registry+https://github.com/rust-lang/crates.io-index#alpha@1.0.0", "deps": [
        {"pkg": "registry+https://github.com/rust-lang/crates.io-index#delta@1.1.0", "dep_kinds": [{"kind": "dev", "target": null}, {"kind": null, "target": null}]},
        {"pkg": "registry+https://github.com/rust-lang/crates.io-index#delta@0.9.0", "dep_kinds": [{"kind": null, "target": null}]}
      ]},
      {"id": "registry+https://github.com/rust-lang/crates.io-index#beta@2.0.0", "deps": [
        {"pkg": "registry+https://github.com/rust-lang/crates.io-index#zeta@5.0.0", "dep_kinds": [{"kind": null, "target": null}]}
      ]},
      {"id": "registry+https://github.com/rust-lang/crates.io-index#gamma@0.3.0", "deps": []},
      {"id": "registry+https://github.com/rust-lang/crates.io-index#delta@1.1.0", "deps": []},
      {"id": "registry+https://github.com/rust-lang/crates.io-index#delta@0.9.0", "deps": []},
      {"id": "registry+https://github.com/rust-lang/crates.io-index#epsilon@0.1.0", "deps": []},
      {"id": "registry+https://github.com/rust-lang/crates.io-index#zeta@5.0.0", "deps": []}
    ],
    "root": null
  },
  "target_directory": "D:\\t\\target",
  "version": 1
}"#;

/// What npm's lock, lockfileVersion 3, would say of an app made up: the app itself, under the
/// empty key; a package it ships, at two paths; a tool, marked dev; one nested at another
/// version; one naming no licence; and a link to a workspace.
const LOCK: &str = r#"{
  "name": "tetera-web",
  "version": "0.1.0",
  "lockfileVersion": 3,
  "requires": true,
  "packages": {
    "": {"name": "tetera-web", "version": "0.1.0", "license": "MIT", "dependencies": {"vue": "3.5.47"}},
    "node_modules/vue": {"version": "3.5.47", "license": "MIT"},
    "node_modules/@vue/shared": {"version": "3.5.47", "license": "MIT"},
    "node_modules/vite": {"version": "7.0.0", "dev": true, "license": "MIT"},
    "node_modules/reka-ui/node_modules/@vue/shared": {"version": "3.5.47", "license": "MIT"},
    "node_modules/reka-ui/node_modules/vue": {"version": "3.4.0", "license": "MIT"},
    "node_modules/odd": {"version": "1.0.0"},
    "node_modules/tools": {"resolved": "tools", "link": true}
  }
}"#;

#[test]
fn the_build_record_names_the_commit_and_the_licences_of_what_the_server_and_the_app_are_made_of() {
    let scratch = Scratch::new("packaging-record");
    std::fs::write(scratch.0.join("metadata.json"), METADATA).unwrap();
    std::fs::write(scratch.0.join("lock.json"), LOCK).unwrap();
    let out = case(
        &scratch,
        &format!(
            r#"
$metadata = Read-Json ([System.IO.File]::ReadAllText({metadata}))
$lock = Read-Json ([System.IO.File]::ReadAllText({lock}))
foreach ($status in @('', " M crates/tetera-server/src/lib.rs`n?? notes.md`n")) {{
    Format-BuildRecord -Version '0.1.0' -Commit '0123456789abcdef0123456789abcdef01234567' -Committed '2026-12-24T10:00:00-08:00' -Built '2026-12-26' -CargoProfile 'release' -Changes (Get-Changes $status) -Crates (Get-ServerCrates -Metadata $metadata) -Packages (Get-AppPackages -Lock $lock)
    '==='
}}
"#,
            metadata = quoted(&scratch.0.join("metadata.json")),
            lock = quoted(&scratch.0.join("lock.json")),
        ),
    );
    let records: Vec<&str> = out.split("===\n").collect();
    let expected = "# What this release of Tetera is built from

Tetera 0.1.0, built on 2026-12-26 in Cargo's release profile, from the commit `0123456789abcdef0123456789abcdef01234567`, committed 2026-12-24T10:00:00-08:00.

Nothing was changed since that commit.

Tetera's own code is under the MIT licence, in LICENSE. What it is made of besides:

- **The server's crates,** 4 of them, below, each with the licence its own Cargo.toml names.
- **The app's packages,** 4 of them, below, each with the licence npm's lock names. The tools that build and test the app aren't in it, and aren't listed.
- **The C libraries built into the server, and the API pages it serves,** in THIRD_PARTY_NOTICES.md, with their licences in licenses\\.

## The server's crates

| Crate | Version | Licence |
|---|---|---|
| alpha | 1.0.0 | MIT |
| delta | 0.9.0 | MIT |
| delta | 1.1.0 | MIT OR Apache-2.0 |
| epsilon | 0.1.0 | its own, in LICENSE.txt |

## The app's packages

| Package | Version | Licence |
|---|---|---|
| @vue/shared | 3.5.47 | MIT |
| odd | 1.0.0 | none named |
| vue | 3.4.0 | MIT |
| vue | 3.5.47 | MIT |

";
    assert_eq!(records[0], expected);
    assert!(
        records[1].contains(
            "It was built with 2 changes not committed, as `git status --porcelain` listed them, so the commit alone doesn't make it again:\n\n     M crates/tetera-server/src/lib.rs\n    ?? notes.md\n"
        ),
        "{}",
        records[1]
    );
    assert!(
        !records[1].contains("Nothing was changed"),
        "{}",
        records[1]
    );
}

#[test]
fn the_release_configuration_is_one_the_service_reads_and_install_names_its_data_root() {
    let scratch = Scratch::new("packaging-configuration");
    let template = packaging().join("tetera.toml");
    let config = Config::load(&template).expect("the release's configuration reads");
    assert_eq!(config.server.port, 5000);
    assert_eq!(config.data.root, Path::new(r"C:\ProgramData\Tetera"));
    assert!(!config.power.dry_run, "the service's power acts");
    assert_eq!(
        config.network,
        tetera_server::network::Settings::default(),
        "on this PC alone"
    );
    assert!(config.log.file);
    assert_eq!(config.devices.stage.as_deref(), Some("sim-stage"));
    assert_eq!(config.devices.camera.as_deref(), Some("sim-camera"));
    assert_eq!(config.web, Default::default(), "the app beside the program");
    // install.ps1 names the data root, and nothing else changes.
    let root = scratch.0.join("Lab data");
    let written = scratch.0.join("tetera.toml");
    let out = case(
        &scratch,
        &format!(
            r##"
Write-Configuration -Template {template} -Path {written} -DataRoot {root}
foreach ($text in @("[server]`nport = 5003 # the lab's", "[log]`nport = 1`n[server]`nport=5005", "# [server]`n# port = 1", "[server]`n[data]`nport = 1")) {{
    Get-ConfiguredPort $text
}}
try {{ ConvertTo-Configuration -Text "[data]`nroot = 'a'`n[web]`nroot = 'b'`n" -DataRoot 'C:\x' }} catch {{ $_.Exception.Message }}
"##,
            template = quoted(&template),
            written = quoted(&written),
            root = quoted(&root),
        ),
    );
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[..4], ["5003", "5005", "5000", "5000"], "{out}");
    assert_eq!(
        lines[4], "the release's tetera.toml names the data root 2 times, not once",
        "{out}"
    );
    let bytes = std::fs::read(&written).unwrap();
    assert!(
        !bytes.starts_with(&[0xEF, 0xBB, 0xBF]),
        "no byte order mark"
    );
    let installed = Config::load(&written).expect("the configuration install.ps1 writes reads");
    assert_eq!(installed.data.root, root);
    assert_eq!(
        Config {
            data: config.data.clone(),
            ..installed
        },
        config,
        "it differs in its data root alone"
    );
}
