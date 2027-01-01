# ADR-0051: The scan engine

- **Status:** Accepted
- **Date:** 2026-12-31
- **Phase:** P4.02

## Context

- **M4's slide scan** ([m4.md](../phases/m4.md), P4.02) is OpenFlexure's: a chosen workflow run over the slide, a smart stack at each field with a sample, glass passed by, everything said in its log, and the scan stitched at its end. The behaviour is written in [P4.02's notes](../notes/P4.02.md), "The behaviour", in this project's own words.
- **Ported:** microscope's smart scan (its ADR-0029, notes P35, P35b, P36, P37 and P51), which ran a scan's sites through its workflows and logged each; and Tetera's stop-and-go engine (its ADR-0022, notes P1.17a, P4.07b and P4.07b3), which waited for the stage to be still before each frame, read where it stood and checked it unchanged once the frame had come, kept what a cancelled scan took, and took no frame where a halt stopped it.
- **What is different here:**
  - **The plans are P4.01's** (ADR-0048): pure planners, told what each site gave.
  - **A scan is one dataset** of kind `Scan` (P4.00, "How M4 keeps a scan"), its frames placed by site and plane, its metadata fixed when it begins.
  - **The smart stack is P3.03's,** `tetera_wf_autofocus::smart::smart_stack` over its `Scope`, a library in the same process (ADR-0042); autofocus runs by its ID within a run (ADR-0014's `Context::run`).
  - **The background is P3.04's** record and test (ADR-0043), the mapping P3.02's (ADR-0041), and the calibration sets' (ADR-0045).
  - **`stitch` is P4.04's,** in the same wave: the scan runs it by its ID, and must work without it.

## Decision

### The workflows

1. **Four workflows, in `Category::Scan`,** each a Thing of its own by its ID: `snake_workflow`, `raster_workflow`, `positions_workflow` and `histo_scan_workflow`, and no `smart_scan` Thing beside them. Each holds the instrument's lock for its run, the default, so one scan runs at a time.
2. **Their settings, at version 1,** are their planner's, flattened, and the scan's own beside them: `name`; `at_each_site`; the smart stack's `stack_planes`, `stack_window`, `stack_step_um` and `stack_measure`; `take_up_um`; and `stitch_automatically`. The histo scan's add `background_tolerance` and `sample_coverage`, P3.04's detection. Each refuses a name it doesn't know (ADR-0048, 15), and says every problem at once.
3. **`at_each_site`:** `smart_stack`, the default, P3.03's smart stack keeping its planes whether it found the focus or not; `autofocus`, autofocus by its ID as its settings are kept, then one capture where it left the stage, taken even where it failed, and said (microscope's); or `capture`, one where the stage is, as microscope's scan with its autofocus off (its P51).

### Before the first move

4. **Refused before the stage moves,** as `InvalidArgument`: without a camera–stage mapping current for the camera as it is set, "map the camera to the stage first"; the histo scan without a background current for it, "measure the background first", or where the field it begins on is glass, "move to the sample first".
5. **The plan is made from the mapping's view,** its frames' size and matrix, and the stage's travel in the workflows' frame, each axis's low end raised by the take-up, so that the move from below to any site stays within the stage's.
6. **No autofocus before the first site,** where OpenFlexure's scan has one: the first smart stack begins where the stage is, and its attempts refocus by autofocus where they miss.

### The moves and the frames

7. **Every site is reached from below on each axis:** where the stage would come to a site from above, or from less than the take-up below, it goes first to the take-up below it, then up. The play is taken up on the same side at every site, so that every frame's carriage is the same way from its reading.
8. **Each leg waits until the stage is still,** and checks that it ended within a step of where it was sent. A stage stopped short, as a halt stops one, fails the scan in P3.03's words, "short of its target", and is left where it stopped.
9. **A frame is one exposed from when the stage was last seen still:** the preview's newest while the camera streams, or one snapped. Its record's position, read once it has come, is checked against where the stage stood still: a stage that moved meanwhile fails the scan, as the frame would be recorded where it wasn't taken. A smart stack's frames are taken as P3.03's `Scope` takes them.

### At each site

