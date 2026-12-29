# ADR-0046: The ISP

- **Status:** Accepted
- **Date:** 2026-12-28
- **Phase:** P3.07

## Context

- **The live view's colour made true** ([m3.md](../phases/m3.md), P3.07): a white balance and a colour matrix from calibration, and denoising, after P3.06's dark and flat, in the order a camera's ISP has them.
- **ADR-0045 settled the sets and the steps:**
  - a camera setup's set, its versions and its parts, each run making the next version, a part taken out with `take_out`;
  - the ISP following the camera, `Isp::now`, and a step correcting a frame where the current set fits it, or passing it through;
  - the steps put into P1.14's preview recipe by `Isp::preview`, none of them the live view's choice, so that no frame is corrected twice.
- **Tetera's ISP** ran crop or bin, dark, flat, demosaicing, the resize, then the white balance and its colour matrix as one 3 × 3 matrix, then levels and the curve. Its calibration took the white balance from a chart's white patch, green held at 1, and then the colour matrix, 3 × 3 or root-polynomial, from the same chart: the stage at each patch in turn, by the chart's layout from its middle, each patch less its dark and divided by its flat. Its denoising was a temporal mean over the raw mosaic, reset as the stage moved, and a bilateral filter, both in integers so that the CUDA kernels agreed exactly.
- **What is different here:**
  - **The spec's order:** the white balance on the mosaic, before demosaicing, as a camera's ISP has it, and the colour matrix after demosaicing, before the resize.
  - **The white balance is its own run,** on an empty view, as the spec asks, before the chart's.
  - **No objective on the simulated server.** It has no turret, so no pixel size is known at the sample. Nor has Checkpoint C's Alvium.
  - **Denoising is the live view's node** (P2.24, ADR-0034): one image in, one image out, after the resize, chosen with its parameters, and off unless chosen.
  - **A step gets no metadata** (ADR-0045): a temporal mean can't see the stage in its frames.

## Decision

### The set's colour part

1. **Two parts, each its own,** added to P3.06's sets:
   - the white balance: each colour's gain, red's, green's and blue's;
   - the colour matrix, 3 × 3, with the white balance it was fitted on.

   Each run of `white_balance` or `colour_matrix` makes the set's next version, the other parts kept. Each is taken out with its workflow's `take_out`, and its correction turns off. The other part stays on.
2. **A gain is above 0 and finite,** and a matrix's entries finite. The store refuses others, saying which.

### `white_balance`

3. **For a colour camera.** A grey camera's run is refused, saying it has no colours to balance. So is a camera set to balance its own colours frame by frame.
4. **On an empty view, lit:** where the instrument has a light, a channel of it is on. The exposure is set as the flat sets it (ADR-0045, 20), the brightest colour of the whole view within 45 to 80 % of full scale, and no more than 0.1 % saturated.
5. **Each colour's rate from two exposures,** the one found and about half of it: the slope of its mean between them. A slope needs no dark and no black level, which the HAL doesn't say.
6. **The gains:** the brightest colour's rate over each colour's. So the brightest has a gain of 1, and no colour is gained down below its own full scale. A gain of 16 or more is refused: "the empty view's blue is 4 % of its brightest colour's light", with what to change.
7. **Judged** on a new frame at the exposure found: each colour's level, less its offset, white-balanced, in the report.

### `colour_matrix`

8. **For a colour camera, on a stage, after the white balance.** Without a stage, or without a white balance in the set, the run is refused, saying what to do first.
9. **The chart's layout, in µm:** columns, rows, the pitch, and each patch's reference, red, green and blue, linear sRGB. The simulator's chart by default: 6 × 4 patches 180 µm apart, P3.08's references. Its white is its brightest grey.
10. **The walk:** the run starts with the chart's middle in the view's middle. Patch (i, j) is then at `((i − (columns − 1)/2) · pitch, (j − (rows − 1)/2) · pitch)` from where it started, rounded to the stage's resolution. The view's middle is the stage's place, so no mapping is needed. The stage goes back where it started, whatever happens, and the camera is set back as it was found.
11. **Each patch is measured over a square about the view's middle:** 80 µm across, through the objective in place's pixel size. Where no objective is known to be in place, as on the simulated server, the square is the middle quarter of the view's smaller side.
12. **The exposure and the offsets on the white patch,** as `white_balance` takes them: its brightest colour within 45 to 80 %, and each colour's offset from two exposures.
13. **The fit:**
    - each patch's colour is its frames' mean less the offsets;
    - it is gained by the set's white balance;
    - it is scaled so that the white's mean is its reference's;
    - the matrix is the least-squares fit of those colours to the references.

    Its rows sum to about 1, so it keeps the white balance's grey grey.
14. **Judged by ΔE00** to each patch's reference, with the white balance alone and with the matrix, in the report. Where the matrix leaves the patches more than 5 from their references on average, the run is refused: "centre the chart's middle in the view, its first patch towards the stage's least x and y, check its layout and references". A matrix the ISP can't hold is refused the same way.

### The steps

15. **The order in the preview** (`Isp::preview`):

    | Camera | Before demosaicing | After it, before the resize |
    |---|---|---|
    | Bayer | dark, flat, white balance, on the mosaic's sites | colour matrix |
    | RGB | dark, flat, white balance, colour matrix, on the image | |
    | Grey | dark, flat | |

