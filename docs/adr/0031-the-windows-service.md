# ADR-0031: The Windows service

- **Status:** Accepted
- **Date:** 2026-12-27
- **Phase:** P2.15

## Context

The laptop is the instrument (plan §1), so the server runs as a Windows service, started with Windows, as LocalSystem, as teta-wot's installer makes it; a narrower account can come later (plan Q5). Until M2 it ran only in a console.

What it stands on:

- **teta-wot v0.2.0's `windows-service` feature** (`teta_wot::server::service`): `run_as_service` gives the program to the Service Control Manager, says `NotAService` at once if the program wasn't started by it, and gives the program's own code a stop that completes when Windows asks it to stop, or the PC shuts down; `install` registers a service as LocalSystem, started with Windows or by hand, with no failure actions; `uninstall` asks it to stop, without waiting, and removes it. It accepts Windows' stop and shutdown, not the pre-shutdown, and tells Windows a stop may take the hint it is given.
- **The server's own stop, in a console,** is teta-wot's `shutdown_signal`: Ctrl+C, Ctrl+Break, the console's closing, and a user logging off or the PC shutting down. A service hears each user's logoff too.
- **P2.00's `run`** asks `service::run` first, and runs in the console if it answers nothing.
- **What other phases ask of it:** power restarts the service `Tetera` by `Restart-Service -Name Tetera -Force`, and knows the server is the service by `sc.exe queryex Tetera`'s process (P2.16, ADR-0032); the installer keeps an ordinary user from making `network\` in the data root before the service does, and leaves that folder, and the token in it, to the server (P2.21, ADR-0033); `cache\kernels` is writable by the service and the administrators alone (P1.03); the release says what it was built from, and the licences of what it is made of (P1.18); a fault the GPU's driver leaves the process in is recovered by starting it again (P1.10, ADR-0017).

## Decision

### One program, run two ways, and Windows tells them apart

- **Every start asks the Service Control Manager first,** but `--install`, `--uninstall` and `--emit-api`: teta-wot's `run_as_service`, by `StartServiceCtrlDispatcherW`, which answers at once, with Windows' error 1063, a program Windows didn't start as a service. Then the server runs in the console as before. Asking costs a console's start 1 to 2 ms, as measured on this laptop, and needs no flag.
- **The service's command line is a console's:** `tetera-server.exe --config <the configuration, in full>`, and `--port` if `--install` was given one. The one command line runs the server in a console too.
- **The service is named `Tetera`,** as power restarts it (`service::NAME`, `tetera_api_system::SERVICE`, a test holds them equal).

### Its stop is `listen`'s

- **The stop Windows gives** for its stop, and for the PC's shutdown, is the stop `listen` serves until: the server stops taking requests, finishes the ones it has, then stops its Things and its devices, as Ctrl+C does in a console. It never listens to `shutdown_signal`, which would stop the service whenever a user logged off.
- **It tells Windows a stop may take 30 s** (`service::STOP_HINT`), while teta-wot's grace for the requests is 5 s. At the PC's shutdown Windows gives a service what `WaitToKillServiceTimeout` says, 5 s on this laptop.
- **How it ends is its exit code:** 0 for a graceful stop, which Windows takes as an end; 1 if the server failed, and 2 if its configuration won't do, which Windows takes as a failure, as each is a service-specific error.

### Started by Windows

- **It runs in its program's folder,** as a service starts in Windows' own: so the app is `web\dist` beside `tetera-server.exe`, and the release's configuration names no `[web]`.
- **A configuration that won't do is said in `logs\tetera-server.log` beside it,** as the service has no console to say it in, and a configuration that won't do can't be trusted for its data root; then the service stops, with 2. The data root isn't made.
- **What it logs goes to the data root's log, as in a console.** Its standard output and error go nowhere, which Rust's own printing takes as written.
- **`[service]` stays empty:** nothing about the service is the configuration's to choose yet.

### `--install` and `--uninstall`

- **`--install`** reads the configuration it is given first, `C:\ProgramData\Tetera\tetera.toml` without `--config`, and refuses one that won't do. It then registers the service with teta-wot's `install`, as LocalSystem, started with Windows, and sets what Windows does after a failure with Windows' own `sc.exe`, run by its full path, as P2.16 runs `reg`: started again 5 s after a failure, 30 s after the next one, and 60 s after each one after that, the count starting again after a day without one (`sc.exe failure`), an exit other than 0 being one (`sc.exe failureflag`). If those fail, the service is uninstalled again, so that `--install` does all of it or nothing. It doesn't start the service.
- **`--uninstall`** removes the service with teta-wot's `uninstall`; Windows lets it go once its process has ended. The data root is left as it is.
- **Both need an administrator,** and say so in the server's words, with Windows' after them, as for a service installed already, one not installed, or one being removed.

### The release, and its scripts

`packaging/` holds the release and the scripts that install it, in Windows PowerShell 5.1, which every Windows 10 and 11 has, and in ASCII, which 5.1 reads alike whatever it takes a file's encoding to be.

