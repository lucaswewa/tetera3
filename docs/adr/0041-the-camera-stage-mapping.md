# ADR-0041: The camera–stage mapping

- **Status:** Accepted
- **Date:** 2026-12-28
- **Phase:** P3.02

## Context

- **A move of the stage moves the image,** by how much and which way depending on the camera's turn on its mount, its mirror, the objective and the stage's axes ([m3.md](../phases/m3.md), P3.02). Measured once, it turns a point of the image into a move of the stage:
  - P3.10's double-click on the live image brings the point to the middle;
  - M4's scans step by shares of the field, and its stitching places each field's pixels on the stage;
  - P3.09's wizard runs it, and P3.12's Settings shows it.
- **OpenFlexure's mapping** is written in [P3.02's notes](../notes/P3.02.md), "The behaviour", in this project's own words. microscope ported it (its notes P23 and P23b, its `mapping.rs` in `microscope-core` and `microscope-things`), and so does this phase.
- **What is different here:**
  - **The HAL counts µm** (ADR-0005), not a motor's steps. A stage's step is its resolution, as the `stage` Thing counts steps.
  - **The workflows' stage is the server's frame of it** (ADR-0015, the stage's frame): positions from the origin `set_zero_position` set, each axis the other way where the `stage` Thing's `axis_inverted` says so. The `stage` Thing moves in the same frame.
  - **Registration is P3.01's** (ADR-0040): the shift of the second frame's content from the first's, in the frames' pixels; sure at a ratio of 2; a reach of a quarter of its square.
  - **A record is kept in the settings store** with the setup it was measured with (ADR-0039), and a record measured with another setup is stale. ADR-0039's ninth decision left the mapping to follow the camera's binning and region.
  - **A workflow's Thing has only `run`** (ADR-0014), so the mapping has no action to move in the image's coordinates, as OpenFlexure's has. The app does the arithmetic (P3.10).
  - **The simulator knows the answer:** P3.08's `truths.image_to_stage` is the matrix a mapping finds, and its camera can be turned and mirrored on its mount.

## Decision

### The matrix

1. **The record's matrix, `image_to_stage`,** by rows, is the stage's move, in µm in the frame the workflows' stage counts in, that moves the image's content by a pixel of the frames it was measured with. Its first column is for the content moving a pixel right, its second for a pixel down. P3.08's truth has the same sense, so a test compares the two as they are.
2. **So a point comes to the middle by the matrix times the way from the point to the middle:** the content at `p` comes to the middle `c` when the stage moves by `image_to_stage · (c − p)`. Pixels are counted from the frame's top left corner, as a continuous plane: a frame `w` × `h` has its middle at (`w`/2, `h`/2).
3. **µm, with the stage's step beside them.** The record keeps the stage's resolution as it was measured, `step_um`, so that a move or a field of view in steps is µm over it, where the app shows steps.
4. **What the image shows, by the matrix and its inverse:** a displacement of the content, `d` pixels, is a move of the stage of `image_to_stage · d` µm; a move of the stage `v` moves the content by `image_to_stage⁻¹ · v`. A point `p` of a frame taken with the stage at `s` shows what lies at `s + image_to_stage · (a − p)` on the stage, `a` the middle of the frames measured, as they lie on the sensor now (5); and back.
5. **It follows the camera's binning and region.** A record measured with the same camera, serial, mode, format and objective holds for any binning and region, scaled:
   - a pixel now is `binning now / binning then` of the pixels measured, along each axis, so the matrix now is the matrix times those two ratios, column by column;
   - the frames measured lie on the sensor now where their region and binning put them: their middle, in the pixels now, is `(roi then − roi now) / binning now + (width then, height then) / 2 × binning then / binning now`, each region's corner (0, 0) when it is the whole mode.

   Any other change of the setup makes the record stale (ADR-0039), and it is then taken as missing.
6. **Its geometry,** kept with it for Settings and the wizard to show, from the matrix's negative, `A = −image_to_stage`, the stage's move that brings a pixel's offset from the middle to the middle:
   - **mirrored** when `A`'s determinant is negative;
   - **the turn**, degrees from −180 to 180, and **the pixel's size**, µm, of the nearest turn and scale to `A`, after the image's columns are reversed where it is mirrored: `A = s · R(θ) · F`, `F` the identity, or the reversal of the image's x where mirrored, as P3.08's mount is turned after its mirror;
   - **anisotropy**: how much longer a pixel is across than down on the stage, as a share of their mean, 0 for square;
   - **skew**: how far, degrees, the image's two axes lie from square on the stage.

   On the simulator with no axis of the stage reversed, the turn and the mirror are its mount's (P3.08).

### Measuring

7. **What it runs with:** the camera, as it is set, and the stage, the workflow holding the instrument lock. Each frame is taken after the stage is still and has settled, `settle_ms`, 100 ms by default: snapped, or while the camera streams for the preview, the preview's next frame exposed after it. Each pair of frames is registered by P3.01's `register`, at its defaults: a square of 256, binned.
8. **The step, sized on each axis,** as OpenFlexure's is, but stopping short:
   - **The image should move by a share of the frames' shorter side,** `move_share`, a tenth by default, an eighth at most, on each move.
   - **The stage moves by its step, then by two, four, doubling,** and after each move a frame is registered against the frame taken before the first.
   - **Once the image has moved half the share or more,** the step is the distance the stage has moved, scaled by the share over the distance the image moved, in the stage's whole steps.
   - **A registration that isn't sure ends the search:** the last one that saw the image move at least a pixel sizes the step. With none, the run fails, saying the image has too little detail to follow.
   - **The moves asked go no further than 2 mm in all.** The image not past half the share by then fails the run, saying the image didn't move as the stage did. A pattern fixed in the frame, a sensor's or the optics' dust, registers at no shift (ADR-0040), and so is told from a slide that moves; and a stage that doesn't move, whatever it reads, is told too.

   Registration's range is a quarter of its square, which spans half the frames' shorter side at least, binned (ADR-0040): an eighth of the side at least. So each run's move, a tenth of the field by default, is far enough to measure well and within that range, and the next frame has most of the last in it. The search, doubling, can move the image twice as far as it did before; stopping at half the share, it never moves the image further than the share.
9. **Then four runs of five moves on each axis,** each move the step, the runs turning back and forth: +, −, +, −. Each run registers a frame against one taken at its start, and each next frame against the one before. The stage's displacement on each move is what its readings say, before and after.
10. **Moves left out of the fit,** each kept with why:
    - **unsure:** its registration wasn't sure;
    - **play:** in each run after an axis's first, which begins by reversing, the leading moves up to the first that registration was sure of and that moved the image at least 90 % of the run's typical move, the median of the run's sure moves' lengths, along the run's direction. They are taking up the stage's play.

    The backlash, on each axis, is the mean over its runs after the first, each followed through, of the leading moves' shortfall from the typical move over the typical move, times the step.
11. **Each axis keeps five moves at least,** or the run fails, saying which axis and how many of its moves were left out, and why.
12. **The fit:** the matrix that best gives each kept move's stage displacement from its image displacement, by least squares over both axes' moves. The run fails if the image's moves don't span the plane, or the matrix doesn't turn back, which the camera couldn't use; or if the fit's residuals, their root mean square, are past 10 % of the stage's moves' mean length: the stage didn't move as asked, and the run says by how much. So a record kept always holds.
13. **The stage goes back to where it started** after each axis, so both are measured about the start, and at the end, whether the run succeeded or failed. A run cancelled halts the stage where it is, as the `stage` Thing's moves do, and doesn't move it back.

### The record

14. **`calibration.camera_stage_mapping`, version 1,** written whole once a run succeeds (ADR-0039). A run that fails keeps none, and leaves the record before it as it was. Its JSON, as the app reads it through the `settings` Thing:

    ```json
    {
      "setup": {"camera": "…", "mode": 0, "binning": {"x": 1, "y": 1}, "roi": null, "width": 1600, "height": 1200, "…": "…"},
      "made": "2026-12-28T21:04:05.5Z",
      "image_to_stage": [[-0.2078, -0.12], [0.12, -0.2078]],
      "step_um": 0.3125,
      "geometry": {"pixel_um": 0.24, "rotation_deg": -30.0, "mirrored": false, "anisotropy": 0.0, "skew_deg": 0.0},
      "residual": 0.004,
      "axes": [
        {"axis": "x", "move_um": 28.75, "kept": 18, "unsure": 0, "play": 2, "backlash_um": 4.9},
        {"axis": "y", "move_um": 28.75, "kept": 20, "unsure": 0, "play": 0, "backlash_um": 0.0}
      ],
      "moves": [
        {"axis": "x", "run": 0, "stage": {"x": 28.75, "y": 0.0}, "shift": {"x": -103.7, "y": -59.9}, "ratio": 31.2, "left_out": null},
        {"axis": "x", "run": 1, "stage": {"x": -28.75, "y": 0.0}, "shift": {"x": 86.1, "y": 49.7}, "ratio": 30.1, "left_out": "play"}
      ]
    }
    ```

15. **`tetera-calibration`'s `mapping`** reads it for the camera now: `current(settings, setup)` is the record's arithmetic for the setup now, or none where it is missing or stale. The arithmetic is (4) and (5), and the field of view: the stage's moves that move the content by the frames' width and by their height, in µm and in steps.
16. **The app's double-click, the formula the record's rustdoc gives** (P3.10): a point at the shares (`fx`, `fy`) of the camera's frame now, across and down from its top left corner, frames `w` × `h` now, binned `b` now and `B` when measured, moves the stage by

    ```text
    image_to_stage · ( (0.5 − fx) · w · bx / Bx ,  (0.5 − fy) · h · by / By )
    ```

    through the `stage` Thing's `move_relative`, in µm. The app takes the record as stale, and doesn't move, unless the camera, serial, mode, format and objective are the record's.

## Consequences

- **P3.10 moves by the record alone,** with no Thing of the mapping's: the formula above, on the record the `settings` Thing reads, and the camera's settings now.
- **P3.12 and the wizard show the geometry as it was kept,** and the moves that were left out, so that a failure or a poor fit can be looked into. A run that fails says why in its job's error, and the record before it is kept.
- **An axis inverted after the mapping was measured isn't followed:** the stage's frame turns, and the matrix's row for that axis is the wrong way round. The mapping is run again after the stage's axes are set, as the wizard runs it after the stage's own steps. Neither the stage's frame nor its origin is in the setup (ADR-0039); the origin doesn't matter to a displacement.
- **A run takes some fifty-five moves and sixty frames:** about six moves on each axis to size the step, twenty to measure it, and the moves back. Through the server on the simulator, with the preview streaming, its kit test took under two minutes on the laptop while other sessions built.
- **A setup's format and mode are the record's:** a camera switched from a 16-bit mosaic to an 8-bit one measures the mapping again, though the geometry is the same, as ADR-0039's setup has it.

## Alternatives considered

- **OpenFlexure's sense of the matrix,** the stage's move that moves the field of view by a pixel, so the content the other way: the negative of this one. Not taken, so that the record and P3.08's truth are one matrix, and the record and `tetera-core`'s `Affine2<Pixels, Micrometres>` say the same thing. The geometry (6) is of the negative, which reads as OpenFlexure's does.
- **The matrix in steps,** as OpenFlexure's motors count. Not taken: the HAL counts µm, and a step is the stage's resolution, kept beside the matrix.
- **An action to move in the image's coordinates,** as OpenFlexure's mapping has: a workflow's Thing has only `run` (ADR-0014), and the double-click is the app's arithmetic on the record.
- **The stage's axes' inversions kept with the record,** so that the arithmetic could follow a change: it would read the `stage` Thing's settings, another owner's, whose shape is its own. Left for later, with the consequence above.
- **A robust fit, leaving out moves that stray from the rest:** a move registration was sure of and got wrong is rare, and the residual's check refuses a fit it spoils. The spec leaves out the unsure moves and the play alone.
- **Sizing each move against the frame before it,** rather than against the frame before the first: OpenFlexure's search is kept, measured from where it began, so that what the image has moved in all is one registration's, not a sum of many.
- **Searching until the image has moved the whole share,** as OpenFlexure's search does: doubling, its last move can take the image twice the share, a fifth of the field by default, past registration's range on frames whose binned square spans little more than half the shorter side, as 640 × 480 mosaics' does. Stopping at half, the step is scaled up by at most two, from a distance of 60 pixels or more at the defaults, measured to a twentieth of a pixel.
