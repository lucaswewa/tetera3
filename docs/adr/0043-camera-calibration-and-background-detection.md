# ADR-0043: Camera calibration and background detection

- **Status:** Accepted
- **Date:** 2026-12-28
- **Phase:** P3.04

## Context

- **OpenFlexure calibrates its camera in one run, on an empty view in the light** ([P3.04's notes, The behaviour](../notes/P3.04.md#the-behaviour)): the exposure and gain first, from raw frames; then the white balance; then the flat field; then the background its scans compare each field with.
- **M3 splits that run across phases** ([m3.md](../phases/m3.md)): P3.04 sets the exposure and measures the background, P3.07 writes `white_balance` and P3.06 `flat`, each a workflow, and all three in wave 1 or 2. So the camera's calibration must run workflows that don't exist yet, and keep working once they do.
- **The workflow API is frozen** (ADR-0035): a run finds another by its ID, through `Context::run`, which refuses an ID that isn't registered as `NotFound` before it runs, and gives back whatever the other run gives, its own `NotFound` included.
- **What a calibration finds is a record in the settings store,** with its `Setup`, written by its workflow once a run succeeds (ADR-0039).
- **The frames a workflow takes are raw.** The ISP corrects the live view alone, and captures stay raw (ADR-0039, 11 to 14). A workflow's frames come from the preview's source, as the camera streams them, or from a snap while it doesn't.
- **The cameras differ.** The simulator has no automatic exposure and no white balance of its own, and gives a 12-bit RGGB mosaic. The Alvium 1800 U-507m runs its own automatic exposure once, and is monochrome. A camera's own automatic exposure aims at a level of its own, such as a mean grey.
- **M4's scans will test each field** against the background, so the test must be quick, and must read a raw field as the background was read.

## Decision

### Two workflows, in `tetera-wf-calibration`

1. **`camera_calibration`** runs the camera's calibration in one job, in this order: the exposure and gain; `white_balance`, for a colour camera; `flat`; `background_detection`. Then it keeps `calibration.camera`.
2. **`background_detection`** measures the background alone, and keeps `calibration.background`. The camera's calibration runs it by its ID, as it runs the others, and Settings can run it on its own (P3.12).
3. **Both hold the instrument lock** for their whole run, as they set the camera and read the view.

### The exposure

4. **What it sets:** the exposure, then the gain, so that the bright end of a raw frame sits at the settings' `level`, 0.7 of full scale by default, within their `tolerance`, 0.05. The bright end is the `percentile`, 99.9 by default, of the brightest colour's sites: of each Bayer colour's sites, or each RGB channel's, or a grey frame's pixels. Full scale is the format's significant bits'.
5. **How it sets it:**
   - the gain to its least first, so that the exposure is lengthened before the gain amplifies noise;
   - the camera's own automatic exposure, run once, where its capabilities offer it and the settings' `camera_auto` allows it. While the camera streams, the run waits for it to settle, through `Camera::wait`; while it doesn't, it takes frames until it has, as an automatic run settles over frames;
   - then the loop, on every camera, from where the exposure is: a frame, its bright end, and the next exposure the last times the ratio of the target to the bright end, bounded to sixteen times either way. A frame that clips, its bright end within 1 % of full scale, brings the exposure down fourfold, as it can't say by how much. Past the settings' `longest_ms`, 100 ms by default, or the camera's longest, the gain rises instead, up to the camera's most;
   - so the camera's own automatic exposure is a first guess, which the loop finishes where it left the bright end outside the tolerance.
6. **It refuses, saying what to do:** a view too dark at the longest exposure and the most gain, one too bright at the shortest and the least, and one not settled within `tries` frames, 16 by default.
7. **The frames it measures** are each exposed after the camera took its settings: from the preview's source, the first exposed after `configure` returned, where the camera streams; a snap, where it doesn't. So no frame in flight with the old settings is measured (ADR-0038).

### The steps after it

8. **Each step is run by its ID through `Context::run`,** within the same job, with the settings the calibration's own give it: `white_balance`, `flat` and `background`, each a set of values over those kept for that workflow.
9. **A step not registered is skipped.** `Context::run` refuses it before it runs, as `NotFound`, saying "no workflow `<id>` is registered". The calibration takes that refusal, by its kind and its words, as the step's absence. A step's own `NotFound`, given back from its run, says something else, and fails the run as any failure does. The words are the frozen crate's, and a test of the calibration with no steps registered holds them.
10. **`white_balance` is skipped for a monochrome camera,** one whose format is neither a Bayer mosaic nor RGB.
11. **A step that fails ends the run,** and the error names it: `` `flat` failed: … ``.
12. **A run that fails or is cancelled puts the camera back:** its exposure, gain and automatic exposure as they were when it started. It keeps no record. What a step that succeeded kept, a calibration set's part, is that step's.

### The records

13. **`calibration.camera`,** version 1, in `tetera-calibration`'s `camera`: the setup; when it was made; the exposure, the gain and the bright end's level it settled on, the target, whether the camera's own automatic exposure ran, and how many frames the loop measured; and each step in order, with what it gave, its summary and output, or why it was skipped, as not registered or as the camera is monochrome.
14. **`calibration.background`,** version 1, in `tetera-calibration`'s `background`: the setup; when it was made; the binning and the binned size; whether the camera is monochrome; the white; each channel's mean and spread over the field, and for each cell of an 8 × 8 grid; the cells' median spreads; and the detection the run was set with.
15. **Their rustdoc is their schema for the app** (ADR-0039, 8), and each has `current(store, setup)`, which takes a stale record as missing, as ADR-0039, 9, has every reader do.

### The background and its test

16. **A field is read as the background was:**
    - binned by a whole number of pixels each way, to about 320 across, two at least on a Bayer mosaic so that each binned pixel has its three colours;
    - each channel divided by the background's white, the empty view's own mean, so that glass is grey wherever the vignetting darkens it;
    - converted linearly, as raw counts are linear in the light: XYZ by sRGB's matrix, then CIE 1976 L\*u\*v\* against the white.
17. **Two detectors,** ported from microscope's P27:
    - **colour:** a pixel is background while its u\* and its v\* are within the tolerance's number of the background's deviations of its means; the coverage is the share of pixels that aren't;
    - **texture,** the default: a cell of the 8 × 8 grid holds sample if any channel's spread is more than the tolerance times the background's median; the coverage is the share of cells that do.
    The background's deviations are raised to 0.5 at least, and one with a channel that doesn't vary is refused.
18. **The detection** is the detector, the tolerance, 7, and the coverage a sample must pass, 25 %. A field holds a sample if its coverage is more than that. The background workflow's settings name one, which its record keeps; a scan may take the record's or its own.
19. **The test is pure:** `Background::test(frame, detection)`, a verdict from the frame and the record, nothing read or written, so that a scan runs it on each field. A field of another format or size than the background's setup is refused, as its binning and white wouldn't fit.
20. **A monochrome camera** has u\* and v\* of 0 everywhere: its background need vary in L\* alone, and the colour detector is refused for it, saying to use the texture detector.

## Consequences

- **The calibration runs on M3's first day, and grows with it:** before P3.06 and P3.07 merge, its record says `white_balance` and `flat` were skipped as not registered; once they are, it runs them, with no change here.
- **P3.09's wizard and P3.12's Settings** read both records through the `settings` Thing, show each step's outcome from `calibration.camera`, and run `background_detection` alone.
- **M4's scans** test each field with `Background::test` and a `Detection`, from the record `current` gives them for the camera as it is set.
- **The camera's exposure and gain aren't kept across a restart.** The camera Thing keeps no settings of them, and a workflow writes no other owner's (ADR-0039, 10). `calibration.camera` holds what was settled on, for the app to set again, with the user's word.
- **A step's outcome is judged by `Context::run`'s words** for one case alone, a step not registered. If a 1.x changes those words, the test with no steps registered fails, and the match moves with it.
- **The background is of raw frames,** and so is every field a scan captures, so the two compare as they are kept. The live view's corrections don't enter it.
- **The background's check of itself finds a view that is partly sample, not one that is all sample.** By its texture, the default, a view tested against itself shows sample where the sample covers more than the detection's 25 % of its cells and less than about half of them. Past half, the cells' median spread is the sample's own, and the view measures as its own background. By its colour, the check is weaker still, as a sample in the view widens the spread its colours are measured against. So the app asks for an empty view (P3.09), as OpenFlexure's does.

## Alternatives considered

- **Each detector a Thing, as microscope's.** No Thing serves a calibration (ADR-0039, 6); the record and a pure test serve the app and the scans without one.
- **Taking any `NotFound` from a step as its absence.** A step's own `NotFound`, such as an instrument without the stage `flat` moves, would be skipped as though it weren't there, and the calibration would succeed without its flat.
- **Asking, as the extension registers, which steps exist.** The calibration's provider is installed before `tetera.nodes-isp`, which registers `flat` and `white_balance` (ADR-0015), and the workflow API offers a run no list of the others.
- **Taking the camera's own automatic exposure as it leaves it.** Its target isn't ours: the Alvium's aims at a mean grey, and a vignetted view's bright end then sits wherever the vignetting puts it.
- **Starting the exposure from its shortest, as OpenFlexure's does.** Safe, but slow from far below, and the camera's own run, or the last calibration, is usually near. Starting where it is, and coming down fourfold from a frame that clips, reaches the same place.
- **The background of the corrected live view,** as OpenFlexure's is of its corrected camera. A workflow can't reach the ISP's output, and the fields a scan captures are raw; a background of corrected frames wouldn't compare with them.
- **sRGB decoding, as microscope's.** Its frames were 8-bit JPEGs; ours are raw counts, already linear.
- **Leaving the camera as the failed run left it.** A calibration that fails too dark would leave the camera at its longest exposure and its most gain.