- **The release** (`release.ps1`): `tetera-server.exe`, the app in `web\dist`, the configuration `install.ps1` writes, the scripts, and `BUILD.md`, which says the commit it was built from, whether anything had changed since, and the licences of the server's crates, as `cargo metadata --filter-platform` gives them, each crate the server's normal dependencies reach, as Tetera's build script found them, and of the app's packages, as npm's lock gives them, without the tools. `THIRD_PARTY_NOTICES.md` and `licenses\` give the C libraries and the API's pages. It needs no tool the build doesn't.
- **`install.ps1`** copies the release into `C:\Program Files\Tetera` and restricts that folder: LocalSystem and the administrators may change it, as the service runs what is there as LocalSystem, and the PC's users read it. It restricts the data root alike, by each account's SID, with `icacls`, so that no ordinary user may make anything in it. The data root isn't granted over with `/T`, which would reach `network\`; what is in it already is set to inherit the data root's permissions alone, and given to the administrators, but `network\`, the server's own. It writes the configuration unless one is there, installs the service with `--install`, opens Windows Firewall only with `-OpenFirewall`, and starts the service, waiting for it to answer. Run again, it upgrades: the service is stopped, and its process waited for, as Windows says a service has stopped while its process may still hold the program; then the program is replaced, the configuration, the data and the service's registration kept.
- **`uninstall.ps1`** stops the service, waits for its process to end, uninstalls it with `--uninstall`, waits for Windows to let it go, removes the firewall's rule and the program folder, and keeps the data root, the token in it too.
- **Each script's steps are data** (`steps.ps1`): each says what it does and the command it runs, so that `-DryRun` says each command a real run would run, word for word, and changes nothing. A real run says each step as it runs it, with what its program says under it, and which failed, if one does.
- **They refuse, and change nothing,** for a service installed from another folder, or on another configuration; a `network\` another account made, which could hold their token or read the lab's; a port something else holds; a folder that isn't one of its own; or, in a real run, a PowerShell that isn't elevated.

### Its tests

The service's code runs in the tests without being installed: the dispatcher behind a trait, given a stand-in; `serve_until`, which the Service Control Manager runs, in a process of its own, stopped as Windows would stop it and ending gracefully through `listen`; the scripts' plans for PCs the tests make up, and each script whole as a dry run; and the build's record from what git, cargo and npm would say, made up. The test that installs it, with the scripts, runs only with `TETERA_SERVICE=1`, from an elevated PowerShell, with the owner's word.

## Consequences

- **Gains:**
  - the instrument serves from the PC's start, whoever logs on or off, and is started again after a failure, a GPU's fault (ADR-0017) too;
  - one program, and one command line, for the service and the console; nothing else is installed beside it;
  - what the scripts change is said before they change it, and a dry run shows it all without an administrator;
  - an ordinary user of the PC can't change what LocalSystem runs or reads, nor plant a `network\` for the token.
- **Costs:**
  - **the data root is the service's,** and stays so when the service is uninstalled: a server started in a console by a user who isn't elevated can no longer write to `C:\ProgramData\Tetera`, so a console run then takes a data root of its own, as the tests' and `configs\checkpoint-a.toml` do, and a trial of the service a `-DataRoot` of its own;
  - every start but three asks Windows whether it is the service: 1 to 2 ms;
  - at the PC's shutdown the server has Windows' 5 s, as teta-wot doesn't take the pre-shutdown, which would give it longer.
- **For Checkpoint B's seventh step,** with the owner's word, from an elevated PowerShell: a release made by `packaging\release.ps1`; its `install.ps1`, which starts the service as LocalSystem; the app at `http://127.0.0.1:5000/`; Power's restart; and its `uninstall.ps1`. That it starts with Windows is seen on the PC's next start. `TETERA_SERVICE=1` runs the same steps as a test, in folders of its own.
- **To watch:**
  - **Python's extensions under LocalSystem:** `[python] uv` must name a uv only the administrators may change, never one in a user's folder; uv's cache is LocalSystem's, empty at first, so the first start that makes an environment needs the network (P2.11b);
  - **long paths** need `LongPathsEnabled`, 0 on this laptop, which no script sets: it is the owner's (P2.11b);
  - **a narrower account than LocalSystem** must make `network\` itself, and be given the right to restart itself in the service's security descriptor (P2.16, ADR-0033);
  - **a job object** around the server that kills its children would kill the PowerShell that restarts it (ADR-0032): the service has none;
  - **the console kit's graceful stop** (P1.16, P2.00) can be the service's: `service::serve_until` with the kit's own stop, such as its standard input closing, serves until it completes, and ends through `listen`, as the service's tests run it.

## Alternatives considered

- **A `--service` flag in the service's command line:** the one command line would not run in a console, and Windows answers the question at once.
- **NSSM or WinSW, a program that runs another as a service:** another program to install and trust, and a console's stop, not Windows', which a wrapper turns into a kill once its wait is over.
- **`sc.exe create` in the script, rather than `--install`:** the server's own installer is teta-wot's, as plan Q5 says, and checks the configuration it will read.
- **Started with Windows, delayed:** the instrument waits for nothing that starts later, and a delay leaves it unreachable for a while after each start.
- **The failure actions by the `windows-service` crate:** a dependency of `tetera-server`'s own, which its `Cargo.toml` doesn't have; `sc.exe` is Windows' own, run by its full path.
- **The data root restricted by the server, on every start:** a console's user can't, and it would undo each change an administrator made; the installer, run by an administrator, does it once, and the server restricts `network\` alone, which it must (ADR-0033).
- **An MSI built with WiX:** a new kind of tool, for what three scripts do, and its steps hidden from a dry run.
- **The service run from the release's folder,** where the release was unpacked: a folder its user may change, so whoever could change it would choose what LocalSystem runs.
- **`[web] root` in the configuration:** it would bind the configuration to the program's folder; run in its program's folder, the service finds the app beside it wherever it is installed.
- **The dry run by PowerShell's `-WhatIf`:** `icacls`, `sc.exe` and the server take no `-WhatIf`, and a cmdlet's `-WhatIf` says what it would do in its own words, not the command.
