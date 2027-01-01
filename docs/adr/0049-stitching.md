# ADR-0049: Stitching

- **Status:** Accepted
- **Date:** 2026-12-31
- **Phase:** P4.03

## Context

- **A scan's tiles placed where they truly are, and blended into one picture** ([m4.md](../phases/m4.md), P4.03), for P4.04 to write as a pyramid and P4.05 to show small as the scan goes. The stage says where each tile was taken, and is off by a few µm each time; where two tiles overlap they show the same piece of the slide, and registering the two gives the pair's true shift.
- **microscope and Tetera each stitched,** both the owner's, MIT:
  - **microscope** (its ADR-0030 and ADR-0046, notes P38, and milestone 2's P12 and P13): tiles laid by the stage through the mapping, rounded to whole pixels; pairs that overlap by 5 % and 32 pixels each way, corners too; each registered twice, on the overlap the stage gives and then on the one that found; a pair under 0.3 sure, or corrected by more than 50 pixels, left out; one dense least-squares solve, each tile held to its stage place at 1/10,000 of a pair's weight, the pair that disagrees most by over 3 pixels dropped and the solve run again; ramps of weight from the edges, a band of rows at a time.
  - **Tetera** (its ADR-0031, notes P3.02c, P3.02c′, P3.02e and P3.09b): pairs along a side only, overlapping by half the smaller tile across; its own correlator, on `rustfft`, searched within a radius of the stage; a solve by conjugate gradients, each group of tiles tied by pairs placed where the stage puts it on average, Huber's weights, and the worst pair over 1.5 pixels dropped, the solve run again, each pair ending used, unsure or missed; each tile resampled to its place between its four nearest pixels and feathered by its distance to its own edge, a band of rows at a time.
- **What is different here:**
  - **Registration is P3.01's** (ADR-0040): phase correlation on a square of a power of two, cut or binned to, in two passes, its range a quarter of the square, sure at a ratio of 2. No `rustfft`, and no search within a radius.
  - **The tiles are raw frames,** not JPEGs as microscope's were: each is developed through the calibration set its scan names (ADR-0045, ADR-0046), as P4.00 set out, so the mosaic shows neither the tiles' vignettes nor the optics' dust.
  - **The mapping's matrix moves the content** (ADR-0041, decision 1): the stage's move that moves the image's content by a pixel, the negative of OpenFlexure's, microscope's and Tetera's, whose matrix moved the field of view.
  - **A scan is one dataset** of the data API at 1.0, its frames at their sites, read through `DatasetReader`; its spec has `camera_to_stage`, and its metadata names its set (P4.00).

## Decision

### The tiles

1. **One tile a site:** a site that is a stack gives its middle plane, by its offset, the upper of two middles (microscope's). Tiles are in the order of their sites. A frame with no site isn't a tile; one with no stage position is refused, by its number, and so is a scan with no tile.
2. **Each tile is developed through the set the scan names,** `"calibration": {"set", "version"}` in its metadata, in the ISP's order (ADR-0046, decision 15), each part as the ISP picks it:
   - **a Bayer mosaic:** its dark taken out, the version's dark of the frame's own exposure and gain (`Version::dark_for`); its flat divided out, the flat less its own dark as gains; white-balanced on its sites; demosaiced by Malvar, He and Cutler's method; through the colour matrix; then shown on sRGB's curve, black at 0 and white at its full scale;
   - **an RGB image:** the same, but demosaicing; **grey:** its dark and its flat. Grey is shown as RGB, each colour alike;
   - **bytes of grey and RGB** are shown as they are after their corrections, as a capture's preview shows them, and **words** through the curve to their full scale.

   A part the version hasn't, or whose master isn't of the frame's size and kind, is left out, and said once. A flat without its dark is left out, as the ISP leaves it.
3. **A version the sets no longer keep:** the set's current one, said. **A set they no longer keep, or none named:** each tile developed as a capture's preview is (P1.24), said.
4. **Tiles are 8-bit sRGB,** as the live view shows them. Registration reads their luminance.

### Where each tile is expected

5. **The scan's `camera_to_stage` is P3.02's matrix as it is,** `CameraStageMapping::matrix()`, M: the stage's move that moves the image's content by a pixel of the scan's frames, at their binning and region (ADR-0041, decisions 1 and 5). Its offset, if any, is not read: places are relative.
6. **A tile whose stage stood at s is expected at −M⁻¹ · s,** its top-left pixel in the mosaic's pixels: a move v moves the content by M⁻¹ · v (ADR-0041, decision 4), so the frame moves over the slide the other way. The mosaic lies along the camera's own axes. The camera's turn is taken out of where the tiles go, and no tile is turned. A matrix that can't be inverted is refused. **P4.02 writes the matrix so, and P4.05 places by the same function,** `placement::expected`.

### Pairs and their shifts

7. **Two tiles are a pair** when their expected fields overlap, and along one axis by at least half the smaller tile's side: side by side, or one above the other (Tetera's). Corner-only neighbours aren't: their overlap is a small square at both tiles' corners, where the vignette is deepest and the square smallest.
8. **A pair is registered on its overlap,** each tile cut to the part the other shows where the stage puts them, by P3.01's `register_images` on their luminance, at its defaults: the square of 256, binned to. P3.01 takes the middle square of what it is given, so **the overlap is cut along its long side into square pieces,** as long as it is wide and as few as cover it: three for the simulator's tiles side by side, four for one above the other. **The middle piece is registered first, and the others outward only while none is sure;** the first sure one gives the shift, or the surest if none is. A strip with glass in its middle and tissue at an end is found by its end, as microscope's and Tetera's whole overlaps were. **Then once more on the overlap it found** (microscope's), the same piece of it, each tile cut again where the first registration put the second: what is left of the shift, from the second, and **how sure it is, its ratio.** So a large correction is found by the first, and its fraction on what the two truly share.
9. **An overlap narrower than 32 pixels** (microscope's), where the stage puts the pair or where the first registration found it, **gives no shift.** Nor does a registration that fails.
10. **Its range is a quarter of the square:** at the defaults, on the simulator's 1,600 × 1,200 frames overlapping by 35 %, the scan's default, 128 pixels across and 64 down, 31 and 15 µm: a piece side by side is 560 pixels, binned by 2 to its square, and one above the other 420, unbinned. A stage off by more gives a pair unsure, or wrong and missed (13). **Its precision:** the simulator's tiles were placed within 0.06 pixel of their truths, side by side binned by 2; synthetic pairs whose overlaps are 256 pixels wide or more, unbinned, within 0.08; but on an overlap under 256 pixels wide the square is 128, and a pair came 0.12 pixel out.

### The solve

11. **Tetera's solve is ported:** each used pair asks that the second tile's place, less the first's, be its shift, **weighted by how sure it is, 1 − 1 / its ratio:** a half at the sure limit and nearer 1 the surer, bounded as Tetera's confidence was, so that no pair, however sure, outweighs the others of its two tiles. The places that miss least, squared and weighted, are found by conjugate gradients, across and down apart. Each group of tiles tied by used pairs is placed **where the stage puts it on average;** a tile with no used pair stays where the stage put it.
12. **A pair is used if it is sure,** its ratio at least `SURE`, 2. It ends **unsure** otherwise, or with no shift.
13. **Huber's weights, then the worst dropped:** a pair that misses by more than 0.5 pixel has its weight cut by 0.5 over its miss, five rounds. Then, while a used pair misses by more than **1.5 pixels,** the one that misses most is **missed,** and the solve runs again. Each pair ends used, with its miss; unsure; or missed, with its miss, and the result keeps every pair.
14. **Why Tetera's, not microscope's:** its matrix is never held, so a scan of thousands of tiles solves in what its pairs take, where microscope's dense normal equations take the square of the tiles in memory and their cube in time; each group lies where the stage puts it, so a long scan's drift isn't pulled back by an anchor's weight, and a group cut off by glass isn't left at the anchor's mercy; and Huber's weights keep one wrong pair's miss on itself, where plain least squares spreads it round its loops below the limit (Tetera's test, ported).

### The blend

15. **Tetera's mosaic is ported:** the places moved by whole pixels so that the least lies at 0, the mosaic as large as every tile's pixels; each tile resampled to its place between its four nearest pixels, and **feathered:** a pixel weighs its distance to its own tile's nearest edge, from a half at an edge pixel. Each mosaic pixel is the weighted mean of the tiles over it, rounded to 8 bits. **Where no tile is, it is white,** as glass in bright field (microscope's), so that a site passed by as glass shows as glass.
16. **The mosaic is a picture of its size, drawn a band of rows at a time,** each on request as rows of RGB: a band's sums take its width times its rows, four floats a pixel. **Its tiles are developed as a band first needs them,** and dropped once the band is past their last row, so bands drawn in order develop each tile once and hold a row of tiles at most (plan R13).
17. **Placement reads each tile once,** in the order of the pairs, and drops it after its last pair (microscope's `place_with`): a snake or a raster holds a row of its tiles and one more.

### Measured

18. **On the laptop's CPU,** the simulator's 4 × 4 scan on the defaults, by `examples/stitch-times.rs`: **1.4 s in all as a preview, registration 30 % of it,** 17 ms a pair; developing 22 ms a tile, through a set or as a preview alike; blending its 4,729 × 3,550 pixels 0.6 s, 44 ms a band of 256 rows; the solve under a tenth of a millisecond. The times are in P4.03's notes. Registration on the CPU is fast enough for M4: the GPU needs no part of it.

## Consequences

- **Gains:**
  - A scan's mosaic is placed by its own content to a fraction of a pixel, on a turned camera too, and shows no tile's vignette nor the optics' dust once its set has a dark and a flat.
  - P4.04 draws any band of any scan's mosaic in memory bounded by its width; P4.05 develops and places each frame as P4.04 does, without registering.
  - Each pair's fate is kept, for P4.04's table of pairs.
- **Costs:**
  - **A turned camera's mosaic lies along the camera's axes,** not the stage's: the slide shows turned, as the live view shows it.
  - **The range is the square's quarter:** a stage off by more than 64 pixels down, at the defaults, leaves its pairs unsure or missed, and its tiles where the stage put them.
  - **A pair whose overlap's middle is glass** is registered up to four times where the stage puts it, a piece at a time, before it is found or said unsure.
  - **Each tile is developed twice,** once to place it and once to draw it.
  - **Where no tile is shows as glass,** in a dark-field scan too.
- **To watch:**
  - a tile of two pairs, at a scan's corner, one of them wrong: the two weigh alike, and the solve may keep the wrong one and drop the other;
  - registration's time on the instrument's frames, should a scan's tiles be larger than the simulator's.

## Alternatives considered

- **microscope's solve:** dense, with each tile held to its stage place at 1/10,000 of a pair's weight. As exact on a grid, but its memory grows as the square of the tiles, and the anchor pulls a long drift back.
- **Pairs at the corners too,** as microscope's: their overlaps are small squares in the tiles' darkest corners, and add little a grid's sides don't.
- **Tetera's correlator,** searched within a radius of the stage on `rustfft`: a new dependency, as ADR-0040 found.
- **A larger square cut at full resolution,** 512 or 1,024: more precise in pixels, and two to fifteen times the time; binned to 256, the simulator's pairs are found to a tenth of a pixel already.
- **Weighting each pair by its peak,** as Tetera and microscope weighed theirs: a narrower range, but not what P3.01 calls how sure a shift is.
- **Weighting each pair by its ratio itself:** unbounded, from 2 to over 100 on the simulator's blobs, so that a wrong pair at 44 outweighed three true ones between 3 and 9, kept its miss on them, and had them dropped instead.
- **The overlap's middle square alone,** as P3.01 takes what it is given: a strip of 560 × 1,200 is registered on its middle 512 rows, and a pair whose tissue lies at the strip's ends is unsure. Synthetic tissue in an ellipse left such pairs unsure that Tetera's whole windows found.
- **The whole overlap through `phase_correlate`,** P3.01's single pass on any size: a strip is padded to the square of its long side, 1,024 for 600 binned rows, an FFT of 24 ms on P3.01's measure against 1.7 ms for a piece's 256, and its window still fades the ends.
- **Black where no tile is,** as Tetera's: true to a dark field, but a bright-field scan's skipped glass would show as holes.
- **Registration on the GPU** (P3.00's Left): the CPU places the simulator's 4 × 4 scan within what a stitch at a scan's end can take.
