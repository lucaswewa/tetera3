# ADR-0018: JPEG encoding

- **Status:** Accepted
- **Date:** 2026-12-22
- **Phase:** P1.05

## Context

The live image reaches the app as MJPEG, a JPEG for each view: P1.23's `mjpeg_stream`, made by P1.14's JPEG node. Each capture keeps a preview JPEG of its full frame (P1.24), which the Gallery serves (P1.19). The stream's view is 1920 × 1280, and the MIChrome 20's full frame is 5,472 × 3,648.

Tetera encoded both with libjpeg-turbo, through the `turbojpeg` crate. It measured 4.76 ms for a 1920 × 1280 view at quality 80 in 4:2:0, where the pure-Rust `jpeg-encoder` took 13.5 ms, against a budget of 10 ms a view. Plan Q3 chose libjpeg-turbo again, built from source with its SIMD code, which needs CMake and NASM. It allowed libjpeg-turbo's IJG licence for `turbojpeg-sys` alone, and left nvJPEG until the preview falls short.

A frame's rows are padded to 64 bytes (ADR-0006), and a node's `Image` has a stride too (ADR-0009), so whatever encodes reads rows a stride apart. The pipeline runs nodes on a pool's threads, and streams and workflows encode on threads of their own.

## Decision

### libjpeg-turbo, built from source

- **libjpeg-turbo 3.1.0,** which `turbojpeg-sys` 1.2.0 vendors, through the safe `turbojpeg` 1.5.1. The root's dependency builds it with CMake (`cmake`) and requires its SIMD code (`require-simd`): without NASM, the build fails, rather than giving a library several times slower. It is linked statically, so the service ships no DLL for it.
- **CMake is Visual Studio's,** which isn't on the path: the `cmake` crate finds it through `CMAKE`. NASM is on the path. `cargo xtask doctor` says what to set. A target directory's first build of libjpeg-turbo, in each profile, takes under a minute. sccache doesn't keep it, as CMake's Visual Studio generator runs the compiler itself, but Cargo does, after that.
- **The C run-time DLL.** libjpeg-turbo links the static C run-time (`/MT`) unless `WITH_CRT_DLL` is on, and `turbojpeg-sys` leaves it off, while Rust links the DLL (`/MD`). With both, the linker warns (LNK4098), and rustc passes the warning on, as its `linker_messages` lint, in every crate that links libjpeg-turbo.
  - `crates/tetera-jpeg/libjpeg-turbo.cmake` is a CMake toolchain file that turns `WITH_CRT_DLL` on. Named in `.cargo/config.toml`'s `[env]`, as the `cmake` crate's `CMAKE_TOOLCHAIN_FILE_x86_64-pc-windows-msvc`, it removes the warning. With the Visual Studio generator, naming a toolchain file changes nothing else the `cmake` crate does.
  - Until it is named, the warning is harmless: the test binary's link map takes every C run-time symbol from the DLL, and nothing from the static run-time.

### The crate

- **`Pixels`,** the image: borrowed samples, a width and a height, a stride in bytes, and a `Colour`, RGB or grey, of 8 bits a sample. It is made from a slice (`rgb`, `grey`), or from a frame (`of`), which takes `Rgb8` and `Mono8` and refuses the rest.
  - It is checked when made: 1 to 65,500 pixels each way, libjpeg's limit; a stride that holds a row, and that libjpeg-turbo's `int` holds; and samples that reach the last row's last pixel, the last row's padding optional.
  - So a frame, or a region of one, encodes without a copy, and what libjpeg-turbo would refuse, or `turbojpeg` would panic at, is refused first, saying why.
