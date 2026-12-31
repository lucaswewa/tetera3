# ADR-0045: Darks, flats and calibration sets

- **Status:** Accepted
- **Date:** 2026-12-28
- **Phase:** P3.06
- **Amended:** 2026-12-30, by P3.14. The flat takes a third place, along y, and each sample is the mean of the places that agree with the brightest, so that the slide's dust stays only where every place has a speck (decisions 21 and 22, the consequences and the alternatives)

## Context

- **What the sensor adds and what the optics shade** come out of every frame of the live view, once measured ([m3.md](../phases/m3.md), P3.06):
  - a master dark, the sensor's offset, its dark current and its hot pixels, for each exposure and gain the camera is used at;
  - a master flat, the light's unevenness, the vignetting and the dust on the optics, from an empty, lit view.
- **ADR-0039 settled where they are kept:**
  - in calibration sets, one for each camera setup (`tetera-calibration`'s `Setup`);
  - the masters as files in the data root's `calibration\<set>\<version>\`, and the index as the record `calibration.sets`, written after the files;
  - the ISP reading the current set as its steps run, and passing a frame through where nothing fits it, so that no correction fails a frame.
- **P3.00's seam** puts the ISP's steps into P1.14's preview recipe, `Isp::preview(recipe, shape)`, for the server's recipe and the `preview` Thing's alike, with or without a node in the live view (ADR-0034).
- **Tetera measured both,** in its ADR-0023 and that ADR's amendment for its real camera (P5.04a):
  - a dark checked dark by its first frame, less the camera's black level;
  - a flat whose brightest colour is 40 to 80 % of full scale, with no more than 0.1 % of it saturated;
  - a flat at two places on the slide, so that dust on the slide doesn't stay in it.

  Its ISP applied them by the frame's own metadata, its exposure and gain.
- **What is different here:**
  - **A step gets a frame without its metadata.** The node API gives a step its values, and a frame's `FrameMeta`, its exposure and gain among them, doesn't reach it.
  - **The HAL says no black level.** A dark's offset is measured, never assumed, and a light reaching the sensor has to be seen some other way than as a frame brighter than its black level.
  - **The instrument may have no light to switch.** The simulated server has none: its camera images in its own light. Nor has Checkpoint C's Alvium (`configs/allied-vision-alvium.toml`): it is covered by hand for its darks, after its flat.
  - **P3.09's wizard runs the flat first,** in `camera_calibration`, then `dark`, with the light off.
  - **Two places can keep the slide's dust** where a speck at each overlaps the other's in the image. Checkpoint C's run met one, the empty view 15.5 % bright there ([P3.11](../notes/P3.11.md)), and P3.14 adds a third place.

## Decision

### The sets

1. **A set is a camera setup's,** as ADR-0039 has it: the camera, its mode, format, binning and region, the frame's size, and the objective in place. Its parts are the darks, a library by exposure and gain, and one flat. P3.07 adds the colour.
2. **Each run of `dark` or `flat` makes the set's next version,** numbered from 1:
   - The parts it didn't measure are kept from the version before, their files where they were measured.
   - The current version is the newest, and a version never changes once written.
   - Earlier versions are kept to the number the run's settings say (`versions_kept`, 10 by default). The earliest go first, and their files go once no version kept names them.
3. **A part is taken out** of the current set by running its workflow with `take_out`. That makes a version without the part, and turns its correction off.
4. **At open, a part whose file is missing,** or isn't the size its record says, is taken out of the sets as read. `Calibrations::recovered` and the log say why. The index is left as it is until the next run writes it.

### The masters, kept raw

5. **A master dark is its frames' mean,** rounded, at one exposure and gain. The dark the steps apply is the set's of the camera's gain, and of its exposure within 2 %, the nearest first (Tetera's `DarkLibrary`).
6. **A master flat is kept as its frames' mean, raw,** with its exposure and gain, not less its dark:
   - **Its dark is linked:** the set's dark of the flat's exposure and gain.
   - **Where the set has none,** the flat waits for one. Its correction is off until a run of `dark` takes it, as `dark` takes a waiting flat's exposure besides the camera's own.

   So a flat can be taken before its darks, as the wizard and a camera covered by hand both take them, and corrects nothing until its dark is taken.
