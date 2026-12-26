# ext-hello

An extension of Tetera3, in Rust, as a library that the server loads: the extension `org.tetera.samples.hello`.

- **The node `samples.hello`** multiplies each sample of an image by a gain. It is quick, so it may run in the live view.
- **The workflow `samples_hello`** takes frames along x from where the stage is, a step apart, into a dataset, and goes back. Its settings are `frames` and `step_um`, with their units in its panel.

| File | What it is |
|---|---|
| `manifest.toml` | What the server needs to know of it: its ID, its version, what it provides and the permissions it asks for |
| `Cargo.toml` | The crate, a member of the workspace, built as a DLL |
| `src/lib.rs` | The node and the workflow, exported with `tetera_ext_sdk::export!` |
| `src/tests.rs` | Its tests, which run without the server |

Test it, in the workspace's folder:

```powershell
cargo test -p ext-hello
```

Pack it, there too: the kit builds its library in release, and packs it with its manifest and this README into `dist\org.tetera.samples.hello-0.1.0.tetx`.

```powershell
cargo run -p tetera-kit -- pack extensions\samples\ext-hello
```

Install the package from the app's Settings › Extensions, or with `POST /api/v1/extensions/packages`; the server loads it at its next start. The guide, `docs/extensions/README.md`, says more.
