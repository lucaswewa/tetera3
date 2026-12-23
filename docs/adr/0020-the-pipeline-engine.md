# ADR-0020: The pipeline engine

- **Status:** Accepted
- **Date:** 2026-12-22
- **Phase:** P1.08

## Context

- **Tetera's engine** (its `crates/tetera-pipeline`, 3,091 lines with their tests) checked a recipe, planned it, ran it once or live, and had two glue nodes, crop and statistics. On top of that it fused chains of stock nodes into one kernel, cut images into tiles, and recorded provenance and artifacts. It found the GPU through its `Compute`, behind a `cuda` feature.
- **Here the pieces around it are fixed by others:**
  - the check is the contract's, `tetera_node_api::check` (ADR-0009), and gives the nodes prepared, in order, with every value's type;
  - the nodes are those the extensions registered, in a `NodeRegistry` only a `Registrar` fills (ADR-0013);
  - the GPU is P1.03's `CudaBackend`, the nodes' `Gpu`, its memory shared out by budgets (ADR-0017);
  - the server makes one engine at start, `Engine::new(nodes, compute)`, and keeps it (ADR-0015);
  - time comes from a `Clock` (ADR-0005).
- **Its users:** P1.15's preview sessions, one live recipe for each client, on every frame of the camera; the API's recipes and the app's editor, which check recipes and list nodes; and M2's batch processing.
- **The spec** (m1.md, P1.08) asks for the registry, a check that names each problem with its JSON path, values kept on the GPU between nodes that run there, live runs on the newest input that drop older ones and say so, each node timed, batch runs, and crop and statistics.

## Decision

### The engine and its plans

- **`Engine::new(nodes, compute)`** keeps the registry and the compute backend, its signature as ADR-0015 has it. Its plans run on `compute`'s CUDA device when it chose one. `Engine::with_gpu` puts a stand-in GPU in its place, for tests, or none.
- **`check(recipe, mode)`** gives every problem a recipe has, to run in batches or live on the engine's backends. **`plan(recipe, options)`** checks it and gives a `Plan`, or the same problems. `Options` say:
  - the mode, batch or live: a live recipe takes only nodes that may run live;
  - whether to run on the CPU alone, which refuses a node that runs on a GPU alone;
  - the clock that times the plan's runs;
  - a budget its values on the GPU are granted from, if any.
- **`catalogue()`** lists every node registered: its descriptor, the extension that registered it, and why it can't run here, if it can't.

### Where each node runs

- **A node runs on the GPU when the plan has one and the node runs there;** on the CPU otherwise. A node that runs on either runs on the GPU. The plan says where each runs.

### Where each value is

- **Each value is on the host, on the GPU, or both once it has been copied.** It is copied the first time a node on the other side reads it, and once only: later readers there take that copy. Scalars, tables and encoded images stay on the host.
- **Each value is freed after its last reader.** The recipe's outputs are brought to the host at the end, each once.
- **Held inputs** keep their values from run to run, and are copied up once. **The nodes that held inputs alone feed run once,** unless one is stateful, and keep their outputs, on the GPU if they were made there, until a held input changes.
- **An input on a GPU** is taken as it is if it is on the plan's GPU, and refused if it is elsewhere.

### What is checked as a plan runs

- **A run's inputs:** one for each input not held, of its exact type, and no more.
- **Each node's outputs:** one for each output, of the type planned, and where its contract puts it: a raster from a node on the GPU on that GPU, everything else on the host. A node that breaks this fails the run with an internal error that names it.
- **A node that panics** fails the run, naming itself, and the plan runs again.
- **A node's errors** are given its id and its node, ``node `crop` (tetera.crop): …``.

### Budgets

- **A plan given a budget** (a `Budget` from `CudaBackend::budgets`, ADR-0017) takes a grant from it before each copy to the GPU, and for each raster a node gives on the GPU, after the node made it. A raster that is the buffer of one of its node's inputs shares that input's grant. A grant is let go when its value is freed. A run that won't fit fails as busy.

### Timing

- **Each node is timed by the plan's clock:** the copying of its inputs, and its step. On a CUDA device the engine waits for the device after the copies and after the step, so the times are the work's. A run's report has each node's times, the nodes kept from an earlier run, the time to bring the outputs to the host, the whole run's, and the copies both ways.

### Live runs

- **`Live::start(plan, input, deliver)`** runs a plan planned live on a thread of its own, on each value offered as `input`; every other input must be held. **No more than one input waits:** one offered while another waits takes its place, and the one it replaces is dropped and counted. So the next to run is always the newest.
- **Each run is delivered** with its input's number, the inputs dropped since the run before took its input, and its outputs and report, or its error. A failed run is counted, and the live run goes on.
- **`stop`** cancels the run under way, through its steps' `Context`, and delivers it; an input still waiting is counted as left, unrun; and it gives back the plan. Dropping a live run stops it too.

### Batch runs

- **`run_batch`** runs a plan on each item in turn, its steps' state carried from one to the next. The first that fails stops the batch, its error naming the item. Every run may be cancelled, before each node and by the steps that look.

### The glue nodes

- **`tetera.crop` and `tetera.statistics`, version 1.0.0,** run on the CPU and may run live. The statistics are `pixels`, and `mean`, `std`, `min` and `max`, each a list with a number for each channel.
- **They are registered by `tetera_pipeline::register`,** which the server installs as the extension `tetera.pipeline`, as it installs every first-party crate (ADR-0015). The engine never adds to its registry itself.

## Consequences

- **Gains:**
  - A recipe gives the same result on the CPU and the GPU, and the copies between them are counted, so a test can see a value stay up.
  - A slow viewer or a slow recipe falls one frame behind at most, and says how many it missed.
  - Every node's time is in every run's report, for the preview's stages (P1.15) and the stock nodes' times (P1.14).
  - A node that breaks its contract, or panics, is named, and doesn't take the service down.
- **Costs:**
  - Waiting for the device after each node stops the host from queueing the next node's work while the device runs: within a run, the host and the device take turns.
  - A node that runs on either side runs on the GPU even between nodes on the CPU, at the cost of a copy each way.
  - A raster a node gives on the GPU is granted after the node made it, so a run may pass its budget by that raster before it fails.
  - A step that panicked keeps the state the panic left it in.
- **To watch:**
  - Tetera's fusion, tiles, provenance and artifacts are not ported; later phases bring what they need.
  - Placement by cost, once P1.14's preview recipe has times.
  - P1.14's scope lists crop and statistics too: they are this engine's, and P1.14 needn't register them again.

## Alternatives considered

- **Placing each node to copy least,** a cost model over the graph. There are no times yet to weigh it with; the rule can change without changing the API.
- **Timing a GPU node without waiting for the device.** Its time would be the time to queue its work, and the next node's would carry it.
- **CUDA events around each node,** as `CudaBackend::time_ms` does. They time the device alone, need a path of their own for CUDA, and leave the host's time out.
- **A queue of inputs in place of one waiting.** Each input queued adds a frame of lag; the preview wants the newest.
- **A pool of threads for live runs.** There is one live run for each viewer, a few at most.
- **A clock in the engine.** `Engine::new`'s signature is the assembly's; the clock comes with each plan's options instead, so a test drives its own.
- **The engine adding the glue nodes to its own registry.** Only a `Registrar` fills one (ADR-0013); the glue registers as any extension does, and appears in the catalogue with who registered it.