7. **The flat's gains are made once, on the host,** from the flat less its dark:
   - **Each site's gain is its colour's mean over its own value,** in 1/4096ths, held to `u16`.
   - **A colour** is each of a mosaic's four sites in its tile, or each channel of an image.
   - **A site under 5 % of its colour's mean,** a dead one, keeps a gain of 1.

### What a step corrects

8. **The ISP follows the camera.** The server attaches it, `Isp::attach`, to the devices it made:
   - **It reads the camera's settings once,** and its turret's objective. It then follows their events: a configuration as the camera says it, the camera read again where a feature set or its reconnection may have changed it, and the objective as the turret turns.
   - **`Isp::now`** is what a step chooses by: the camera's setup, exposure and gain.
   - **A step asks nothing of the camera as a frame comes.** Until the ISP is attached, every frame passes through.
9. **A step corrects a frame where the current set fits it:**
   - the current version of the setup's set, as each frame comes, so that a master taken applies from the next frame;
   - the master the camera's exposure and gain choose, whose raster is the frame's.

   Otherwise the frame passes through as it came:
   - a frame of another size, as a zoomed preview's region is, until the setup knows the region's offset (P3.06's notes, Left);
   - a set without the part, or a flat whose dark isn't taken;
   - a master that can't be read or applied. That one is said once, and its frames pass through until the set changes.
10. **While the exposure changes,** frames in flight at the old exposure reach the step after the camera's event has. They are corrected by the new exposure's dark, or pass through where it has none, for a frame or two. In a live view that is a flicker at most. A capture is never corrected (ADR-0039): it stays raw, and its metadata keeps its own exposure.

### The steps in the recipe

11. **The steps go in before the frame is binned or resized,** at full resolution, where the masters' rasters are: the dark first, then the flat. A mosaic's go before `bin`, on its sites. A grey or RGB image's go before `fit`. For a format the preview doesn't show, none goes in.
12. **Four nodes, each live and stateful,** each with its CPU step and its CUDA twin, bit for bit:
    - `tetera.isp.dark` and `tetera.isp.flat` on a raw mosaic;
    - `tetera.isp.dark_image` and `tetera.isp.flat_image` on grey and RGB, bytes or words. The flat's is told the bits its samples carry, so that it clamps to the camera's full scale.

    A frame on a GPU that isn't CUDA goes through the host and back.
13. **No frame is corrected twice.** P2.24's live view runs a node with one image input that gives one image (`ports` in `tetera-api-media`'s `live.rs`), so none of the four is the live view's choice:
    - the mosaic nodes take a raw mosaic, not an image;
    - the image nodes give two images: the frame corrected, and the frame `uncorrected`.

    The preview's recipe has their steps already.
14. **The arithmetic** is `tetera-imaging`'s `correct`, and `tetera-compute`'s `correct` kernels its twins:
    - the dark subtracted, clamped at zero;
    - the flat's gain multiplied in, rounded halves up, and clamped to full scale.

### `dark`

15. **The light is off.** A channel of the instrument's light that is on refuses the run: "switch it off".
16. **A dark must be dark, by two exposures.** There is no black level to measure a dark against, so the light is seen by how the frames brighten with the exposure:
    - 2 frames are taken at the camera's shortest exposure, and 2 at the run's longest dark: as far apart as the camera allows. Where the longest dark is under twice the shortest exposure, at 4 times the shortest instead.
    - The rate between them, times the longest exposure, is the share of full scale that light would add to the longest dark. Over 1 %, the run is refused: "switch the light off, or cover the camera".
    - The sensor's dark current brightens frames too, by far less: 0.5 e⁻ a second on the simulator.
