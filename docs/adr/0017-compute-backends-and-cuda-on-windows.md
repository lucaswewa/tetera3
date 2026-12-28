# ADR-0017: Compute backends, and CUDA on Windows

- **Status:** Accepted
- **Date:** 2026-12-22
- **Phase:** P1.03
- **Amended:** 2026-12-25, by P0.01, after P1.10's fix for the server's crash at start. The tests compute on the CPU unless `TETERA_CUDA=1` asks for the GPU; and NVIDIA's driver and NVRTC end the process, saying nothing, when memory runs short as they start (Consequences)

## Context

- **Tetera computed on two backends** (its ADR-0009 and ADR-0010):
  - the CPU, with rayon, the reference and the fallback;
  - CUDA, through `cudarc`, its libraries loaded at run time.

  Its kernels were built by `nvcc` into fat binaries when the `cuda` feature was on, with NVRTC as the fallback. Each kernel had a CPU twin, and the GPU's memory was shared out by budgets. It ran under WSL2, loading `libcuda.so.1` and `libnvrtc.so.13`.
- **Tetera3 is Windows only** (ADR-0002):
  - The NVIDIA driver puts CUDA's driver, `nvcuda.dll`, in `System32`.
  - The CUDA toolkit puts NVRTC, `nvrtc64_130_0.dll`, and its built-ins, `nvrtc-builtins64_135.dll` for 13.5, in its `bin\x64`. It adds that folder to the PATH, and names itself in `CUDA_PATH`.
- **The workspace must build without the toolkit** (m1.md, P1.03), and a test that needs the GPU runs only when its variable is set (CLAUDE.md, "Tests").
- **`cudarc` 0.19.10 is in the root** (P1.00), with `dynamic-loading` and CUDA 13.3's bindings:
  - It loads each DLL at its first call into it, by the names it makes: on Windows, `cuda.dll` … `nvcuda.dll` for the driver, and seventeen names for NVRTC, `nvrtc64_130_0.dll` among them.
  - It panics when none loads, or when a function it calls is missing.
  - Its own compile gives PTX alone.
  - A device buffer it frees on a thread without the context current fails the context's next call (Tetera's P1.18c).
- **The laptop:**
  - an RTX 3070 Ti Laptop GPU, compute capability 8.6, with 8 GiB;
  - driver 621.24, which runs CUDA 13.5;
  - toolkit 13.5. Its NVRTC keeps CUDA 13's name, and compiles for `sm_75` to `sm_121`.

  `cudarc` has no 13.5 bindings.
