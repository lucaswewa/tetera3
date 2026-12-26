# ADR-0023: The preview path

- **Status:** Accepted
- **Date:** 2026-12-22
- **Phase:** P1.15
- **Amended:** 2026-12-26, by P0.01, after P2.24. A session tells the recipe's maker of each frame that fails with its recipe, `PreviewRecipe::failed`, in decision 11; and the `preview` Thing sets the maker, in decision 10 ([ADR-0034](0034-a-node-in-the-live-view.md), decisions 4 and 9)

## Context

- **Tetera's acquisition** (its `crates/tetera-acquire`) had a frame bus with lossless and latest-wins subscribers; a preview session for each client, running a recipe made for the session's size; and a binary protocol for the previews, with an acknowledgement window and a controller for slow links. Its lossless queue was bounded: a full queue held the publisher until it had room.
- **The camera's sink must never block** (ADR-0008): the HAL calls it on the camera's own thread, and `stop` promises no frame reaches it once it returns.
- **Frames are buffers of the camera's pool** (ADR-0006). A frame held is a buffer the camera can't fill: a camera out of buffers drops the frame, and says so, in a `Dropped` event and in the next frame's `dropped_before`.
- **Workflows take the preview's frames as a `FrameSource`** (ADR-0014): the newest frame whose exposure began at or after a time, waiting for one if there is none yet. Every wait has a timeout on the clock and a cancel (ADR-0005, ADR-0008), and `contract::all` checks them.
- **The preview's recipe is P1.14's default,** in `tetera-nodes-stock`, at layer 3. `tetera-acquire` is at layer 2 (ADR-0004), so it can't name P1.14's nodes. The server assembles both (ADR-0015).
- **A live recipe runs on the GPU within a VRAM budget,** reserved from `CudaBackend::budgets()` and given to its plans through `Options::within` (ADR-0017, ADR-0020). The laptop's GPU has 8 GiB.
- **A preview's size in its viewport, and how far its mosaic bins first,** are `tetera-imaging`'s `fit` and `bin_factor` (P1.04).
- **OpenFlexure keeps captures in memory until they are saved,** with `capture_to_memory` and `save_from_memory`. microscope's capture buffer did the same, in our own words.

## Decision

### The frame bus

1. **The camera streams into the `FrameBus`, which is its sink.** Publishing never blocks:
   - under the bus's lock, it counts the frame, keeps it as the newest, and takes the list of subscribers;
   - outside the lock, it offers the frame to each subscriber, which takes it at once.

   A frame is shared, never copied.
2. **A lossless subscriber queues every frame, in order, with no bound.** A reader slower than the stream holds the camera's buffers, so the camera drops the frames it can't fill, and says so. The queue loses none it was given. Its bound is the camera's pool.
3. **A latest-wins subscriber is a mailbox of one frame.** A new frame replaces one not yet taken, and the replacement is counted. A preview session is one.
4. **The bus keeps the newest frame until the stream is turned off.** `first_after(t)` gives:
   - the newest frame, at once, if its exposure began at or after `t`;
   - else the first frame to come whose exposure began at or after `t`. A one-shot subscriber waits for it, added under the lock publishing takes, so no frame comes between the look and the wait.

   The bus is the instrument's `FrameSource`: its `latest` is `first_after`. While the stream is off, a wait ends at its timeout.
5. **Every wait is on the bus's clock, with a timeout and a cancel.** Each subscriber has its own wake token, replaced at each frame. A caller's cancel ends that caller's wait alone, and never wakes another.
6. **The bus holds its subscribers weakly.** A subscriber dropped is unsubscribed, and lets its frames go.

### Preview sessions