- **`Options`:** a quality, 1 to 100, and a `Subsampling`, 4:4:4, 4:2:2, 4:2:0 or grey. By default they are quality 80 in 4:2:0, as Tetera's live stream had them. They read from JSON, as `{"quality": 80, "subsampling": "4:2:0"}`, with the defaults for what is left out and unknown members refused. Their JSON Schema is in tetera-core's subset, so P1.14's JPEG node can take them as its parameters.
- **`encode(pixels, options) -> Result<Vec<u8>>`:** a whole JPEG file, baseline JFIF with its own Huffman tables, so each part of an MJPEG stream decodes alone.
  - A grey image is encoded grey, whatever the subsampling: one component, and no colour planes of a constant 128.
  - An RGB image at `Subsampling::Grey` keeps its brightness alone.
  - A quality out of range is `InvalidArgument`; a failure in libjpeg-turbo is `Internal`.
- **`decode(jpeg, most)` and `psnr(a, b)`,** for tests and checks rather than the live path: a JPEG read back, refused before any pixel is decoded if its pixels would take more than `most` bytes; and how close an image came, in decibels.

### One compressor per thread

- **Each thread keeps a compressor,** in a thread-local, made at the thread's first image and reused for every image after it. No compressor is shared, so there is no lock on the path. Whatever encodes, a pool's worker, a stream's thread or a workflow, has one a thread without keeping one itself.
- **A compressor that fails an image is dropped,** and the thread's next image makes another, so nothing an error left behind reaches the next image.
- **A thread that is ending,** once its compressor has been dropped, makes one for that image alone, rather than panicking in a destructor.
- **Each file is a `Vec` of its own.** libjpeg-turbo writes into a buffer it allocates, and `turbojpeg` copies it out. Reusing an output buffer would save that copy, tens of microseconds against milliseconds of encoding. But it leans on how libjpeg-turbo grows a buffer it is given, and P1.14 hands the file on as an `Encoded`, whose `Arc<[u8]>` is a copy of its own anyway.

## Consequences

- **On the laptop** (an i7-12700H, the Balanced power plan, other sessions building), a 1920 × 1280 view encodes in 5.0 ms at the defaults, as 268 KiB, and a full frame in 41 ms, as 2.1 MiB. One thread encodes about 190 views a second, and 20 at once about 1,750. So the stream isn't held up by its JPEGs, and nvJPEG isn't needed yet. P1.05's notes have the whole table.
- **A dev build encodes as fast,** within a few tenths of a millisecond: dependencies are optimised in it, and libjpeg-turbo is built with optimisation in every profile.
- **Every phase that builds tetera-jpeg needs CMake and NASM:** P1.14's, and every phase that builds the server once it links P1.14's nodes.
- **What isn't RGB or grey of 8 bits is converted first:** 16-bit images, Bayer frames and RGBA. P1.14's display transform gives RGB of 8 bits.
- **libjpeg-turbo's licences** are the IJG's, the Modified BSD and zlib's, in `licenses/libjpeg-turbo/`, and they match the texts that `turbojpeg-sys` 1.2.0 builds with, byte for byte. The IJG licence asks for an acknowledgement in the documentation, which `THIRD_PARTY_NOTICES.md` and the crate's docs give.

## Alternatives considered

- **A pure-Rust encoder,** `jpeg-encoder`: no C build, no CMake or NASM, and no IJG licence. But Tetera measured 13.5 ms for a view, over its budget of 10 ms.
- **nvJPEG:** it ships with CUDA, and would encode where a frame already is on the GPU, but it needs FFI of its own and a GPU. Plan Q3 waits until the preview falls short, and 5 ms on one core isn't short.
- **An encoder the caller keeps,** as Tetera's `JpegEncoder` was: every node, stream and workflow would hold one, made before its first image. A compressor per thread serves them all.
- **A pool of compressors behind a lock:** a lock on every image, to share what a thread-local gives each thread alone.
- **Reusing the output buffer:** above.
- **RGBA, its alpha dropped:** libjpeg-turbo can, but whether alpha can be dropped is the caller's to say, and nothing gives RGBA yet. A `Colour` for it is a few lines when something does.
- **Progressive JPEG, arithmetic coding, or optimised Huffman tables:** smaller files for more time, and browsers don't read arithmetic coding. The stream wants baseline, at its speed.
