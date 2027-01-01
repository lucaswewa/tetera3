# ADR-0052: Deep zoom: the pyramid and the stitched image

- **Status:** Accepted
- **Date:** 2026-12-31
- **Phase:** P4.04

## Context

- **A scan stitched into a dataset of its own, with its pyramid, for the app's deep zoom** ([m4.md](../phases/m4.md), P4.04). P4.03's library places a scan's tiles and draws their mosaic a band of rows at a time (ADR-0049). P4.11 writes an artifact in parts and serves each part beside it (ADR-0047). P4.00 set out the pyramid: one artifact, `mosaic.dzi`, of kind `Pyramid`, its bytes the DZI descriptor and each tile a part, `mosaic_files/<level>/<column>_<row>.jpeg`.
- **microscope and Tetera each wrote a stitched picture,** both the owner's, MIT:
  - **microscope** (its ADR-0030, notes P38 and P39): `dzi.rs` wrote a DZI of 256-pixel tiles without overlap, as JPEG at quality 90. It wrote a band of tile rows at a time, each level halved into the next as its rows came. Its overview was the largest level at most 2,048 pixels on its longer side, and its thumbnail at most 320. `stitch.rs` was a Thing that stitched a scan into files beside it.
  - **Tetera** (its ADR-0032, notes P3.02e, P3.03a and P3.03b): a stitch workflow given the scan and a name, the scan's with ", stitched" after it. Placing took 40 % of its progress. It wrote its own pyramid, which no viewer reads, and tables of tiles and pairs.
