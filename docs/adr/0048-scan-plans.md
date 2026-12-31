# ADR-0048: Scan plans

- **Status:** Accepted
- **Date:** 2026-12-31
- **Phase:** P4.01

## Context

- **M4's scans visit sites in four patterns** ([m4.md](../phases/m4.md), P4.01 and P4.02): a snake, a raster, a list of places, and the histo scan's spiral, which follows the sample and passes glass by. At each site the scan needs where to go next, and a z to begin focusing from.
- **OpenFlexure's planners** are written in [P4.01's notes](../notes/P4.01.md), "The behaviour", in this project's own words. microscope ported them in its motors' steps (its ADR-0028, notes P34 and P37); Tetera planned the snake and a list of places in µm, refused a plan of more than 100,000 positions, and checked every position against the travel before the first move (its ADR-0022, notes P3.04b and P4.07a).
- **What is different here:**
  - **The HAL counts µm** (ADR-0005), and the workflows' stage is the server's frame of it (ADR-0015, P1.17): an origin, and each axis the other way where it is inverted.
  - **The mapping's matrix is P3.02's** (ADR-0041): `image_to_stage`, the stage's move that moves the image's content a pixel right or down, the negative of OpenFlexure's sense. A camera may be turned on its mount by any angle and mirrored: Checkpoint C's is turned 30° and mirrored.
  - **A workflow's settings are typed,** serde and JSON Schema within `tetera-core`'s subset, and are its Thing's properties (ADR-0011, ADR-0014).
  - **The planners run beside P4.11** in wave 1, on its first condition: they use `tetera-core`'s units and geometry and the mapping's matrix alone, no device, store or workflow.

## Decision

### A plan

1. **`tetera_wf_scan::plan`, pure:** no device, no store, no workflow and no clock. It depends on `tetera-core`, through the extension API's re-export, and on serde and schemars.
2. **A `Planner`** gives `next()`, a `Next`: a site and the z to begin focusing from, none until it has one to go by. It is told `visited(outcome)`: whether an image was taken, whether focus was found, and the z where the stage was left. It keeps its `visits()`, says why it `ended()`, and gives its `sites()` and how many it has, `planned()`, where it knows them before the first.
   - **The visit is the one `next` gave** (microscope's), so it can't be told of the wrong site. Once it has ended it is told nothing more.
   - **A z that isn't a number is no focus,** so that no estimate is ever one.
3. **A `Site`** is its number from 0 in the order visited, the data API's `Site::index`, and where the stage goes, `at`, in µm in the stage's frame. A grid's has its column and row from 0, a list's its name, the spiral's its place in steps from the start, whole or with a half. Each leaves out of its JSON what it hasn't.
4. **An `End`:** `all_visited`, a grid's and a list's; `range_reached`, `travel_reached`, `surrounded` and `most_sites`, the spiral's. Each says itself in words for the scan's log.

### The step

5. **A `View`** is the frames' width and height and the mapping's matrix for them, as `tetera_calibration::mapping::Mapping` gives them: `setup()`'s width and height, and `image_to_stage_matrix()`.
6. **The step along the image's own axes,** `Step::new(view, overlap)`: across, `image_to_stage · (−(1 − overlap)·w, 0)`, and down, `image_to_stage · (0, −(1 − overlap)·h)`. Each brings to the middle the content that was that far right of it, or below it (ADR-0041's 2). They are vectors on the stage, so that the grid runs right and down in the image for any turn, mirror, stretch or skew: microscope's `Step` kept the stage's axes alone, which holds for quarter turns.
7. **Refused, saying why:** an overlap outside 0 to less than 1, frames of no width or height, a step shorter than a nanometre, steps within a degree of parallel, and numbers that aren't.
8. **Equal steps,** `Step::equal`: both the shorter's length, each in its own direction.

### The planners