17. **The exposures and gains:**
    - the camera's own;
    - each exposure the settings list, at each gain they list;
    - a waiting flat's.

    Each is checked against the camera's range, and averaged over 16 frames by default.
18. **Each master's report:** its mean, spread and median, the sensor's offset as measured; σ, the interquartile range over 1.349; and its hot pixels, 10 σ above the median, the first thousand placed.

### `flat`

19. **The light is on.** Where the instrument has a light, and every channel of it is off, the run is refused.
20. **The exposure** is the camera's own where the brightest colour is 40 to 80 % of full scale, less its dark where the set has one of that exposure:
    - Otherwise it is set towards 60 %, frame by frame, within the camera's range.
    - A sensor is linear below full scale, so the line through two frames below 95 % sets the next exposure. It also says where the camera's longest exposure would leave the level. A light too dim for it is refused at once, without waiting out the longest.
    - A frame above 95 % gives an eighth of its exposure, as it says nothing of how far over the light is.
    - A light too bright at the camera's shortest exposure is refused, and so is a field more than 0.1 % saturated.
21. **Three places, by the stage** (Tetera's P5.04a had two; P3.14 adds the third):
    - **The frames are averaged** where the slide is, again with the stage moving the slide 1 mm along x, and again 1 mm along y. Each place is moved to from the first and back, the other way where the stage can't go that way.
    - **A place's distance of 0 leaves it out** (`second_place_um`, `third_place_um`): 0 for the third gives two places, as P3.06 took them, and 0 for both, one. Settings kept before the third place read as they were, with the third at its default.
    - **Each sample's neighbourhood is compared:** the 5 × 5 samples of its own colour around it, each over its colour's mean at its place. The master takes the mean of the samples at the places whose neighbourhoods are within 3 % of the brightest place's, as dust only darkens. Where every place agrees, that is all of them. Where they don't, it is those the slide's dust left clear.
    - **So a speck of the slide stays only where every place has one,** as the optics' dust does. Where specks at two places overlap in the image, both are darker, and two places kept the brighter, still dark. Unless the third place has a speck at that point too, it is the brightest there, and the master takes it.
    - **Of two places, this is P3.06's rule to the bit:** their mean where they agree, and the brighter's sample where they don't.
    - **Refused** if more than 5 % of the field moved ("take the specimen out of the view, or clean the slide"), then if a colour changed by more than 5 % between any two places ("the light changed"). A sample moved where not every place agreed. Moved comes first, as a specimen in the view changes the colours' means too.
    - **With no stage,** the one place, and the run says that dust on the slide stays in it.
    - **The third place is along y,** across the second's move, so that the three places don't lie on a line. A scratch or a fibre along x, or a slide's edge, stays where it was in the image when the slide moves along x, and moves out when it moves along y. Each axis travels one place's distance from the first, no more.
    - **Why the mean of the places that agree, and not the brightest place's sample alone:** where a speck shades one place of three, the master takes the two others' frames, 32, not one place's 16: its noise there is 1.2 times what it is elsewhere, of 48 frames, not 1.7 times. It is anchored on the brightest place, as dust only darkens, and it is one rule for two places and three.
22. **The flat is not defocused,** as Tetera's was. The places take the slide's dust out, and a defocus would blur the optics' dust, which the flat must keep.
23. **Judged where it applies at once,** its dark the set's already: a new frame less its dark, with the flat and without, each colour's worst 32-pixel cell against its mean, in the report. It is judged before it is recorded, so that a run that fails leaves the set as it was (ADR-0039).

## Consequences

- **Gains:**
  - A master taken applies from the next frame of the live view, with or without a node in it, and the frames are corrected on the GPU where they are.
  - A dark taken with the light on is refused, whether or not the instrument drives the light.
  - A flat can be taken before its darks, as the wizard takes them and as a camera covered by hand must.
  - The flat leaves the slide's dust out, and keeps the optics', even where specks at two of its places overlap in the image. With two places, the simulator's dust at Checkpoint C's 20 specks a mm² has such a pair, leaving a 32-pixel cell 4 % bright or more, about once in 5 mm² of the slide, so about one flat in 40 at a place chosen at random. With three, a spot needs a speck at the same point of the image at every place.
  - A broken or missing master turns its correction off, and says why. It never stops the live view.
- **Costs:**
  - **A step corrects by the camera as it is set, not by the frame's own metadata.** For a frame or two after the exposure changes, a frame gets the new exposure's dark.
  - **A zoomed preview's region passes through** uncorrected. So does a camera set with a region, unless its masters were taken with the same region.
  - **A flat takes 48 frames by default,** and the stage moves four times: half as long again as with two places. Through the server on the simulator, on the debug build and the CPU, a flat took 19 to 21 s with three places and 13 to 14 s with two, in two runs of P3.14's kit test.
  - **More of the field moves with three places,** as a sample moved wherever any place has a speck: 2.2 % at three against 1.4 % at two in P3.14's kit test. So a dusty slide is refused sooner than with two.
  - **About 4 MB for each master** of the simulator's full frame, 10 MB of the Alvium's. Ten versions are kept, with files shared between versions where a part didn't change.
  - **A flat whose exposure the darks don't have waits for `dark`,** even when darks were taken just before it. `dark` then takes its exposure.
- **To watch:**
  - whether the frame's metadata should reach a step (a contract change to the node API), so that a dark follows each frame's own exposure;
  - whether the setup should carry the region's offset, so that a zoomed preview is corrected from the full frame's masters;
  - darks ageing faster than flats, on the real camera;
  - 16 frames leaving about 1 % noise in a flat's red and blue sites, which corrected frames inherit (Tetera's P5.04a);
  - a stage held at its end of travel, as the simulator holds its carriage without refusing the move: the place falls short of its distance, and where the first place is at that end, it is the first again and adds nothing. The flat is then of two places, and keeps a spot where specks at them overlap, as two places did. A stage that refuses the move goes the other way.

