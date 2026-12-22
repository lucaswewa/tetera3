# Tetera3: working rules

Tetera is microscope instrument software: a Rust service on Windows with a Vue app, built after the OpenFlexure Microscope's features. This repository is its third attempt. Read [docs/plan.md](docs/plan.md) for the architecture and the process, and [docs/README.md](docs/README.md) for everything else.

## The owner's rules

- **The owner merges every pull request**, or tells the orchestrator to.
- **Never push to `main`, and never tag.** Never push a branch or open a pull request without the owner's word, or a standing approval for the wave.
- **Stop only processes you started.**
- **Ask before anything outward-facing or hard to undo:** installing a new kind of dependency, deleting data, changing the machine's settings.
- The camera and the stage move only with the owner's word in the session.

## If you are a phase's session

You were started for one phase, on its branch, in a worktree of your own (plan §7.1).

1. **Find your phase** from your branch's name: `p/0.08-hal` is P0.08. If the app named it `claude/…`, rename it first, `git branch -m p/<id>-<name>`, and check that `cargo xtask owners` names your phase.
2. **Read its spec** in `docs/phases/m<N>.md`, and its row in `docs/phases/owners.toml`.
3. **Change only those paths,** plus your notes, `docs/notes/<id>.md`, and `Cargo.lock`. When you need something outside them, write it in your notes for the orchestrator instead of editing it. `gate pr` refuses a branch that strays.
4. **Use only what the spec's Uses row names.** The interfaces of finished phases are in `crates/`; read their rustdoc.
5. **Port, don't rewrite,** where the spec's Ports row names a source (below).
6. **Pass `cargo xtask gate quick`** before each commit, and **`cargo xtask gate pr`** before you finish.
7. **Write your notes** (below), and **commit on your branch. Never push.**
8. **When you finish,** say what you built, what the gates said, and anything the orchestrator must do.

If something in the spec looks wrong, or a decision is the owner's, stop and ask rather than guess. Send the question to the orchestrator and end your turn: a message reaches a session only between its turns. If the phase heads past 7,500 changed lines of code and tests, where plan §6.1 splits one, tell the orchestrator early.

## Gates

| Command | When |
|---|---|
| `cargo xtask gate quick` | Before each commit: formatting, clippy with warnings as errors, layers, the clock rule, the changed crates' tests |
| `cargo xtask gate pr` | Before a pull request: the same, then ownership, the whole workspace's tests, licences and advisories, and the app's checks |
| `cargo xtask layers`, `clock`, `owners` | One check alone |
| `cargo xtask doctor` | What this machine lacks |

Each gate writes `target/gates/<time>-<gate>/summary.md`; paste it into the pull request. Run builds with `CARGO_BUILD_JOBS=4` when other sessions are building, or `2` while `cargo xtask doctor` shows under 4 GB of memory free. Never put off a build to wait for memory (plan §7.4).

## Code

- **Layers** (`xtask/layers.toml`, ADR-0004): a crate depends only on lower layers, and within its layer only along the table's edges. Dev-dependencies are exempt. Only the `tetera-api-*` crates and the server depend on teta-wot.
- **Time comes from a `Clock`** (`tetera-core`). No `Instant::now` or `SystemTime::now` outside `tetera-core`; the gates refuse it.
- **Unsafe code** only in `tetera-compute`, `tetera-tucsen`, `tetera-pylon`, `tetera-vimba`, `tetera-shm` and `tetera-ext-abi`. Those crates set their own `[lints]`, with `unsafe_code = "deny"` and `#[allow(unsafe_code)]` where needed, and every unsafe block has a `// SAFETY:` comment. Every other crate takes `[lints] workspace = true`.
- **Every public item is documented.** Warnings are errors in the gates.
- **Windows:** paths never assume `/`; long paths work; data and configuration default to `C:\ProgramData\Tetera`. Files are LF (`.gitattributes`).
- **Ports:** the service on 5000; manual checks on 5001–5009; Vite on 5080. Tests take a port the system picks.

## Tests

- Wait for a condition, never for a fixed time. Drive time with `ManualClock`.
- Assert no wall-clock duration outside `cargo xtask perf`.
- Break every detector, supervisor and recovery path once on purpose, and see a test catch it.
- Test on the defaults too, not only on inputs chosen to be quick.
- The app: screenshot baselines in both themes, and axe on every route and dialog.
- Unit tests never call git, cargo, the network or a device. Hardware tests run only when their variable is set, such as `TETERA_TUCSEN=1`.

## Dependencies

- A new crate version must be **at least two weeks old**, to the hour, checked against crates.io's release time (`created_at` at `https://crates.io/api/v1/crates/<name>/<version>`), for every crate it adds to `Cargo.lock`. A release dated two weeks ago may still be hours short. Pin an older one with `cargo update -p <name> --precise <version>` if needed.
- Its licence must be in `deny.toml`'s list. Anything else, and any ignored advisory, goes to the owner first.
- **npm packages** follow the same two rules. Resolve them with `npm install --before=<date two weeks ago>`, and check every package in the lock against the registry's `time`. Their licences come in two tiers (ADR-0007): what ships follows `deny.toml`'s list, with 0BSD and MIT-0 read as public domain; the tools may also be MPL-2.0, unmodified, BlueOak-1.0.0 or Python-2.0.
- **A new kind of dependency goes to the owner first.**
- The milestone's dependencies are in the root `Cargo.toml`, put there at its kickoff. A phase that needs another adds it to its own crate's `Cargo.toml` and says so in its notes; the next kickoff moves it.

## Porting

- **Tetera,** `D:\repos\Tetera` at `407aeb6`; **microscope,** `D:\repos\microscope` at its `main`; and **teta-wot,** `D:\repos\teta-wot` at `v0.2.0`, the version the workspace depends on: all MIT and the owner's. Port what the phase needs, bring its tests, adapt it to this plan, and name each file's source in the notes. Rework what assumed WSL: `/dev/shm`, Unix sockets, journald, systemd, `.so`.
- **teta-wot is ported from, not depended on,** outside the `tetera-api-*` crates and the server, as P0.12 ported its lock.
- **The OpenFlexure Microscope is GPL-3.0: never copy, translate or open its code.** Spec-first phases write the behaviour in our own words, in their notes, before any code.

## Notes

`docs/notes/<id>.md`, for example `docs/notes/P0.08.md`:

1. **What was built**, and how to try it.
2. **Ported**, each file with its source.
3. **Deviations** from the spec, and why.
4. **Left**, for later phases or the orchestrator.
5. **The gates' summary.**

Spec-first phases open with **The behaviour**, in our own words.

## Commits and pull requests

- One phase, one branch, `p/<id>-short-name`; the pull request's title is `P1.13: <title>`.
- Commit messages say what changed and why, in plain words.
- Pull requests go through `gh`. Their description: what the phase delivers, how it was tested, the gate's summary, and the notes' path.
- **History is linear.** Before merging, the orchestrator rebases each branch onto `origin/main` and reruns `gate pr`, then merges with `gh pr merge --rebase`: no merge commits. A wave's pull requests go in one at a time.