7. **Each client has a session, on its own thread, on a latest-wins subscriber.** At most at its rate, a session waits until a period has passed since its last frame, then takes the newest frame there. The frames that came meanwhile give way to it, and the last is never lost.
8. **A session copies the region it shows out of the frame, row by row, before it converts it.** The region is the client's ROI within the frame, or the whole frame. The camera's buffer goes back after a plain copy. The region of a mosaic keeps its pattern as the region starts: `FrameLayout::cropped`.
9. **A session's shape is what its recipe is planned for:**
   - the frames' format;
   - the region's size;
   - the preview's size, `fit(region, viewport, link's scale)`;
   - how far its mosaic bins first, `bin_factor(region, size)`;
   - the JPEG's quality, the client's, capped by the link's.
10. **The server gives the recipe as a maker:** `PreviewRecipe::recipe(&Shape) -> Result<Recipe>`, through `Acquisition::set_preview_recipe`. It sets P1.14's default. Since P2.24, the `preview` Thing sets its own maker in place of the server's, at its start and whenever the live view's node changes (ADR-0034). Any `Fn(&Shape) -> Result<Recipe>` is one. The recipe:
    - takes one input, of any name: the region, a raw mosaic for a Bayer format, and an image for the others;
    - gives one JPEG, `{"kind": "encoded", "format": "jpeg"}`, the preview. Any other output goes with the preview, as `others`;
    - runs live: it is planned in `Mode::Live`, so only live nodes are taken.

    A recipe that breaks this contract fails each frame, saying how.
11. **A session plans its recipe once for each shape and each recipe the server sets.** It plans again when either changes, dropping the old plan first so its memory is free for the new one. A shape whose recipe won't plan isn't tried again until the shape or the recipe changes. Each frame fails with the same error until then, and the failures are counted. Since P2.24, a frame that fails with its recipe, as the recipe is made, planned or run, is also told to the maker whose recipe it was: `PreviewRecipe::failed`, which does nothing unless the maker overrides it. The session calls it on its own thread once it has counted the failure, with none of its locks held, so that the maker may set another recipe there. It doesn't call it once the session is stopping (ADR-0034, decisions 9 and 10).
12. **A session runs its plan on its own thread, not through the pipeline's `Live`.** It converts only the frames it shows. It owns its plan, so it can plan again. It hands each preview to its client's `deliver` on that thread, so a client slow to take previews holds up its own session alone.
13. **Each stage is timed on the clock:**
    - the region's copy;
    - the plan, when the shape changed;
    - the recipe's run;
    - all of it.

    Each node is timed too, in the run's report. A session's stats give its previews, its frames replaced, its failures and its plans. They give its rate and each stage's mean over the last second, and whether its plan runs on the GPU.
14. **On a CUDA device, each session reserves `SESSION_VRAM`, 512 MiB, as `preview session <n>`,** and its plans keep within it. With too little left to reserve, a session makes its previews on the CPU. The reservation ends with the session.
15. **A slow link is a hook on a session, `Link`:** a cap on the quality, and a scale on the viewport. P1.23's stream sets it from the link controller's step (decision 19). A preview says whether it was lowered.

### The protocol

16. **Each preview goes as one binary message: a 96-byte header, then the JPEG.** Every number in it is little-endian:

    | Bytes | Field |
    |---|---|
    | 0–3 | `TPV1` |
    | 4–5 | the header's length |
    | 6–7 | the format: 1, a JPEG |
    | 8–15 | the frame's sequence number |
    | 16–23, 24–31 | its exposure's start and end, ns on the monotonic clock |
    | 32–39 | its exposure's end, µs since the Unix epoch |
    | 40–47 | when it was sent, µs since the Unix epoch |
    | 48–51, 52–55 | the preview's width and height |
    | 56 | its quality |
    | 57 | 1 if the link lowered it |
    | 58–59 | zero |
    | 60–63 | the JPEG's length |
    | 64–67 | the latency of the last frame acknowledged, µs from its exposure's end to its acknowledgement, on the server's clock; `u32::MAX` when none has been |
    | 68–71 | zero |
    | 72–95 | what it shows: the frame's width and height, then the region's x, y, width and height |

    A reader skips a header longer than it knows. A header of 64 bytes has no latency, and one of 72 doesn't say what the frame shows.
17. **A client sends its whole state in each message, as JSON:** its viewport's width and height, its ROI, its quality, its most frames a second, and the last frame it painted. Each field left out takes the defaults. A state no session can take, or a field the server doesn't know, is refused at once.
18. **At most two frames are sent and not yet acknowledged.** An acknowledgement of a frame acknowledges every frame before it, and gives the round trip.
19. **The link controller steps a preview down, and back up:**
    - **its steps:** the quality uncapped at the full viewport, then capped at 60, then at 40, then at 40 with the viewport scaled by 0.75, then by 0.5;
    - **down** a step after at least a second at its step, when the window held back more than half the previews of the last second;
    - **up** a step after at least two seconds, when it held back less than a tenth over two seconds.

    The protocol's types have no network: P1.23 sends them.

### The capture buffer

20. **`capture_to_memory` and `save_from_memory` are OpenFlexure's, as microscope ported them:**
    - each capture gets the next id, counting from 1;
    - a capture is added with a `buffer_max`, at least 1, and the oldest go to make room;
    - a capture is taken by its id. The latest, taken without an id, takes those before it too, so older captures can't be saved out of order by mistake.

    A capture is the first frame the stream exposes from the moment it is asked for, or a snap while the stream is off. It is a copy, so it holds none of the camera's buffers, however long it is kept.
21. **A save runs outside the buffer's lock, and takes the capture out only once it succeeds.** A save that fails loses nothing.

### The stream

22. **The acquisition owns the camera's stream.**
    - It starts the stream when it starts. A stream that won't start doesn't stop the instrument starting: `stream_error` says why, and `start_stream` tries again.
    - It turns the stream off and on.
    - Turned off, the bus forgets its newest frame, so a wait for a frame waits for the next stream's.
    - Dropped, the acquisition turns the stream off.

## Consequences

- **Gains:**
  - The camera's thread is never held up: no reader, slow or stuck, makes it wait. A reader that keeps frames makes the camera drop frames, and say so, rather than lose them unseen.
  - Clients at different sizes and rates share one stream. Each gets the newest frame at its own rate, and a client that stops reading holds up no other. The tests show it on a manual clock, with exact counts.
  - The preview's recipe is the server's to choose and to change, from any crate, and a session plans it only when its shape changes.
  - Workflows' frames pass the contract suite, on the system's clock.
  - Captures in memory don't hold the camera's buffers.
- **Costs:**
  - A lossless queue's memory is bounded only by the camera's pool. A camera with a large pool lets a slow lossless reader hold all of it.
  - A thread for each session: cheap for a few clients, not for hundreds.
  - 512 MiB a session: the laptop's 8 GiB, less what the display and the driver keep, holds about a dozen sessions on the GPU, fewer as other users reserve theirs, before the next falls back to the CPU.
  - When more than one frame exposed since a time has come already, `first_after` gives the newest of them, not the first: the bus keeps the newest alone.
  - A failed stream isn't watched for: `is_streaming` says it has stopped, but the bus keeps its newest frame until the stream is turned off.
- **To watch:**
  - P1.14's default recipe has to keep decision 10's contract: one input of the region's type, and one JPEG.
  - `SESSION_VRAM` is a guess until P1.14's recipe runs on the simulated camera's full frame on the laptop's GPU; measure it then.
  - P1.23 sends the protocol over WebSockets, and sets each session's link.

## Alternatives considered

- **Previews through the pipeline's `Live`.** It converts every frame offered to it, and owns its plan, so a session couldn't plan again for a new shape without starting over. Its frames come on the publisher's thread.
- **A bounded lossless queue that holds the publisher, as Tetera's did.** That breaks the HAL's rule that a sink never blocks, and a stuck reader would stop every other.
- **A bounded lossless queue that drops frames.** It loses frames that no one hears of. When the camera drops them, it says so.
- **`tetera-acquire` naming P1.14's recipe itself.** The layers forbid it, and the recipe would then be fixed in this crate.
- **One VRAM budget for every session.** One session's frames could take all of it, and starve the rest.
