# ADR-0050: Sequences

- **Status:** Accepted
- **Date:** 2026-12-31
- **Phase:** P4.06

## Context

- **M4 needs OpenFlexure's timelapse** ([m4.md](../phases/m4.md#p406-sequences-timelapse)): a capture at each interval for a while, autofocused first if asked, into one dataset. P4.08's Sequence tab runs it and watches it, P4.09's viewer steps through its frames, and Checkpoint D's step 5 takes a minute of it, every 10 s, with autofocus, while the simulator's focus drifts. P4.06's notes say what OpenFlexure does, in our own words.
- **microscope ported it** (its ADR-0031, notes P41 and P42): a plan of times and of the steps at each; a late point run within its own interval, or skipped once that has passed, and never caught up; captures held in memory and saved by a queue of four beside the schedule; images named by their point, so that a skip leaves a gap; a record, `sequence.json`, written as it starts and as it ends; and a card whose viewer has a slider.
- **Tetera's series** (its P1.15d, `capture.rs`) took each frame at its time, never early, and took every one: a frame that came late made the next due at once, so a slow frame was caught up, the next taken straight after it.
- **This workspace has the rest:** the workflow API's `Context` at 1.0 (ADR-0035): `snap`, `latest_frame`, `record`, `begin`, `progress`, `check`, the job's clock, and `run`, which runs another workflow by its ID within the same job. The data API's sequences, `DatasetKind::Sequence`, whose frames each stand at a `Place::point`, a number and the time since the start (ADR-0010). A dataset's metadata is given as it is begun, and its artifacts are attached while it is written. P1.24's previews and thumbnails (`tetera_wf_capture::preview`). P3.03's `autofocus` (ADR-0042), which fails as `NotFound` when it finds no focus and puts the stage back.

So five questions: which points run when a point's work outlasts its interval; how frames are written without holding up the schedule; what a failed autofocus does; what the dataset holds, and how it ends; and what a cancel keeps.

## Decision

### The points: ⌊duration ÷ interval⌋ + 1, each at the start plus a whole number of intervals

1. **Times are whole nanoseconds,** on the job's clock, from when the run starts: point k is due k intervals after it, and there are ⌊duration ÷ interval⌋ + 1 points, the first at the start. A duration shorter than the interval is one point. The settings' seconds are rounded to the nanosecond, so that 60 s at 10 s is seven points and not six.
2. **The settings,** version 1, after OpenFlexure's: `interval_s`, 0.5 s to a day, 30 s by default; `duration_s`, nothing to a week, 600 s; `autofocus`, off; `autofocus_range_um`, 0.1 to 2,000 µm, 120 µm, which are `autofocus`'s own limits and default; and `name`, a dataset's name, or empty for one by when the run started, `Sequence 2026-12-31 10:00:00 UTC`. A sequence has at most 100,000 points: more is refused before it runs, naming both settings.

### A late point runs within its own interval, or is skipped: never caught up

