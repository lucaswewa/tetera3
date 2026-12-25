# ADR-0029: The Rust ABI

- **Status:** Accepted
- **Date:** 2026-12-24
- **Amended:** 2026-12-25, by P2.10b. ABI 1 carries every value the pipeline has on the host, frames and images among them (rule 1). The host lends each input where it holds it, makes each output at the sizes the library asks, and the library gives each back once, through the host's new `release`; a step that writes past an output, or keeps what it is lent, is caught (rule 2). Loading takes ports of any of these values (rule 8).
- **Phase:** P2.10 (P2.10b adds frames and images; P2.12 workflows, panels and card types; P2.25 devices)

## Context

- **A Rust extension runs in the server's process,** as a DLL its package holds (ADR-0013, ADR-0015). Rust has no stable ABI: crates built by two compilers, or by one with other flags, can't share Rust types safely. Only a C ABI is stable.
- **An extension is written once,** against `tetera-ext-api` alone: its `register`, as P1.29's samples have it, runs in the server or behind a DLL unchanged.
- **A panic must not cross the boundary:** unwinding out of an `extern "C"` function aborts the process, and the server with it.
- **Unsafe code is allowed in six crates alone,** `tetera-ext-abi` among them. An extension's crate takes the workspace's lints, which forbid it, and exporting a symbol, `#[unsafe(no_mangle)]`, is unsafe code. The lint isn't raised in the expansion of a macro from another crate.
- **A native library can't be unloaded safely:** its code may still run on a thread, or hold state the process relies on.
- **Windows looks for a library's own DLLs** in the application's folder, the system's, the current folder and the `PATH`, unless the loader says otherwise: a DLL planted beside the server, or on the `PATH`, would be loaded into it.
- **The ABI grows over Milestone 2:** frames and images (P2.10b), workflows, panels and card types (P2.12), devices (P2.25). It freezes with the extension API's 1.0 (P2.23).
- **Tetera's ADR-0026** decided its ABI 1 for the same reasons. This ABI is ported from it.

## Decision

1. **The boundary is C, ABI 1,** in `tetera-ext-abi`'s `abi` module, `#[repr(C)]`:
   - **one symbol,** `tetera_extension`, which gives the extension's table;
   - **the extension's table:** its header, then `describe`, `prepare`, `run` and `release`;
   - **the host's table,** lent to every call with the call's context: its header, then `describe`, `output`, `fail`, `log` and, from P2.10b, `release`;
   - **a header:** the table's ABI version, a `u32`, then its size in bytes;
   - **values,** in one layout for every kind, Tetera's: a kind, the fields of an image, a scalar, and a text. ABI 1 carries every value the pipeline has on the host (P2.10b):
     - raw mosaics, of 16-bit sites (kind 1) and of 8-bit sites (7), with their tile and significant bits;
     - images of `u8`, `u16` and `f32` samples (2 to 4), of 1, 3 or 4 channels;
     - masks (8), of one channel of `u8`;
     - scalars (5), and tables as JSON text (6);
     - JPEG images (9), as their bytes.

     Kinds 1 to 4 are numbered as Tetera's were, 5 and 6 are P2.10's, and 7 to 9 P2.10b's; the tiles, RGGB, BGGR, GRBG and GBRG, are 0 to 3, as Tetera's were. A value on a GPU isn't carried;
   - **statuses:** OK, FAILED, PANICKED;
   - **numbers, not enums:** kinds, statuses and levels are plain numbers, so that one a side doesn't know is refused, never read as a variant that isn't there.