9. **A `Grid`, snake or raster:** columns by rows from the start as the first corner, column i of row j at `start + i·across + j·down`; a snake runs every other row back. Every site is made, and checked against the stage's travel, before the first is visited, and a grid has at most `MOST_SITES`, 100,000 (Tetera's). A refusal names how many sites are beyond the travel and the first of them.
10. **`Places`, a list:** 1 to 1,000 named places, each name as a dataset's is, which is only shown (the data API's `check_dataset_name`): 1 to 64 characters, no control characters, neither beginning nor ending with a space; and no two the same. Each place is checked against the travel, its own z too, before the first is visited. A place begins from its own z, else the last focus found, else the z where the scan began (Tetera's).
11. **The `Spiral`,** microscope's `SmartSpiral`, on a lattice of half steps from its start:
    - **its range is µm,** a straight line from its start;
    - **a neighbour beyond the range or the travel is left out, and noted,** so that every site it gives is within both;
    - **its end says what stopped it:** `range_reached` if a neighbour was left out for its range, else `travel_reached` if one was left out for the travel, else `surrounded`; and `most_sites` once it has visited 100,000.
12. **The z to begin from** (microscope's): a grid's is the focused site's fewest moves away, the moves across and down added, the latest of several; the spiral's is the lowest focus within a step across and a step down, else the lowest of the nearest in a straight line.
13. **The spiral's distances are worked from their lattice offsets** and rounded to the nanometre, in its order and in its z, so that sites as far apart on the lattice tie however their places round.

### Settings

14. **Each planner's settings,** at version 1, with `problems()` and `check()` as P3.03's, and their limits in their schemas, within `tetera-core`'s subset, each taking its defaults:
    - **`GridSettings`:** 3 columns by 2 rows, 1 to 100,000 each and 100,000 sites at most, at an overlap of 0.35, from 0.1 to 0.7 (OpenFlexure's);
    - **`HistoSettings`:** an overlap of 0.35, from 0.1 to 0.7; a range of 5,000 µm, from 100 to 100,000; and equal steps off;
    - **`PositionsSettings`:** the places, none by default, which is refused: a list has 1 to 1,000.
15. **Each refuses a name it doesn't know,** as P3.03's do, and so does a `Place`. A workflow's settings take a planner's in whole with `#[serde(flatten)]`, its schema too. Serde gives a flattened struct only its own names, and schemars leaves its refusal out of the workflow's schema, so the workflow's own `#[serde(deny_unknown_fields)]` refuses what neither knows.

## Consequences

- **P4.02's workflows own everything a plan doesn't:** the moves, the side the backlash is taken up from, the background's test, focusing, the frames, the log. They make a `View` from the mapping, a `Travel` from their stage's capabilities in its frame, and give the dataset `planned()`.
- **The spiral's range is in µm,** where OpenFlexure's is in its motors' steps. The default, 5 mm, is a section's reach on a slide, and some 1,700 fields at the simulator's 10×.
- **A turned camera's grid is turned on the stage.** Each site is within the travel; a field's corners may reach a little past it, as a field on the travel's edge does on any camera.
- **The spiral grows to the four neighbours,** as OpenFlexure's does: a piece split by glass wider than a field is imaged on the start's side alone. On the simulator's section, through its own camera, it imaged all 61 fields of a piece that hold more than a quarter of tissue, going round the glass within it; through Checkpoint C's, 48 of another's 75, as a band of glass across that piece cut off the rest.
- **The plan isn't saved.** Its sites, visits and end serialise for the dataset's metadata, from which it can be made again.

## Alternatives considered

- **microscope's step along the stage's axes,** each taking the image's move that moves the stage most along it. At a turn of 30°, the fields of a row would step across the image and down it at once, and their overlaps differ from the setting's. Not taken: the step is along the image's axes for any turn.
- **Sites in the stage's steps,** as microscope's were: the HAL counts µm, and a step is the stage's resolution.
- **A spiral refused up front where its range holds more than 100,000 sites,** as Tetera refused a plan before making it: a histo scan of a small piece at a high magnification would be refused for nothing, as the spiral stops at the sample. It ends at the most instead, saying so.
- **The whole of the spiral's range checked against the travel before the first move:** a start near the travel's edge would be refused though the sample is within it. Its neighbours are left out as it grows, and its end says so.
- **Settings that take any name,** so that a workflow's settings, its Thing's top-level properties, could take a planner's in whole: not needed. Within `#[serde(flatten)]` the planner's settings see only their own names, and the workflow's refuse the rest.
- **Ties within a tolerance** in the spiral's order: a comparison that isn't a total order can't sort. Rounding to the nanometre is one.