## Alternatives considered

- **The flat kept less its dark,** as Tetera kept it: it needs the dark taken first, and the wizard takes the flat first. A camera with no light to switch must be covered after the flat is taken, not before.
- **The dark taken at the flat's own run,** with the light switched off within it: impossible beside a light the instrument doesn't drive, the simulated server's and the Alvium's.
- **A dark judged against a black level:** the HAL says none, and P2's cameras set theirs differently. Tetera's real camera had 0, and the simulator 100 counts.
- **The frame's metadata through the step:** the node API's values carry none, and it is frozen (plan §7.5). A contract phase could add it later.
- **Masters for each region:** a dark and flat for every zoom, taken again and again. The region's offset in the setup would let a full frame's masters serve every region.
- **The image nodes with one output,** as other nodes have: the live view could then choose one, and correct a frame twice.
- **One place, defocused,** as Tetera's before P5.04a: dust on the slide blurs but doesn't go, and the optics' dust blurs with it.
- **Two places,** as Tetera's P5.04a and P3.06 took it: where specks at the two overlap in the image, both places are darker and the brighter is still dark, so the spot stays (P3.11).
- **The brightest place's sample alone** where the places differ: where one place of three has a speck, it takes one place's 16 frames, not the two others' 32, so the master's noise there is 1.7 times what it is elsewhere. Of two places it is the same rule.
- **The median of three places:** dark where two places are, the overlap's case itself.
- **The third place along x,** 2 mm from the first or 1 mm the other way: a scratch or a fibre along x stays where the second place left it in the image, and the stage needs twice the travel along x.
- **Four places or more:** more frames and moves, for a spot that three places keep only where a speck lies at the same point of the image at each.
