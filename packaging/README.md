# Tetera's release, and the Windows service

Tetera's server runs as the Windows service `Tetera`, as LocalSystem, started with Windows and
restarted after a failure (P2.15, ADR-0031). This folder makes the release and installs it:

| File | What it does |
|---|---|
| `release.ps1` | Builds a release, in a folder of its own: `target\release-package\Tetera-<version>` |
| `record.ps1` | Writes the release's `BUILD.md`: the commit, and the licences of what it is made of |
| `install.ps1` | Installs the release as the service, or upgrades it |
| `uninstall.ps1` | Uninstalls the service, and keeps the data |
| `steps.ps1` | What the two scripts do, as data, so that a dry run says each command a real run would run |
| `tetera.toml` | The configuration `install.ps1` writes into the data root |

The scripts are Windows PowerShell 5.1's, which every Windows 10 and 11 has. Windows runs a
script it didn't make only as its execution policy lets it, so each is run here as
`powershell -ExecutionPolicy Bypass -File <script>`, which changes that policy for that one run
alone.

## The release

`release.ps1`, run from this repository, builds the server with Cargo from `Cargo.lock` as it
is, and the app with npm from its lock, then lays out:

```text
Tetera-0.1.0\
  tetera-server.exe        the server
  web\dist\                the app it serves at /
  tetera.toml              the configuration install.ps1 writes into the data root
  install.ps1  uninstall.ps1  steps.ps1  README.md
  BUILD.md                 the commit it was built from, and the licences of what it is made of
  LICENSE  THIRD_PARTY_NOTICES.md  licenses\
```

```powershell
powershell -ExecutionPolicy Bypass -File packaging\release.ps1
```

`-CargoProfile debug` builds quicker, to try the scripts on; `-NoBuild` lays out what was built
before; `-Out` makes it elsewhere. `BUILD.md` says if the build had changes not committed, as
then the commit alone doesn't make it again.

## Installing

From the release's folder, in an elevated PowerShell (Run as administrator):

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1 -DryRun
powershell -ExecutionPolicy Bypass -File .\install.ps1
```

The dry run needs no administrator, and changes nothing: it says each step, and the command a
real run would run, word for word. A real run says each step as it runs it, with what its
program says under it, and, if one fails, which, with the steps before it done. It refuses, and changes nothing, if the service is
installed already from another folder or on another configuration, if `network\` in the data
root was made by another account, or if the port is taken, such as by a server started in a
console. Then it:

1. **Stops the service,** if it runs, to replace what it runs, and waits for its process to
   end, as Windows says the service has stopped while its process may still hold the program.
2. **Copies the release into the program folder,** `C:\Program Files\Tetera`, which only
   LocalSystem and the administrators may change, as the service runs what is there as
   LocalSystem. The app installed before is removed first, so that none of its files stays.
3. **Restricts the data root,** `C:\ProgramData\Tetera`: LocalSystem and the administrators may
   change it, and the PC's users read it, with `icacls` by each account's SID. So no ordinary
   user may make anything in it, nor change what the service reads: `cache\kernels`, the
   compiled kernels, and everything in the data root inherit it. What is there already, from a
   server run in a console, is given to the administrators, and set to inherit the data root's
   permissions alone, but for `network\`, which is the server's: it restricts that folder on
   every start, and keeps the lab's token in it (ADR-0033). The data root isn't granted over
   with `/T`, which would reach `network\` too.
4. **Writes the configuration,** `tetera.toml` in the data root, from the release's, naming the
   data root, unless one is there: an upgrade keeps it.
5. **Installs the service** with `tetera-server.exe --install --config <the configuration>`: run
   as LocalSystem, started with Windows, and restarted by Windows 5 s after a failure, then 30 s,
   then 60 s after each one after that, the count starting again after a day without one.
6. **Starts it,** and waits for it to answer on `127.0.0.1:<port>`.

| Parameter | |
|---|---|
| `-DryRun` | Says what it would do, and changes nothing |
| `-DataRoot <folder>` | Another data root than `C:\ProgramData\Tetera` |
| `-ProgramFolder <folder>` | Another program folder than `C:\Program Files\Tetera` |
| `-OpenFirewall` | Opens the configuration's port in Windows Firewall, to the server alone, on domain and private networks |
| `-NoStart` | Installs it without starting it |

**Windows Firewall** stays closed unless `-OpenFirewall` is given: the server listens on this PC
alone until the configuration's `[network]` names an address the lab reaches it on (ADR-0033),
and only then does the lab need the port open. A lab network that Windows calls public needs the
rule changed by hand, or the network made private.

Once installed, the app is at `http://127.0.0.1:5000/` on this PC. The data root is the
service's, and stays so when the service is uninstalled: a server started in a console as a
user who isn't elevated can no longer write to it. So a console run then takes a data root of
its own, as the tests' and `configs\checkpoint-a.toml` do; and a trial of the service, which
shouldn't take over `C:\ProgramData\Tetera`, is installed with a `-DataRoot` of its own.

