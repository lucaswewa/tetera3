# ADR-0028: Packages: the `.tetx`, its manifest, and installing one

- **Status:** Accepted
- **Date:** 2026-12-24
- **Phase:** P2.09
- **Amended:** 2026-12-27, by P0.01, after P2.23. The host's reader checks a manifest's range with the API's `version::check_for`, as rule 4 says, where it had matched the range itself. So an alpha's range is refused there too, naming both versions ([ADR-0035](0035-the-extension-api-1-0.md), decisions 2 and 13).

## Context

- **Extensions are written by others** and installed by Tetera's user, uploaded from the app (P2.14, P2.17). A package holds a Rust library, or a Python module and what its environment is made from. Its code is trusted once it is loaded: M2's packages are unsigned. But until then a package is a file from somewhere else, unpacked into the data root by a server that runs as LocalSystem (plan Q5). A malformed or hostile archive must not write outside its folder, fill the disk, or replace another file.
- **Tetera's ADR-0025 decided packages for Linux,** and its `tetera-ext` read, checked, installed and wrote them. This phase ports it (ADR-0003), and reworks what assumed Linux.
- **Windows reads names differently from Linux** (Microsoft's "Naming Files, Paths, and Namespaces"):
  - it keeps some names for devices, such as `CON`, `NUL` and `COM1`, with or without an extension;
  - it keeps `< > : " | ? *`, and `:` names a drive or a file's stream;
  - it drops a trailing dot or space;
  - it ignores case;
  - it reads `\` as a separator, as it does `/`;
  - a name's part is at most 255 characters.
- **Windows' own tools pack ZIPs their own way.** Windows PowerShell 5.1's `Compress-Archive`, the one on the laptop, writes `lib\a.txt`, with a backslash. Windows' `tar -a -c -f` writes `lib/a.txt` and Unix modes, and its files' sizes in data descriptors after their data. Both deflate.
- **Windows can't rename a folder while another process has a file in it open,** as Explorer's "the folder or a file in it is open in another program" says. Antivirus scanning and the search indexer open new files, and a new DLL first of all.
- **A library loaded is never unloaded** (ABI 1, P2.10), and Windows can't delete a DLL while a process has it loaded. So a package's files can change only between starts.
- **The extension API's `Manifest` is frozen** (plan §7.5): who an extension is, what it provides, and what it asks for, read in two steps, its range first. What its code is was left to M2.
- **The entry point is the kickoff's** (ADR-0015): `load(settings, folder, python, registrar)`, after the built-in extensions and before the devices are made. It calls `tetera_ext_abi::load(about, library)` for a library, P2.10's, and `Python::load(about, package, entry)` for a module, a stub until P2.11b.

## Decision

### The package

1. **A package is a ZIP, a `.tetx`,** with `manifest.toml` at its root. It is read through the `zip` crate, its entries stored or deflated, deflate through `flate2` on `zlib-rs`.
2. **Its identity is the SHA-256 of its bytes,** through `tetera-core`'s digest. The same package is the same however it arrives.

### The manifest

3. **`manifest.toml` has three tables:**
   - `[extension]`, the extension API's `Manifest` as it is, its fields as it names them: `id`, `name`, `publisher`, `version`, `license`, `description`, `extension_api`, `[extension.provides]` and `permissions`;
   - `[rust]`, with `library`, the path of the extension's DLL in the package; or
   - `[python]`, with `entry`, the module the worker imports, by its dotted name, and `requires_python`, the versions it runs on, as `pyproject.toml` gives them. `pyproject.toml` and `uv.lock` are at the package's root.

   One of `[rust]` and `[python]`, never both: which one says what the code is. A field or a table this Tetera doesn't know is refused, so a typo is caught.
4. **It is read in two steps, as the API's `Manifest::from_json` reads JSON:** `[extension]`'s `extension_api` first, checked by the API's `version::check`; then everything, every table and field. A manifest written for a newer API is refused by its range, naming both versions, rather than by a field this Tetera doesn't know. Then the API's own `Manifest::check`, with every problem it names.
5. **An extension's ID is a folder's name too,** so its first label can't be a name Windows keeps for a device: `con.example.x` is refused. A library is a `.dll`, in any case.

### The guards

6. **Reading a package writes nothing.** The guards run in this order, and the first that fails refuses the package, naming itself and why:
   - **the ZIP**, read from its first byte, with nothing before it;
   - **the directory**, before any entry's data is read:
     - at most 10,000 entries;
     - no two entries' data overlapping, as a bomb's that reuses its data does;
     - every entry's local header agreeing with the central directory's, and no name given twice;
     - at most 4 GiB unpacked, by what the entries say;
   - **each entry**, still before its data:
     - its name: UTF-8, not empty, and no empty part, `.` part or control character;
     - not leaving the package: no `..` part, no absolute path, no drive;
     - not a name Windows keeps or reads as another: no device's name in any part, no `< > : " | ? *`, no part ending in a dot or a space, and no part longer than 255 characters;
     - not encrypted, and stored or deflated;
     - a file or a folder: no symbolic link, nothing else of a Unix mode's, and no reparse point;
     - an entry that unpacks past 1 MiB unpacks to at most 100 times its packed size;
   - **the names together:** no two that differ by case alone, whether files' or folders'; and no file where another entry needs a folder;
   - **the manifest:** at most 1 MiB, UTF-8, read as above; every file its code needs is in the package, matched as Windows matches names;
   - **the data:** every entry is unpacked, to nowhere, through a limit of one byte past its size, and must give exactly that size, with its checksum right;
   - **the platform:** a Rust library's headers say a PE image, a DLL, for x86-64, PE32+.

   Installing reads a package first, so a hostile package is refused before a byte of it is written. A refusal is `InvalidArgument`, its message naming its guard, and the refusal itself its source, for the `extensions` Thing to give.
7. **A backslash is read as `/`,** as Windows reads it, so that what `Compress-Archive` packs is read. Every guard then runs on the name as read: `..\x` climbs out, and `\\server\x` is absolute. The writer writes `/`.
8. **A name is folded as Windows folds it:** each character in upper case, where that is one character, as `tetera-data-api`'s `same_name` does. Two names the same when folded are the same file or folder on Windows.

### Installed

9. **In the data root's `extensions` folder:**
   - `.incoming\`, where an upload arrives (P2.14), emptied at each start;
   - `<id>\state.json`: the version installed, its package's SHA-256, whether it is enabled, and whether its removal is asked. It is written beside itself and renamed over itself, so it is never read half-written;
   - `<id>\<version>\`: the package, unpacked.
10. **The state is the commit.** A package is unpacked straight into its version's folder, which no state names until the unpacking is done, and then the state is written. No folder is renamed into place, as Windows refuses to rename a folder while any process has a file in it open. A failure part-way removes what it wrote; whatever it couldn't remove, the next start clears.
11. **Each change is done at the next start,** as Tetera's: an install, a new version beside the one installed, a removal, and enabling or disabling one. The same package again changes nothing, but withdraws a removal asked; the same ID and version from another package is refused, versions compared as Windows compares folders' names.
12. **A start, before it loads anything:**
    - carries out the removals asked;
    - clears what a failure or a crash left: a version no state names, a state half-written, a folder with no state;
    - reads each package's manifest again, so that one this Tetera can no longer take is refused before it is loaded, and checks that its code's files are there.

    None of these stops the server. A removal that fails, as a file in use fails on Windows, leaves the package unloaded and its removal asked again at the next start.

### Loading

13. **`load` loads each package the start's plan loads,** in the order of their IDs, after the extensions built into the server: a library through `tetera_ext_abi::load`, a module through `Python::load`, each with its `About` from its manifest; then checked against what its manifest provides, by the library's own check, P2.10's `Library::check` (ADR-0029, rule 9), and the module's once P2.11b gives it; and then installed by the registrar, `Registrar::install`.
14. **What came of each is kept, with why,** and the server starts all the same:
    - **loaded;**
    - **refused**, by an error of kind `InvalidArgument`: its manifest, its loader or the registrar refused it;
    - **failed**, by an error of any other kind, a panic in its loader, or its files missing.

    The extensions loaded are kept for the server's life, as a library is never unloaded and a module's worker lives as long as it.
15. **What waits for the next start** compares the next start's plan with this start's, as it was planned, not with what loading did. A package that failed to load would fail the same way at the next start, so it waits for nothing.

### The writer

16. **The writer** deflates each file and dates it 1980-01-01, with the mode 644, so the same files make the same package, byte for byte, on any machine. It checks each name as the reader does.

## Consequences

- **Gains:**
  - a hostile package is refused before anything is written, by a guard its author is told of;
  - a package for a newer API, or for another platform, is refused when it is installed, not when it is loaded;
  - a package is read as Windows will write it: a name it would refuse, change or confuse is refused first, with why;
  - what Windows' own tools pack is read;
  - a package's identity doesn't depend on its file's name or where it came from;
  - a package that can't be loaded, or can't be removed, never stops the server.
- **Costs:**
  - every entry is unpacked twice: once to check it, once to install it;
  - names that would be fine on Linux are refused, such as `aux.c` or `notes.`;
  - an entry of over 1 MiB that compresses more than 100 times is refused, such as a large file of zeros;
  - `flate2` and `zlib-rs`, in the lock already, are built into the host.
- **To watch:**
  - the guards trust `zip` to read the central directory, and to say "duplicate file names" in the error its header check gives for a name given twice, which the reader matches to name its guard; the tests' hostile packages are written byte by byte, so they don't depend on its writer;
  - `zip` stops an overrun itself, saying so in words the reader matches to name the right guard. The reader's own limit holds whatever `zip` does;
  - an Arm64EC DLL says x86-64 in its headers, and only its loader can tell;
  - Windows may give a file a short name, such as `LONGFI~1.TXT`, which another entry could name. Every file is made new, so such a name fails the install rather than replacing a file.

## Alternatives considered

- **Refusing a backslash, as Tetera did** and as the ZIP format asks: what Windows PowerShell 5.1's `Compress-Archive` packs from a folder with a subfolder would be refused.
- **Unpacking into a temporary folder and renaming it into place, as Tetera did:** atomic on Linux; on Windows the rename fails while a scanner has one of its files open, as it often does a new DLL.
- **A `kind` field beside the code's table, as Tetera's manifest had:** it says again what the table says, and can disagree with it.
- **Taking `tetera-data-api`'s `check_file_name` for entries' names:** it keeps a project's names short and plain, and would refuse `.gitignore` and `__init__.py`.
- **Reading the manifest as JSON through `Manifest::from_json`, after converting its table:** its errors would name lines of the JSON, not of the TOML its author wrote.
- **A failed load waiting for the next start, as Tetera's pending list had it:** the app would offer a restart that changes nothing.
