# ADR-0034: A node in the live view

- **Status:** Accepted
- **Date:** 2026-12-25
- **Phase:** P2.24

## Context

- **The preview's recipe** is P1.14's: a frame's region binned, demosaiced, resized to the preview (`fit`), shown through the display transform (`display`), and encoded (`jpeg`). Grey and RGB frames skip binning and demosaicing, and frames of bytes skip the display transform too. The server sets it on the acquisition with `set_preview_recipe`, as a maker of the recipe for each session's shape (ADR-0023).
- **Each session plans the recipe on its own thread,** live, and plans again when its shape or the recipe set changes. It takes the newest frame each time it is free, the frames that came meanwhile giving way to it. A frame that fails makes no preview: the session counts it, and keeps its error, and tells no one.
- **Extensions register nodes** (ADR-0028 to ADR-0030): Rust nodes through the ABI, and Python nodes, each run in a worker of its own by the Python host, which ends a call past its time limit. The registry is assembled once, at a start, and the engine plans with it.
- **Checkpoint B runs a Python node on the live view,** and P2.17's app offers the node to choose. The choice is to be kept over a restart.
- **Settings are kept by owner** in the settings store (ADR-0019): typed, versioned, and checked as they are written.

Three questions follow: where the node goes in the recipe, how a node that fails leaves the live view, and what a slow one does to the frame rate.

## Decision

### Where the node goes

1. **After the resize, and before the display transform.** The node goes into P1.14's recipe as the step `live`:
   - fed by `fit`'s image, the frame resized to the preview;
   - feeding whatever `fit` fed: `display`, or `jpeg` for frames of bytes.

   So it runs on the small image, at most 1920 × 1280 for the main stream and 320 × 240 for the low-resolution one, on every preview. It sees the camera's own scale, RGB of 16 bits for a mosaic and grey or RGB in the camera's samples otherwise, so a measurement in it sees what the camera gave, not what the display transform made of it. Its image is shown through the display transform, as the frame would have been.
2. **The live view runs a node that takes an image and gives one.** Its latest version must:
   - be allowed to run live;
   - take one input, an image;
   - give one image, which is shown. Anything else it gives is let go.
3. **A choice is checked as it is written,** as the recipe with the node in it would plan: for the camera's format now, at the low-resolution stream's size, on the backend there is. The check covers its parameters, as its schema and its node take them, and its types, as what `fit` gives and what the next step takes. A choice refused is a 422 that names each problem, and changes nothing.
4. **The preview Thing makes the preview's recipe.** It sets its own maker on the acquisition, in place of the server's, at its start and each time the choice changes: P1.14's recipe for the shape, with the node in it if one is chosen. Every session plans again from its next frame.
5. **Every session runs the node:** both MJPEG streams and each WebSocket, each at its own size.

### Kept

6. **The choice is kept in the settings store,** for the owner `preview`, as the setting `live_node`: a node's id and its parameters, or none. None is chosen by the property's reset, to its default: teta-wot takes a body of `null` for no body at all, and refuses it.
7. **At a start, a node kept is taken up if it would be taken as it is written** (decision 3): registered, one the live view can run, and the recipe with it planning, its parameters as its node takes them now. If not, as when its extension has gone or changed since, it is cleared in the store, the log warns, and `live_node_error` says why.

### How a node that fails leaves

8. **Any frame that fails with the node in the recipe takes the node out,** whether it fails as the recipe is made or planned for the frame's shape, or as it runs, on any session. The Thing then:
   - clears the choice, in memory and in the store;
   - sets the recipe without the node, so the live view goes on from the next frame;
   - says why in `live_node_error`, observed, as the node and the error;
   - warns in the log.

   Any failure, and not only one that names the node: without the node, the recipe is P1.14's, which plans and runs for every format the preview shows. So a failure with the node in it is the node's doing, or the live view would fail anyway, and then taking the node out costs nothing.
9. **The acquisition tells the maker** whose recipe a frame failed with: `PreviewRecipe::failed`, a method that does nothing unless a maker overrides it. A session calls it on its own thread with the frame's error, for each frame that fails as the recipe is made, planned or run, once it has counted the failure, and with none of its locks held, so that the maker may set another recipe there. It doesn't call it once the session is stopping, when its run is cancelled.

   Each choice is a maker of its own, of its own generation. A failure of an earlier choice, on a frame begun before the choice changed, never takes a later choice out.
10. **One failure is enough,** and a session's stop is none: the acquisition tells nothing of a run that its session's stop cancelled, as a stream ends, the stream is turned off or the server stops. The server stops the Things first, the preview's sessions with them, and only then the host, with the extensions' workers, so a stop takes no node out of the store. A node isn't retried: one that fails now and then is chosen again, by whoever chose it.

### What a slow node does to the frame rate

11. **A slow node lowers each session's rate to what its runs allow, and stalls nothing else.** A session makes one preview at a time, of the newest frame, and the frames that come while the node runs replace one another in its mailbox: they are counted as given way, never queued. Each preview is of the newest frame there was when it began, so the latency is one run's.

    The camera, the frame bus, the captures and the workflows never wait on the node. `streams` shows each session's rate, the frames that gave way and each stage's time.
12. **A session's stop cancels its run:** the engine looks before each step, and gives the node the cancel in its context. A node that doesn't look holds up `stop_streaming` by at most what is left of one run. A node that never returns is its boundary's to end: the Python host ends its worker past the call's time limit, and the step fails, which takes the node out.
13. **The live view sets no time limit of its own.** It doesn't take a slow node out: any limit would be arbitrary, and a slow node may be what is wanted, such as a heavy filter at two previews a second. Whoever chose it sees the rate and chooses again.

## Consequences

### Gains

- Checkpoint B's Python node, and any extension's node that takes an image and gives one, runs on the live view with no recipe of its own.
- A node that fails can't break the live view: it is taken out and said, and the previews go on.
- The choice survives a restart, and a node gone since is cleared and said.

### Costs

- **The preview Thing, not the server, makes the preview's recipe:** P1.14's with the node in it. The server's own `set_preview_recipe` is now replaced at once; any change to the preview's recipe goes through the Thing.
- **`tetera-acquire` tells a maker of each failed frame:** one more method of `PreviewRecipe`, which does nothing by default, so a closure is a maker as before.
- **Every session pays for the node,** both streams and each WebSocket: a heavy node lowers them all.
- **One failure takes the node out:** a node that fails now and then must be chosen again.

### To watch

- A Python worker serves its node's runs one at a time, so the sessions running a Python node take turns.
- A node on the CPU between steps on a GPU costs a copy each way, on every preview.
- A node's image is shown through the display transform's levels, which are the camera's full scale: a node that changes the image's range is shown clipped.
- The node's other outputs are let go; a later phase may show them beside the preview, as the recipe's other outputs.

## Alternatives considered

- **Before the resize, on the full frame.** Rejected: slower by the ratio of the sizes, and before the demosaic a node would take a mosaic, which few nodes do.
- **After the display transform.** Rejected: the node would see bytes the display transform made, not the camera's scale, and a measurement there would measure the curve.
- **A watcher of the sessions' failures,** a thread of the Thing's that looks at each session's count of failed frames on each frame the bus publishes. Rejected: it learns of a failure a frame late, it can't tell which choice a failure was of, and it is one more thread for every test on a manual clock to count.
- **Taking out only a failure that names the node.** Rejected: a node that gives the wrong type fails the next step, and the error names that step.
- **Retrying a node that fails,** after a while or a number of frames. Rejected for now: the error is said, and choosing the node again is a retry, made by whoever knows why it failed.
- **A time limit on each run.** Rejected: see decision 13.