10. **The histo scan tests the field first,** by the background and the scan's detection: glass is passed by, nothing taken, and the plan told so.
11. **A smart stack refused before it moves,** as one whose attempt would leave the z travel, fails that site alone: nothing is taken there, the log says why, and the scan goes on. A cancel, a stop short and any other failure end the scan.
12. **The plan is told** whether an image was taken, whether the focus was found, and the z the stage was left at: the focus, where one was found.

### The dataset

13. **One dataset, begun with the first frame,** so that a scan that takes nothing keeps nothing. It is named by its setting, else by its workflow and its first frame's time, `Snake scan 2026-12-31 10:05:09 UTC`. Its `planned` is the plan's sites times the planes a stack keeps, one for a capture, or none for the spiral; its pixel size and `camera_to_stage` are the mapping's for its frames, which P4.03's stitching places them by.
14. **Each frame's place** is its site, by the plan's index, column and row, and a stack's plane, from 0 the lowest, its offset in z from the stack's centre, the plane in focus where it found one. A list's frames are named for their places. Each has its preview, `preview-00007.jpg`, and the first the thumbnail, as a capture's.
15. **The metadata,** fixed as the dataset begins, holds the settings, where the scan began, and the calibration set, `{"set", "version"}`, or null.
16. **The record, `scan.json`,** a report attached at the end, holds what the metadata can't, as it is fixed before the first site: the plan's sites where it knew them, each visit and what it gave, why the plan ended, how the scan ended and why, and its counts and times.
17. **The log, `scan.log`:** each line said through the run's context, so that the job's log carries it, and kept with its UTC time to the millisecond: where the scan began and what it would do, a line for each site, where it was and what was found there, and how it ended. The log and the progress count sites, and a grid's columns and rows, from 1, as people do; the frames' places and the record count them from 0, as the data API's `Site` does.

### The end

18. **However it ends,** the stage goes back where the scan began, z too, from below, on a cancel of its own, halting first whatever moves: not after a stop short. The log and the record are attached; the dataset is finished, complete, or, for a cancel or a failure, abandoned, incomplete, saying why. The job's error says how many images were kept.
19. **Stitching,** once a scan that took images has finished and `stitch_automatically` is on: `stitch` runs by its ID within the same job, `Context::run` given the settings `{"dataset": <id>}`: what its Thing's `run` takes as `{"settings": {"dataset": <id>}}`, as the card's **Stitch** will send it. Where none is registered, it is skipped and said; where it fails, that is said, and the scan is kept, the job succeeding; a cancel cancels the job, the scan kept complete.
20. **The output** says the dataset, the images, the sites visited, the glass passed by, the failures, the time, why the plan ended, the stitching, and the downloads.

### The cards

21. **A card type for each workflow's scans,** `tetera.snake_scan`, `tetera.raster_scan`, `tetera.positions_scan` and `tetera.histo_scan`, as a card type names one workflow, alike but for their icons. Each is the kind's standard card for its workflow, titled `Scan` as that is, so that the Gallery's filter, a choice for each title (P1.27), offers every scan as one choice, as it does the capture workflow's own `Capture`. Each has the scan kind's fields, the frames' viewer, downloads of the whole as a ZIP, the log, the record and the metadata, and **Stitch**, the `stitch` Thing's `run`, given the scan as its settings' `dataset`. The app gives a card's dataset where its action's input takes it, a workflow's `run` in `settings.dataset`, once P4.09 changes the Gallery's card actions.

## Consequences

- **The visits are in `scan.json`, not in the metadata,** where m4.md's dataset has them: the data API fixes a dataset's metadata as it begins, before the first site is over. A reader of the visits opens the record; P4.03's placement needs the frames' records and the spec's `camera_to_stage`.
- **Each site may cost a second leg,** down or across, to be reached from below, and the stage goes down by the take-up before each, z too; a smart stack's own take-up then repeats in z. The time is the price of a frame's carriage being the same way at every site.
- **The first stack begins where the stage is:** a scan started far from the focus spends its first site's attempts finding it.
- **A scan waits on no `stitch`:** until P4.04 registers one, each scan says it wasn't stitched, and its card's **Stitch** runs it once there is.
- **P3.03's smart stack says its own progress** between a site's lines, its attempts as fractions, as its workflow would.