2. **The host owns every buffer.** Text is borrowed both ways, for the call. Nothing is freed across the boundary, and nothing the library allocates crosses it.
   - **Inputs** are lent for a call, read only, each by its address and layout, where the host holds it: a frame isn't copied to be lent. The glue reads one through views checked against its layout, which can't read past it, and refuses one it can't, saying why.
   - **Outputs** are made by the host through `output`, by index: each once, at most 64 to a run, with no gap before the last. A scalar or a table is taken as the library gives it. Any other value the library asks for at its sizes, and the host makes a buffer of them, zeroed, its rows packed, of at most `MAX_OUTPUT`, 4 GiB. The glue fills it through a view that can't write past it, and the buffer is the output, with no copy. A JPEG image's bytes are the exception: the node API holds them in a buffer of its own, so they are copied once, on the host.
   - **A guard** follows each buffer the host makes: a row's bytes, at least 64 and at most 64 KiB, of a pattern the host checks once the call returns. A step that wrote into it wrote past its output, and fails its call.
   - **Loans:** each input lent and each output made with a buffer is a loan, which the library gives back once, through `release`, before the call returns. Two inputs of one buffer are two loans. One given back twice, or a value the host didn't lend, fails the call. One kept past its call fails it too, and the host keeps that buffer for good, as the library may still read or write it.
   - **A step that breaks a buffer's rules runs no more:** one that kept a loan, or wrote past an output, is refused from then on, saying which call it broke them in.
   - **A step keeps a copy, never the value.** The glue gives a step a copy of each input, as the node API's own values, and, once it has run, checks that it keeps none: one that does fails its call. A step built into the server may keep what it is given. A library's is lent it for its call alone, so that a later ABI 1 can lend it the host's samples without a copy, and nothing a step keeps then points into the host's memory after its call.
   - **A step** is the library's, behind a handle the host holds. `prepare` makes it from the node's ID, its version and its parameters. It runs on one thread at a time, and is released once, when the host drops it. A step given with a failure is released at once.
3. **Versions:** the host reads a table's version before anything else of it, and loads its own alone. In ABI 1 it reads the size next:
   - a table shorter than this Tetera's was built against an older ABI 1, and is refused, to be built again;
   - a longer one is a later ABI 1's, whose further functions this Tetera doesn't call.

   ABI 1 grows at its tables' ends alone, until the API's 1.0 freezes it: any other change is ABI 2. The glue checks the host's table the same way, and calls nothing of a host it can't trust. Tests pin every size, alignment, offset, number and function.

   P2.10b's `release` made the host's table 48 bytes, so this glue refuses a host's table of P2.10's 40. A library built with P2.10's glue still loads: its nodes' ports are scalars and tables, which lend no buffer, so it needs no `release`.
4. **Failures cross as JSON:** `{"kind", "message", "context", "at"}`. That is the error's kind, its words, its context outermost first, and the pointer to the parameter at fault. So a library's node's error keeps its kind, and is placed in a recipe as a stock node's is. A text that isn't that JSON is an internal failure, in its words.
5. **Panics are caught on both sides of every call.**
   - The glue wraps each of the library's functions, and tells the host the panic's message through `fail`, answering PANICKED.
   - The host wraps each of its own.
   - A step that panics as it drops is logged as a warning.
   - A library built with `panic = "abort"`, in which nothing can be caught, is refused as it describes itself.
6. **A call is OK only if it answered OK and the host refused nothing in it,** as an output made twice, or a loan given back twice, and it broke no buffer's rules. Otherwise it is failed with the host's reasons.
7. **The host's functions are called during the call they are lent to,** on the thread the host called on, one at a time. Their context is the host's, for that call alone.
8. **Loading,** `tetera_ext_abi::load(about, library)`, takes the library at its full path, and checks it in order:
   1. **the library,** loaded with Windows' search for its own DLLs kept to its folder and the system's (`LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32`), through `libloading`;
   2. **its symbol;**
   3. **its version and size;**
   4. **its description,** asked for through the host's table:
      - it is its manifest's extension, at its manifest's version, built against an extension API this Tetera offers;
      - it registers nodes alone;
      - each node's descriptor passes the pipeline's check, with ports of values ABI 1 carries, run on the CPU. A node for either backend runs on the CPU; one for a GPU alone is refused. A port of a type the node API adds later, which ABI 1 has no kind for, is refused, naming it.

   A refusal names the extension and the library, and says why. **Libraries are never unloaded,** not even one refused.
9. **What a library registers is checked against its manifest,** by `Library::check(&provides)`, which P2.09's host calls between `load` and the registrar's `install`. Any other kind of extension that a package's manifest describes is checked the same way, and says so in the same words: P2.11b's Python modules too.
   - **What it compares:** for each of the manifest's lists, in its order (`devices`, `nodes`, `workflows`, `panels`, `card_types`), the set of IDs the extension registers of that kind with the set the list names. Two sets are equal whatever their order, a node registered at two versions is one ID, and an ID the list names twice is one. Every set must be equal: a thing registered that the manifest doesn't name, and a thing the manifest names that isn't registered, are each refused. A library registers nodes alone, so its other sets are empty.
   - **How it says what differs:** one `InvalidArgument` for all of it, ``extension `<id>`'s library `<path>` doesn't register what its manifest provides: `` followed by a clause for each kind that differs, in the lists' order, joined by `; `: ``it registers <kind> <registered>, and its manifest provides <provided>``. `<kind>` is `devices`, `nodes`, `workflows`, `panels` or `card types`; each list is its IDs, each once, sorted and quoted, as `["numbers.add", "numbers.sum"]`, or `[]`. P2.11b's names its module where this names the library.