3. **Before each point, the schedule says what is due,** from the time since the start and the first point not yet run or skipped (microscope's `due`):
   - **before that point's time:** wait until it;
   - **at its time or after:** the latest point whose time has come runs at once, and those before it are skipped, as their intervals passed while the work before them ran. A point a little late, while the next isn't due, runs at once;
   - **once the last point's interval has passed too,** or once every point has run, the sequence ends, the rest skipped.
4. **Each skip is said as it is found,** a warning in the run's log naming the points and why, and the result and the record list them all. P4.08 shows the count.
5. **Waits watch two things:** the job's cancel, and the writer (7), so that neither waits for the next point, however far off.

### Frames are written behind, at most four waiting

6. **Each point's frame is taken, copied and recorded on the run's thread:** the camera's frame, snapped or, while the camera streams, the preview's first exposed after the autofocus; copied out of the camera's pool, so that frames waiting hold none of its buffers; and recorded at once, with the stage and the camera as they were then. Its place is its point: the point's number, and the time from the start to the frame's exposure.
7. **A writer thread beside the schedule writes them,** in order: each frame, its preview, and the first frame's thumbnail too, as a capture's are made. At most four frames wait for it (microscope's queue). A full queue makes the next point wait for room, and no frame is ever dropped. A write that fails ends the sequence at once: the writer wakes the schedule, even in a wait for a point an hour off.

### Autofocus is `autofocus`, run by its ID: its failure is said, and the frame still taken

8. **Before each frame, if asked,** the run runs `autofocus` by its ID within its job, given `range_um` and with every other setting as kept for `autofocus`: fast while the camera streams. The crate doesn't depend on `tetera-wf-autofocus`; an extension's `autofocus` in its place would do.
9. **An autofocus that fails,** in any way but a cancel, is said as a warning, and the frame is taken where the stage is: one poor focus doesn't cost the hours of frames to come. The record keeps each point's focus or its failure, and the result counts the failures. A cancel ends the sequence, as below. **Anything else that fails ends it:** a frame not taken, a record not made, a write refused.

### One dataset, a sequence, begun with its first frame

10. **It is begun with the first frame,** as a capture's is: the frame's shape, its pixel size from the objective, planned to hold one frame for each point, named as the settings say. Its metadata: the settings, the points, the interval and the last point's time in ms (`interval_ms`, `last_ms`), and when the run started.
11. **Each preview is named by its point,** `preview-00003.jpg`, so that a skip leaves a gap in the names, as microscope's images did; each is attached for its frame, so the Gallery finds it.
12. **As it ends, its record is attached:** `sequence.json`, a report in JSON: the settings; every point taken, with when it was due, when its frame was exposed, its frame's number, and its autofocus's focus or failure; the points skipped; how it ended, and why if not by itself; and how long it ran. Then it is finished, complete, or abandoned, incomplete with the cancel's or the failure's words, so that how it ended is the dataset's state too. A record the store refuses fails the run and abandons the dataset, every frame kept: without its record, a sequence with points skipped would look complete.
13. **Its card type, `tetera.sequence`,** shows its frames one at a time with P1.27's slider (`Viewer::Frames`), with the frames of the points, their size, the place, the objective, the exposure, when it started and how long it took. It downloads whole as a ZIP, and its record and metadata alone.

### A cancel ends it at once, and keeps what was taken

14. **A cancel ends any wait at once,** the schedule's, the camera's or an autofocus's, and takes no more frames. The frames taken and waiting are still written, so a cancel keeps every frame it took; a frame waiting for room in the queue waits on for it, as it is to be kept too. The dataset is abandoned with the cancel's words, and the job's error says the frames kept, the points skipped and how long it ran.
15. **A sequence that ends by itself** gives back the dataset, its frames, its points, those skipped, the autofocus's failures, how long it ran and its downloads, and says them in its summary.

## Consequences

- **The run holds the instrument's lock** for all of its time (`LockUse::Exclusive`, as every capture does): nothing else moves the stage or takes the camera between its points, however long it waits. P4.08's tab is where it is watched and cancelled.
- **A point's work that outlasts the interval costs points, not time:** a 10 s interval with an autofocus of 15 s takes two points of every three, each within its own interval, and the record says which were skipped. A point's work a little over the interval costs nothing at first, as the points run later and later until a whole interval has passed: Checkpoint D's step 5, seven points over a minute at 10 s, takes all seven while each point's autofocus and frame take under 11.6 s on the simulator (P4.06's notes say how long they took here).
- **Frames waiting are in memory:** four copies of the camera's frame at most, beside the one being written.
- **A sequence's frames form a sequence of single frames.** The data API lets a sequence's frame stand at a site and a plane as well, so a later phase can add a stack or a list of places at each point without a new kind.
- **What is known only at the end is in the record, not the metadata,** as 1.0 gives a dataset's metadata only as it begins.

## Alternatives considered

- **Tetera's rule, catching up:** a late point runs at once, and so does each after it until the schedule is back on time. One slow autofocus would bunch the next frames together, and the intervals would no longer mean what they say: a frame "every 30 s" would be two 1 s apart. microscope's rule keeps every frame within its own interval, and says what it skipped.
- **Writing each frame before the next point:** a slow store, or a preview of a large frame, would delay the schedule.
- **Ending the sequence when an autofocus fails:** one poor focus, a bubble or a cell gone by, would cost the hours of frames to come. `autofocus` puts the stage back itself when it finds no focus, so the frame is taken where the last focus left it, and the record says which points' autofocus failed.
- **The skips and the end in the dataset's metadata:** the data API at 1.0 sets a dataset's metadata as it is begun. A writer's method to change it at the end would be a contract change; the record beside the frames needs none.
- **Releasing the lock between points:** another job could move the stage, and the sequence's frames would no longer be of one place.
- **microscope's plan of steps,** with z-stacks and places reserved and refused: the steps are two, autofocus if asked and a frame, so the run takes them directly. A later phase that adds a stack at each point adds its step then.