16. **Three nodes, each live and stateful,** each with its CPU step and its CUDA twin, bit for bit:
    - `tetera.isp.white_balance`, on a raw mosaic, each site by its colour;
    - `tetera.isp.white_balance_image` and `tetera.isp.colour_matrix`, on RGB images of bytes or words. Each is told the bits its samples carry, and gives the frame `uncorrected` too.

    So none is the live view's choice, as none of P3.06's is (ADR-0045, 13). A grey image passes through.
17. **The arithmetic, in integers** (`tetera-imaging`'s `colour`, `tetera-compute`'s `isp` kernels):
    - a gain in 1/4096ths, `(v · g + 2048) >> 12`, clamped to full scale;
    - a matrix's entries in 1/16384ths, within 64 each way, each colour's sum in 64 bits, `(Σ + 8192) >> 14`, clamped to 0 and full scale.
18. **A part applies whatever the frame's size:** it has no master, so a zoomed preview is balanced and corrected too, unlike its dark and flat.

### Denoising

19. **Two nodes, each the live view's choice,** with its parameters, each live and stateful, with its CUDA twin, bit for bit. Neither runs unless chosen, and the ISP has no setting for them:
    - **`tetera.isp.temporal_mean`:** the exact mean of the last `window` frames, 4 by default, from 1 to 64, rounded. Its sums are 32-bit, so 64 frames of words can't overflow.
    - **`tetera.isp.bilateral`:** each pixel's neighbours within twice the spatial σ, 1 pixel by default, at most 3.5. Each is weighed by its distance and by its difference, against the range σ, 2 % of full scale by default. An RGB pixel's difference is `(|ΔR| + 2 |ΔG| + |ΔB|) / 4`. The weights come from fixed-point tables, the edges are mirrored, and the sum is rounded.
20. **The bilateral filter's full scale** is the bits its node is told its samples carry. Else it is the camera's, while the ISP is attached to it, as the live view's image is in the camera's own scale. Else it is all its samples' bits.
21. **The temporal mean starts again** when what it averages would change:
    - a frame of another size or kind, or on another device;
    - the camera set otherwise (`Isp::now`);
    - the stage starting or ending a move, coming back, or seen at a new place.

    While the stage is seen moving, each frame passes through as it came. A step isn't told when its frame was exposed, though: the frames in flight as a move ends, exposed before it but run after, go into the window.
22. **The ISP follows the stage** as it follows the camera: it subscribes to its events once attached, and `Isp::stage` says how often it was seen to change and whether it is still. A step asks the stage nothing as a frame comes.

## Consequences

- **Gains:**
  - The live view's colour is true on the simulator with its crosstalk on, through the server: every patch of the chart within ΔE00 3 of its reference.
  - Each part turns on and off by the set alone, from the next frame.
  - The chart is walked without a mapping, and measured without an objective where none is known.
  - Denoising costs nothing until chosen, and a temporal mean starts again as the view moves.
- **Costs:**
  - **The colour matrix is fitted on the white balance of its run.** A white balance taken again leaves the matrix fitted on the old one. The record keeps the gains it was fitted on, so a later phase can say so, or refit.
  - **A chart turned on the stage, or mirrored,** is refused by its ΔE, not corrected: the walk takes the stage's axes as the chart's.
  - **The middle quarter of the view** may reach past a small patch at a low magnification. The run is then refused by its ΔE, and an objective in place sets the square in µm.
  - **The temporal mean holds `window` frames,** 64 words a sample at most, on the host or the device.
  - **Two exposures for each offset:** a run takes twice the frames a dark-based one would.
  - **The frames in flight as a move ends** go into the temporal mean's window, as many as the pipeline holds then: on a loaded machine, one exposed before the move began. The view shows them faintly until the window has passed them.
- **To watch:**
  - the matrix and a white balance taken after it, as above;
  - whether the colour matrix should take a chart's mount angle, from P3.02's mapping, once it is in;
  - the bilateral filter's range on a real camera's noise, which the default's 2 % of full scale may not suit;
  - a frame's exposure time given to a node, so that the temporal mean could start from the first frame exposed after the stage stopped.

## Alternatives considered

- **The white balance and the matrix as one matrix after the resize,** as Tetera had them: the spec puts the white balance on the mosaic, where a camera's ISP has it, and the matrix before the resize, on the frame's own pixels.
- **Green's gain held at 1,** as Tetera held it: a colour brighter than green would be gained below 1, so that a full-scale site would no longer reach full scale.
- **The offsets from the set's dark:** the dark is of the camera's own exposure, and the run's isn't. Two exposures need no dark at all, and no black level.
- **A root-polynomial matrix,** as Tetera could fit: the spec's matrix is 3 × 3, and the ISP's step is linear.
- **The patches through the camera–stage mapping:** P3.02's, and not among P3.07's uses. The stage alone reaches the patches, as the spec says.
- **The chart's turn found from its patches:** a refusal says what to change, and the mapping will know the turn.
- **Denoising as an ISP setting,** on for every frame: the spec makes each a node the live view chooses, so that it costs nothing until chosen.
- **The temporal mean on the raw mosaic,** as Tetera's: the live view's node takes an image after the resize, which is cheaper too, a preview's pixels rather than the frame's.