10. **The glue:** `tetera_ext_sdk::export!(about, register)`, or `export!(extension)`, expands into the symbol and its table. They come from macros in `tetera-ext-abi`, which the SDK re-exports, so the extension's crate has no unsafe code of its own.
   - **What the macros expand into** is the symbol's attribute, `#[unsafe(no_mangle)]`, a static table, and calls into `tetera-ext-abi`'s own functions: never an unsafe block. The lints don't look inside the expansion of another crate's macro, and no lint sees a comment in a macro's body, so an unsafe block there would escape `unsafe_code` and the rule that each has its `// SAFETY:` comment. Every unsafe block is in `tetera-ext-abi`'s functions, where both apply. A test reads the macros' source, and fails on any `unsafe` but the attribute.
   - The extension is made once, the first time the host asks.
   - It is installed in a registrar of the library's own the first time it describes itself, so its `register` runs as it does in the server.
   - The registrar's nodes prepare the steps, for the library's life.
11. **Its nodes are proxies** in the host's registry, `tetera_node_api::Node`, beside the stock nodes. Their descriptors and parameters' schemas are the library's. The pipeline checks their outputs' number and types as it checks any node's.

## Consequences

- **Gains:**
  - an extension's code is the same in the server and in a DLL;
  - its crate has no unsafe code;
  - a panic, a library of another ABI, a missing symbol, a description that isn't its manifest's, and nodes its manifest doesn't name are each refused with why, and the server goes on;
  - frames are lent where the host holds them, and a step's outputs are the host's own buffers, which the pipeline takes as they are (P2.10b);
  - a library's step that reads or writes past a buffer through the glue can't, and one that writes past an output another way, keeps what it is lent, or gives back what it wasn't, is caught.
- **Costs:**
  - a step's frames are copied twice in the library (P2.10b): each input into the node API's own value, as its values own their samples, and each output from the step's value into the host's buffer. P2.23 may lend samples without a copy, or give a step the host's buffers to make its outputs in, before it freezes the API;
  - a table crosses as JSON text, copied once each way;
  - a library loaded once stays loaded until the server restarts;
  - extension authors must keep `panic = "unwind"`, Rust's default.
- **To watch:**
  - **The lint:** `export!` building under `forbid(unsafe_code)` rests on rustc's leaving the expansion of another crate's macro alone. The SDK's test builds `export!` under the workspace's lints, so a change shows at once. The same blindness is why rule 10 keeps every unsafe block out of the macros: a phase that adds to them (P2.10b, P2.12, P2.25) adds functions to `tetera-ext-abi`, not unsafe code to an expansion.
  - **Threads:** an extension that calls the host's functions from a thread of its own breaks rule 7. The glue's API gives it no way to.
  - **Initialisers:** a library's initialisers run when it loads, before any check but its package's. Extensions are trusted code, their packages checked first (P2.09).
  - **The rule that a step keeps a copy** is the glue's, checked in the library: a library built without this glue keeps the host's rules through the loans alone.
  - **The guard** catches a write past an output that lands in it, not one that reaches further. The glue's views make neither possible; the guard is for code that doesn't use them.

## Alternatives considered

- **A Rust ABI,** through `abi_stable`, or by building extensions with Tetera's compiler: a new kind of dependency, or one compiler for every author.
- **WebAssembly:** safe and portable, but frames would be copied into its memory, and CUDA isn't there.
- **Extensions free their own outputs:** two allocators, and a free across the boundary for every frame. The host owning everything is simpler, and is how the pipeline's own buffers work.
- **A step given the host's samples without a copy** (P2.10b): the node API's values own their samples, so a library's step can't be given one that borrows the host's memory without changing the API, which P2.23 freezes. A copy each way until then keeps the API as it is, and the rule that a step keeps a copy, never the value, keeps the change open.
- **The loans counted by the glue alone:** a library not built with it would go unchecked. The host counts them, and the glue gives back each loan as soon as it is done with it.
- **Unloading a library on removal:** not safe, as above.
- **`windows-sys` for loading:** `libloading` is in the workspace already, and its Windows API takes the search's flags.
- **The SDK on the unsafe list:** the list stays at six crates; the macros live in `tetera-ext-abi`.
- **A description of names alone,** as Tetera's was, the host asking each node for its descriptor in turn: more calls, for the same JSON the pipeline checks.