- **A driver refuses PTX from a toolkit newer than itself; a cubin from any CUDA 13 toolkit runs on any CUDA 13 driver** (Tetera's ADR-0010).
- **CUDA's compilers fuse `a × b + c` by default; Rust never does,** and a fused multiply-add can differ from the two rounded apart in the last bit.
- **Nodes run on a GPU through `tetera-node-api`'s `Gpu`, `DeviceBuffer` and `DeviceValue`** (ADR-0009). A backend implements them, and a node's step downcasts to the backend's own types.
- **The server calls `Compute::detect(cache)` once, at start,** with the data root's `cache\kernels` (ADR-0015).

## Decision

### Choosing a backend

1. **`Compute::detect(cache)` chooses once, at start:**
   - the CPU when `TETERA_FORCE_CPU` is `1`, `true`, `yes` or `on`;
   - else CUDA, when the driver loads, runs CUDA 13.0 or later, and has a device of compute capability 7.5 or later. Among several devices it takes the one with the most memory, the lowest number among equals;
   - else the CPU.

   `why()` says which, and why, in words:
   - "the CPU, as no CUDA driver loads: …";
   - "CUDA on the NVIDIA GeForce RTX 3070 Ti Laptop GPU, device 0: compute capability 8.6, 8.0 GiB, a driver of CUDA 13.5, NVRTC 13.5 compiling for sm_86".

   A device chosen that then won't start leaves the CPU, with the reason.
2. **The choice is a function of what a `Probe` reports,** so a test can fake any machine.
3. **CUDA is always built, and found at run time:** there is no `cuda` feature, as Tetera had.

### CUDA's DLLs on Windows

4. **`tetera-compute` loads each DLL itself before `cudarc` touches it,** by `cudarc`'s names, in its order:
   - it checks each for every function Tetera calls;
   - a DLL missing, or not CUDA's, is an error that says so, never a panic;
   - each stays loaded for the process's life, and `cudarc`'s load by name is then given the same DLL.
5. **NVRTC not found by name is looked for in `%CUDA_PATH%\bin\x64`, then `\bin`.**
   - It is loaded there by its path.
   - Its built-ins are loaded from the same folder first: NVRTC loads them by name as it compiles, and Windows would look for them on the PATH, not beside it.
6. **The driver must run CUDA 13.** `cudarc`'s bindings and NVRTC's DLL are CUDA 13's, and every function Tetera calls is in 13.0. The 13.3 bindings run on the laptop's 13.5 driver, with NVRTC 13.5.

### Kernels

7. **A kernel is CUDA C in the crate.** Each module is a `KernelSource`, a `const`:
   - its name;
   - its source;
   - the headers it includes, each by the name it includes it by;
   - its options.
8. **NVRTC compiles a module at its first use on a device, for the device's own architecture:** a cubin for `sm_86` on the laptop. The rules are:
   - a cubin for the device's architecture, if NVRTC knows it;
   - else a cubin for the newest of its major version and an earlier minor;
   - else PTX for the newest architecture before it, which the driver compiles;
   - else nothing, and the CPU.

   NVRTC is called directly, as `cudarc`'s compile gives PTX alone. Its log is the error when a module doesn't compile.
9. **NVRTC is given the architecture, then `--fmad=false`, then the kernel's own options.**
   - A multiply and an add are rounded each, as the source writes them, and as the CPU twin computes them.
   - A kernel that wants them fused writes `fmaf`, and its twin `mul_add`.
   - A kernel's own `--fmad` takes the default's place.
10. **The kernel cache keeps what NVRTC compiled in `cache\kernels`:**
    - **An entry's key** is a SHA-256 of the cache's format, the kernel's name, its source, its headers, its options and the target, each with its length first. NVRTC's version isn't in it, so a cache filled once works without the toolkit.
    - **An entry's file** is `<name>-<target>-<32 hex digits>.cubin` or `.ptx`. It holds `TTRKRNL1`, the kind of its code, the code's SHA-256, then the code.
    - **Reads are checked.** An entry whose header or digest is wrong, or whose code the driver refuses, is removed with a warning, and compiled again.
    - **Writes are whole.** An entry is written to a temporary file of its own, then renamed into place.
    - **A cache that can't be written** is warned of, and each start compiles again.
11. **Without NVRTC, CUDA is still chosen.**
    - Kernels already in the cache for the device's own architecture load.
    - Any other fails, with an error that says so.
    - `why()` says only kernels in the cache run.
12. **A backend keeps each module it loads, keyed by its cache key,** and its clones share them. A module that fails isn't kept, so the next use tries again.

### Device memory, streams and the nodes' GPU

13. **`CudaBuffer<T>` is elements on the device, and `tetera-node-api`'s `DeviceBuffer`,** its device named `cuda:<ordinal>`. Its drop makes the context current first, on whatever thread drops it.
14. **`CudaBackend` is the nodes' `Gpu`,** named `cuda:<ordinal>`:
    - **Upload** copies a raster's samples, padding and all, in one copy. Its pitch is the host's stride, in bytes.
    - **Download** copies from the first row's start to the last row's end, and makes the raster again.
    - **Buffers and values:** `CudaBuffer::into_value` makes a buffer a value, checking its sample type, and `CudaBuffer::of` finds it in one again.
    - **The backend itself:** `CudaBackend::from_gpu` finds it behind a `&dyn Gpu`.
15. **Copies return once they are done,** from pinned memory or not, as Tetera's did. Kernels are queued on a stream; a copy on it, or `synchronize`, waits.
16. **Pinned host memory comes from `PinnedAllocator`,** a frame `Allocator` for `FramePool`. Its buffers are:
    - portable, so any context may copy from them;
    - not write-combined, as the CPU reads frames too;
    - zeroed, and aligned to `BUFFER_ALIGN`.
17. **Streams:** the default stream, and `new_stream` for work that may overlap it. Events time work on the device, with `time_ms`.
18. **VRAM budgets are Tetera's, unchanged.** `CudaBackend::budgets` holds the memory free at start, less 10% for the driver, the display and other programs.

### The twin harness

19. **Every kernel has a CPU twin.** `twin::compare` is Tetera's, and also gives the first value beyond the tolerance as well as the worst:
    - `Tolerance::EXACT` asks for the same bits, any NaN matching any NaN;
    - `Comparison::check` makes a disagreement an error that says where.
20. **`ops::scale_offset` is the sample kernel,** 16-bit samples scaled and offset to floats, fused. On the laptop it agrees with its twin bit for bit, on a full 5,472 × 3,648 frame. Two copies broken on purpose, one with its bound off by one and one reading a sample off by one, are caught by the harness.
21. **A test that needs the GPU takes it from `cuda_or_skip!()`,** which skips without `TETERA_CUDA=1`. Its kernels are cached in `%TEMP%\tetera-compute-tests\kernels`.

## Consequences

- **Gains:**
  - The workspace builds without the toolkit, and a machine without a driver computes on the CPU, saying why.
  - One build runs on any CUDA 13 driver, and on any GPU from compute capability 7.5. Each kernel is compiled once per device, for its own architecture.
  - Later starts load kernels from the cache, without the toolkit.
  - A DLL that is missing, or wrong, is an error, never a crash.
  - Every kernel is proved against its twin on the laptop, and a broken one is caught.
- **Costs:**
  - A kernel's compile errors appear at its first use, not at build time, which is why Tetera's ADR-0010 kept `nvcc`. Each kernel's tests compile it, with `TETERA_CUDA=1`.
  - The first start on a machine compiles each kernel it uses.
  - With neither NVRTC nor the cache, nodes on the GPU fail. M2's installer has to ship NVRTC's two DLLs beside the service, if NVIDIA's licence lets it, or ask for the toolkit.
  - `--fmad=false` makes unfused code slower where the compiler would have fused it. A kernel that needs the speed writes `fmaf`.
  - The tests compute on the CPU unless `TETERA_CUDA=1` asks for the GPU: the server's own (P1.00), the test kit's servers (P1.16), and, since P1.10's fix, the servers the app's end-to-end tests start. Only a run that asks for the GPU, or Checkpoint A's baseline and soak, makes a CUDA context at each start.
- **Security:** the kernel cache is code the service runs on the GPU. The data root's permissions must keep `cache\kernels` writable by the service and administrators alone (M2's installer). Its digests guard against damage, not against someone who can write the folder.
- **To watch:**
  - `cudarc`'s bindings are 13.3's: move to newer ones when `cudarc` has them.
  - CUDA 14 will rename NVRTC's DLL, and need new bindings and a new minimum.
  - PTX targets, for devices newer than NVRTC knows, are refused by a driver older than NVRTC.
  - Budgets are bookkeeping until the engine (P1.08) allocates on its users' behalf.
  - NVIDIA's driver and NVRTC end the process, saying nothing, when memory runs short as they start: the driver under `cuDevicePrimaryCtxRetain`, in `detect`, and NVRTC under `nvrtcCompileProgram`, as it compiles kernels for an empty cache. They did so with driver 621.24 and CUDA 13.5 (P1.10's notes).
  - Tetera can't catch either fault. The service on the instrument meets them only if it starts short of memory, and the Service Control Manager's restart after a failure recovers it (P2.15).

## Alternatives considered

- **`nvcc` at build time, its fat binaries embedded, as Tetera did.** The build would need the toolkit, and with it Visual C++'s compiler on the PATH. Every phase and gate that builds without them would fall back to NVRTC all the same.
- **PTX from NVRTC, as `cudarc`'s compile gives it.** A driver older than the toolkit refuses it, and the driver compiles it again at every start.
- **Cubins for every major architecture, from NVRTC, as `nvcc`'s fat binaries had.** It is more compiling, for devices that aren't there.
- **A `cuda` feature, as Tetera had.** That makes two builds to test, and a server that may lack CUDA.
- **Letting `cudarc` load the DLLs.** It panics on a missing DLL or function.
- **NVRTC's version in the cache's key.** A toolkit update would compile everything again, and without the toolkit nothing would load, though the driver runs any CUDA 13 cubin.
- **NVRTC's default `--fmad=true`.** It is faster, but `a × b + c` would differ from its twin wherever the compiler fused it.
- **The CPU when NVRTC is missing.** The spec asks for CUDA when a driver and a device are there; a warm cache runs every kernel the instrument has used.
