# ADR-0006: The frame model and its pool

- **Status:** Proposed
- **Date:** 2026-12-21
- **Phase:** P0.02

## Context

Four cameras and the simulator give frames to the live view, captures, the pipeline and datasets. A full MIChrome 20 frame is 40 MB, and the camera gives 14.5 a second, so frames can't be copied between stages or allocated while streaming. The GenICam cameras pad their rows to their own alignment, and cameras can have Bayer mosaics, packed grey, or RGB. Tetera's frame model held up through five milestones. Every HAL implementation, node and store builds on this one, so it is hard to change later.

## Decision

- **Pixel formats:**
  - Bayer in all four patterns (RGGB, GRBG, GBRG, BGGR), at 8 bits or in 16-bit words with their significant bits;
  - mono 8, and mono in 16-bit words with their significant bits (a GenICam camera's Mono12);
  - RGB 8 and 16, and RGBA 8;
  - planes of `f32`, for processing.

  A crop at an odd column or row shifts the Bayer pattern, and `PixelFormat::cropped` follows it. Words are little-endian.
- **Layouts:** a format, a width and height, and a **stride**, the bytes from one row's start to the next. `FrameLayout::new` pads each row to 64 bytes. `FrameLayout::with_stride` takes a device's own stride, at least a row's pixels. Views give rows without their padding.
- **Metadata** (`FrameMeta`):
  - its sequence number and the device that made it, an `Id<Device>`, or none for a frame made by processing;
  - when the exposure started, on both clocks (a `Timestamp`), and when it ended;
  - the exposure set, the line time of a rolling shutter, the gain, the region read out and the binning;
  - the frames lost just before it.

  What the instrument was doing around the frame (the stage, the objective, the light) is the dataset's record, P0.10's, not the frame's.
- **The pool:**
  - A `FramePool` holds a fixed number of buffers of one layout, all allocated when it is made, page-aligned, from an `Allocator`: host memory now, pinned memory for CUDA later.
  - `take()` lends one as a `FrameMut`, which one owner fills and then freezes into a `Frame`.
  - A `Frame` is read-only and shared by reference count, between threads too. When its last clone drops, its buffer goes back to the pool, and so does an unfrozen `FrameMut`'s.
- **Running out is an event, not a wait or a panic.** `take()` never blocks: with every buffer lent, it returns `Exhausted`, which converts into a `Busy` error. The first such take sends `PoolEvent::Exhausted` to the pool's subscribers, and the next take that succeeds sends `PoolEvent::Recovered { missed }`. A camera that can't get a buffer drops that frame, counts it in the next frame's `dropped_before`, and reports it; it never stalls its stream. Tetera's pool waited up to a timeout instead, which put the host's time into the pool.
- **Views** (`PixelView`) read planes, rows, 8- and 16-bit samples and Bayer sites, byte by byte, with no unsafe code. Only a `FrameMut` writes.

## Consequences

- A running camera allocates nothing, and a slow consumer shows up as dropped frames, counted and reported, rather than a stalled camera.
- A consumer that keeps frames holds buffers: a pool's size bounds how many frames can be in flight at once, and the HAL's drivers size their pools for it.
- A device whose stride differs from 64-byte alignment either fills a `with_stride` layout directly or copies row by row into the pool's.
- Formats outside the list, such as packed 10- or 12-bit, or YUV, are unpacked by their driver into one of these.