## Upgrading, and repairing

`install.ps1` from a newer release, with the same `-DataRoot` and `-ProgramFolder`, stops the
service, replaces the program and the app, restricts the data root again, keeps the
configuration and the data, and starts it. The service stays installed as it was: to change how
it is installed, such as its data root, `uninstall.ps1` and then `install.ps1`, which keeps the
data. Run from its own program folder, `install.ps1` restricts the folders again, and starts the
service, without copying anything.

## Uninstalling

```powershell
powershell -ExecutionPolicy Bypass -File .\uninstall.ps1 -DryRun
powershell -ExecutionPolicy Bypass -File .\uninstall.ps1
```

It stops the service and waits for its process to end, uninstalls it with
`tetera-server.exe --uninstall`, waits for Windows to let it go, removes Windows Firewall's rule `Tetera` if `install.ps1` made one, and removes the
program folder. **It keeps the data root,** with the configuration, the settings, the datasets,
the logs and the lab's token, for the next install: remove it by hand once nothing in it is
wanted. It refuses a service installed from another folder than `-ProgramFolder` names.

## The service

- **Its files:** the configuration is `C:\ProgramData\Tetera\tetera.toml`; the log is
  `logs\tetera-server.log` in the data root, the one before it `tetera-server.previous.log`. A
  configuration the server refuses is said in `logs\tetera-server.log` beside the configuration,
  as the service has no console; the service then stops.
- **Its stop:** Windows' stop, `Stop-Service Tetera`, and the PC's shutdown end the server as
  Ctrl+C does in a console: it stops taking requests, finishes the ones it has, and stops its
  devices. A user logging off doesn't stop it.
- **Restarting it:** the app's Power tab, or `Restart-Service -Name Tetera -Force` from an
  elevated PowerShell. Windows restarts it after a failure on its own.
- **Its command line,** in Windows' list of services, is a console's: `tetera-server.exe` only
  asks Windows whether it started it as the service, and runs in the console if not. The one
  command line runs both.
- **Python's extensions** run under uv, which the service runs as LocalSystem: so the
  configuration's `[python] uv` names one in a folder only the administrators may change, never
  one in a user's folder. uv's cache is LocalSystem's own, empty at first, so the first start
  that makes an environment needs the network, as `offline` is off unless the configuration
  says otherwise.
- **Long paths** need Windows' `LongPathsEnabled`, which neither script sets: it is a setting
  of the PC's, for its owner to choose.

## Checking it

The service's code runs in the tests without being installed (`crates/tetera-server/tests/service.rs`),
and the scripts' plans, and the dry runs of the scripts themselves, in
`crates/tetera-server/tests/service_packaging.rs`, which change nothing.

`crates/tetera-server/tests/service_installed.rs` installs the service for real, with these
scripts, in a program folder and a data root of its own, starts it, kills it to see Windows
restart it, restarts it as Power does, stops it and uninstalls it. It changes the PC, so it
runs only when `TETERA_SERVICE` is `1`, from an elevated PowerShell, with the owner's word, and
refuses to run while a service `Tetera` is installed:

```powershell
$env:TETERA_SERVICE = '1'; cargo test -p tetera-server --test service_installed -- --nocapture
```