- **What is different here:**
  - The tiles are P4.03's, developed through the scan's calibration set.
  - The pyramid is one artifact in parts in the store, not files.
  - The workflow is a process (ADR-0047's category), run from a card or by a scan as it ends.
  - The stitched image is a dataset of its own.

## Decision

### The pyramid

1. **DZI, as Deep Zoom and OpenSeadragon read it.** The levels run from 0, one pixel, to the top, ⌈log₂ of the longer side⌉, the mosaic itself. Level L is the mosaic halved top − L times, rounding up each time: ⌈w / 2^(top − L)⌉ × ⌈h / 2^(top − L)⌉.
2. **Tiles of 254 pixels, with an overlap of 1.** Each tile holds its own 254 × 254, and one pixel more of each neighbour it has, so a tile inside a level is 256 × 256. Tile (c, r) spans from c·254, less 1 if c > 0, to (c + 1)·254 + 1 or the level's width, whichever is less; and the same down.
   - **Why not microscope's 256 without overlap:** OpenSeadragon draws each tile scaled to its place, and at a zoom between levels, tiles that don't overlap show hairline seams. An overlap of a pixel hides them.
   - 254 and 1 are Deep Zoom's and libvips' defaults, and a tile inside a level is then 16 of JPEG's blocks each way.
3. **JPEG at quality 90** (microscope's), 4:2:0, by `tetera-jpeg`: 8-bit sRGB, as the mosaic is.
4. **The names:**
   - the descriptor `mosaic.dzi`'s folder is `mosaic_files`, its name less its extension with `_files` after it;
   - each tile is `mosaic_files/<level>/<column>_<row>.jpeg`, as a viewer given `…/artifacts/mosaic.dzi` asks for it (ADR-0047);
   - the descriptor is `<Image xmlns="http://schemas.microsoft.com/deepzoom/2008" Format="jpeg" Overlap="1" TileSize="254"><Size Width=".." Height=".."/></Image>`.
5. **Each level is the one above halved:** each pixel is the mean of the two by two it covers, or of those there are at the right and bottom edges, rounded to the nearest, a half up (microscope's).

### Written a band at a time

6. **The mosaic is drawn into the pyramid 64 rows at a time** (P4.03's `Mosaic::band`). Each level keeps the rows it has been given and not yet done with:
   - once it has every row a tile row needs, that row's tiles are cut, encoded side by side, and given to the artifact in order;
   - its rows go to the level below in pairs, halved, as they come, and the last odd row alone at the end;
   - a row is dropped once no tile row to come, nor the halving, needs it.
7. **Memory is bounded by the mosaic's width, not its height.** A level holds at most a tile row, its overlaps and a band, T + 2·O + B − 1 rows. The levels below each hold half the width of the one above, so all of them hold less than twice the top's: at most 2 × 3 bytes × the width × (T + 2·O + B), 1,920 bytes a pixel of its width at the defaults, 7.1 MB for a mosaic 3,675 pixels wide. The band's own sums take 16 bytes a pixel of it (ADR-0049, 16).
   - Measured on mosaics 3,615 pixels wide, 14 × 4 and 14 × 40 tiles of 300 × 200: the writer held 4.4 MB and 5.8 MB at most, of pictures of 7.7 MB and 74 MB.
8. **Tiles are encoded in parallel within a tile row, and given in order.** So a pyramid is the same, byte for byte, however high its bands are.

### The overview and the thumbnail

9. **The overview is the largest level at most 2,048 pixels on its longer side** (microscope's), kept whole as the levels are written, as `overview.jpg` at quality 90.
10. **The thumbnail is the overview fitted into 320 pixels** (microscope's side), at quality 80, a capture's (P1.24), as the dataset's thumbnail.

### The workflow `stitch`

11. **A process** (ADR-0047's `Category::Process`) **holding no lock** (`LockUse::OptOut`): it moves, lights and captures nothing, so it runs beside a scan.
12. **Its settings, at version 1,** refusing any it doesn't know:
    - `dataset`: the scan, as a card's action gives it;
    - `correlation`: whether each tile's place is refined by correlation, on by default. Off, each tile lies where the stage put it, and no pair is measured;
    - `name`: the stitched image's name, by default the scan's with ", stitched" after it (Tetera's), the scan's cut so that the whole fits a dataset's 64 characters.
13. **Given a stitched image it made,** a result of `stitch`'s, it stitches that image's scan again. Anything else that isn't a scan is refused, by its kind.
14. **A run:**
    - it reads the scan and develops each tile through the set the scan names (ADR-0049);
    - it places the tiles (`placement::place`), or takes the stage's places with correlation off;
    - then it begins the stitched image and draws the mosaic into its pyramid.

    Placing takes the first 40 % of its progress (Tetera's), and drawing the rest, by rows. It is cancelled between bands, and between a band's tiles.
15. **The stitched image is a result whose source is the scan,** so deleting the scan deletes it (ADR-0010's rule). It is made by `stitch`, its pixel size is the scan's, and it has no shape, as it has no frames.
    - **Its metadata:** the settings, the scan, the size, the levels, the tile size, the overlap and the quality, whether it was correlated, the pairs used, unsure and missed, and the calibration set.
    - **Its artifacts:** `mosaic.dzi` in parts, `overview.jpg`, the thumbnail, `tiles.csv` and `pairs.csv`.
16. **The tables are CSV,** as the project's tables are:
    - **tiles:** `tile`, `frame`, `site`, `stage_x_um`, `stage_y_um`, then `x_px` and `y_px`, where the tile lies in the mosaic, by its top-left pixel. Then `stage_x_px` and `stage_y_px`, where the stage put it, with the two sets' means matched, and `from_stage_x_px` and `from_stage_y_px`, the difference;
    - **pairs:** `first`, `second`, `shift_x_px`, `shift_y_px`, `ratio`, `peak`, `fate` (`used`, `unsure` or `missed`) and `miss_px`. A cell with no value is empty.
17. **A run that fails once its image is begun abandons it, saying why.** An artifact's parts leave nothing unless they are whole (ADR-0047), so an incomplete stitched image never holds half a pyramid: one that failed while it was drawn holds none.
18. **Its result** (`Stitched`) gives:
    - the image, the scan, the size, the levels and the pyramid's tiles;
    - the scan's tiles stitched, whether they were correlated, and the pairs used, unsure and missed;
    - the set, what the development said, and the seconds it took.

    Its summary says the same in words.

### The card

19. **`tetera.stitched`,** "Stitched image", with the icon `panorama`, for results made by `stitch`:
    - **its fields:** the pixel size, when it was stitched, how long it took, and its size on disk;
    - **its viewer:** `DeepZoom { artifact: "mosaic.dzi" }`;
    - **its downloads:** the overview first, and everything as a ZIP;
    - **its action:** **Stitch again**, `stitch`'s `run`.
20. **The card doesn't show the mosaic's size:** a card's size field reads the dataset's shape, and a stitched image has none. The size is in its metadata, its result and its descriptor.

### The seed's pyramid

21. **The kit's seed writes a stitched image's pyramid the way `stitch` writes one,** with the same writer and pictures (`dzi::Writer`, `stitched::attach_pictures`). Its picture is the seed's slide of cells, of the size it is given, up to 16,384 pixels each way, for P4.09's end-to-end tests.

## Consequences

- **Gains:**
  - The app's deep zoom reads any stitched image through the data routes, with no route of its own.
  - A pyramid's memory is bounded by the mosaic's width, and the same pyramid comes whatever the bands.
  - A failed stitch leaves no half pyramid.
- **Costs:**
  - **Each tile is developed twice,** once to place it and once to draw it (ADR-0049).
  - **The overview is held whole** while the pyramid is written: up to 12.6 MB, 2,048 pixels square.
  - **The card shows no mosaic size.**
  - **A stitched image goes into its run's project,** `default` unless the run names one, not necessarily its scan's.
  - **Stitch again takes the card's dataset as `settings.dataset`,** as a workflow Thing's `run` takes its settings, and refuses anything else (`RunInput`). The Gallery gives every action `{dataset}` alike until P4.09 gives it where the action's input takes it. Until then, **Stitch again** from the Gallery is refused (P4.04's notes, Left).
- **To watch:**
  - A mosaic far wider than the simulator's. At 100,000 pixels wide, the writer would hold up to 192 MB, and a band's sums 100 MB. Narrower bands would then be worth having.

## Alternatives considered

- **microscope's 256-pixel tiles without overlap:** seams in OpenSeadragon at zooms between levels.
- **PNG tiles:** lossless, but several times larger, for thousands of tiles a scan.
- **A tile an artifact:** thousands of artifacts in a dataset's list. Parts exist for this (ADR-0047).
- **The pyramid written once the mosaic is drawn whole:** memory of the mosaic's whole height.
- **Tetera's own pyramid:** no viewer reads it. OpenSeadragon reads DZI, as microscope's viewer did, which P4.09 ports.
- **Tables as JSON:** CSV opens in a spreadsheet, as the project's other tables do.
- **The instrument lock:** `stitch` holds no device.
