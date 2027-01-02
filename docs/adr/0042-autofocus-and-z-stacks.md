# ADR-0042: Autofocus and z-stacks

- **Status:** Accepted
- **Date:** 2026-12-28
- **Phase:** P3.03
- **Amended:** 2027-01-02, by P4.10, after Checkpoint D. Point 2: a sweep's pace is timed taking frames as the sweep takes them, each measured before the next, so that a measure slower than a frame slows the stage rather than thinning its curve; and a sweep that sees too few of its frames is swept again, paced by what it saw, up to three sweeps a pass, after which the pass finds no focus (5), so that a pass sweeps for at most 21 times its first sweep's time, and a cancel ends a sweep at once (10). Its output gives each sweep (6).

## Context

- **M3 needs the stage brought into focus** ([m3.md](../phases/m3.md)): the Control tab's `a` (P3.10), the parasitic z P3.05 measures, and M4's scans at each field. The OpenFlexure Microscope focuses two ways, by a sweep while frames stream and by a loop of sweeps, and takes smart z-stacks that climb through z until a plane is in focus. P3.03's notes say what it does, in our own words.
- **microscope ported both,** on its own stage and camera (`autofocus.rs`, `stack.rs`, its ADR-0022 and ADR-0037): the coarse focus as a curve's centroid, a window's rise of 3 % as the least that is a peak, and a smart stack's judging and keeping. **Tetera** searched by steps, coarse then fine, the fine focus the vertex of a parabola through the top of the curve's logarithm (its P1.16a, `focus.rs`).
- **This workspace stamps every frame** with when its exposure began, its exposure and its rows' line time (ADR-0006), on the clock the stage's readings are on. The HAL's stage moves at a speed it is given and says when it is still. P3.01 measures sharpness four ways, comparable only within one camera's setup (ADR-0040).
- **The simulator focuses at z = 0** through Mitutoyo's 10× NA 0.28, a depth of field of 7.9 µm. The normalised variance, P3.01's default, falls only 2 % within ±2 µm of the focus there: a broad top that a step search can't place to better than a step without a fit.

So five questions: how a sweep's frames are put against z; how the focus is found from them; what a run does when it fails; what each stack records; and when a smart stack tries again.

## Decision

### Autofocus searches twice, coarsely through its range and finely about the coarse focus

1. **Its range is centred on where the stage stands:** `range_um`, 120 µm by default, half below and half above, coarse samples `step_um` apart, 4 µm. The fine pass reaches `fine_range_um`, 24 µm, centred on the coarse focus, `fine_step_um` apart, 1 µm, within the range. Every pass begins from `take_up_um`, 10 µm, below its first position, so that the stage's play is taken up the same way each time, and the stage reaches the focus from below too. A search that would reach beyond the stage's z travel, its take-up and a sweep's step past the top with it, is refused before it moves.
2. **Fast, the default, sweeps:** the stage moves up through the pass at a steady speed, a step for each frame as the sweep takes them, while the camera streams, and each frame it takes is measured before it looks for the next, the newest since (9). Frames come at the camera's frame time, or more slowly where they are lost, as when they can't be made as fast, and a sweep takes fewer still where measuring one takes longer than a frame: before the stage moves, the search times frames taken so, each read, the stage read and the frame measured, the middle of three intervals between four frames' exposures, never shorter than the frame time. A sweep that sees fewer than half the frames it planned, one a step, or fewer than three, as when frames slow once the pace was timed, is swept again, as many times more slowly as it planned more frames than it saw, from twice to four times: up to three sweeps a pass, each pass beginning at the pace timed before the search. A pass's sweeps then take at most 21 times its first's: the first takes the pace timed for each of its steps and one more, as it goes a step past the top; the second at most four times as long, and the third sixteen. The default coarse pass of 30 steps sweeps for at most 651 frames of the pace timed, and the fine pass of 24 for 525, beside the stage's moves back to each sweep's start at its fastest; a cancel ends any of them at once, halting the stage where it is (10). The pass's samples are its last sweep's, and a pass whose last sweep still sees too few finds no focus (5). It goes on a step past the pass's top, as a frame comes only after it was exposed and one that comes once the stage has stopped is left out (8), and keeps the frames up to the top. Where the camera doesn't stream, it searches by steps instead, and its result says so.
3. **Looping steps,** Tetera's search: a still frame at each position, the first exposed wholly after the stage was seen still.
4. **The coarse focus is the curve's centroid** (microscope's ADR-0037): of the samples above the curve's half-height, each weighted by how far above it. **The fine focus is the vertex** of a parabola through the top of the fine curve's logarithm, Tetera's, so that a broad top is placed between samples. It is kept within the range.
5. **No focus,** said why, is a coarse curve that rose by less than 3 % (microscope's), or whose sharpest sample is at either end of the range, where the focus may lie beyond it, or a pass whose sweeps kept seeing too few frames (2). The run fails as `NotFound`, and the stage goes back where it started, from below.
6. **Its output** is the focus `z_um`, where the stage is left, its start, the mode it searched by, the coarse curve's rise, every sample, z and sharpness, by pass, and each sweep, its pass, the frames it planned and saw, and its pace. P3.05 reads `z_um`.

### A sweep's frames are put where the stage was as each was exposed

7. **A frame's time is the middle of its middle row's exposure:** its first row's start, half its exposure, and half its rows' line times. Its sharpness is its rows' together, so that is where the stage stood for it on the whole.
8. **The stage is read as each frame comes,** on the frames' clock. Between two readings it is taken to have moved along a straight line, as a stage sweeping at a steady speed does. A frame seen after the last reading that found the stage moving is left out, as the stage stopped somewhere after it.
9. **A frame is the newest exposed since the last one,** so a frame that comes late is never counted twice, and one lost is a sample fewer.

### A run that fails puts the stage back, unless a halt stopped it

10. **Any failure and a cancel** put the stage back where the run found it, from below: on a cancel token of the put-back's own, after halting a move under way. What went wrong putting it back goes to the log, and the run's own error is what it ends with.
11. **A move that stops short of its target,** as the stage Thing's halt stops one, without cancelling the job, fails the run with a hardware error that says so, and leaves the stage where it stopped: the user stopped it there. A run within another that stopped short is known by its error, and the outer leaves the stage too.

### The basic stack writes each plane as it is taken

12. **`z_stack`'s planes** are `planes` of them, 9, `step_um` apart, 2 µm, starting where the stage stands, centred on it (the default), or ending there. The first is reached from below; each is taken still.
13. **Its dataset** is a stack, begun with its first frame, each frame recorded with the stage where it stood and `Place::plane(index, offset)`, its height above the planes' middle. A stack stopped part-way is kept, marked incomplete, with the planes it took. The stage goes back where it started.

### The smart stack climbs and judges as microscope's does, and keeps the plane nearest the parabola's peak

14. **Its attempt** starts five steps and half its window below where the stage stands, and climbs a step at a time, a still frame at each. Each window of the latest `window` planes, 9, is judged by microscope's rules: three planes need the middle sharpest; a rise under 3 % is noise; a peak in the window's first two places is below it, in its last two above; a window that turns more than once isn't trusted. A peak below fails the attempt; one above climbs on, up to 15 planes beyond the window.
15. **A failed attempt** sends the stage back to its first plane, and autofocus runs there, as its settings are kept: the next attempt starts below the focus it finds. Autofocus finding nothing ends the stack. Three attempts at most.
16. **The plane in focus is the one nearest the peak** of the attempt's curve, the vertex of a parabola through its top's logarithm, the spec's parabola, where microscope's is the one nearest the curve's centroid: within half a step of the peak, either way. It takes more planes above until it has `planes` of them, 1, centred on it.
17. **Frames are copied out of the preview's pool** as they are taken, each with its record, and only those it may keep are held: the window, and below it as many as it keeps either side of the focus. Once it ends, the planes kept are written into a stack, the attempts in its metadata. The stage goes to the focus, from below.
18. **Without a focus** the stage goes back where it started, and the run fails as `NotFound`, saving nothing; with `save_on_failure`, it keeps the planes about the sharpest, as many as it held either side of it, microscope's, and succeeds saying it found none.

## Consequences

- **Fast autofocus sweeps for 3.7 s** at the defaults on the simulator's 15 frames a second: 124 µm at 60 µm/s, then 25 µm at 15 µm/s, each pass and the focus reached from below at the stage's fastest. The stage goes 4 µm past the range's top on the way, and four frames are timed first, 0.2 s. Where frames come more slowly, as the simulator rendering on the CPU makes them, at a second or so each, the sweeps slow to match, a frame a step still: a minute and a half. The stepped search takes a move and a still frame at each of its 56 positions.
- **A measure slower than a frame slows the sweep too** (P4.10): on the debug server on the processor, beside the app, sweeps paced by the frames alone saw 16, 9 or 3 of their 30 frames, the rest passed over, and the fewest found its sharpest at the range's end. Paced taking frames as it takes them, a sweep sees about its frames where they come at one rate. One that still sees too few is swept again, three sweeps taking at most 21 times the first's time: as when other work takes the processor during it, or on the simulator, on the processor, whose frames far from focus seem to come more slowly than those near it, where the pace is timed. There, in the six end-to-end runs since each pass began at the pace timed, a timelapse's first coarse sweeps saw 7 to 25 of their 30 frames, and those that saw under 15 were swept again, then seeing 36 to 49. Each point's frame came 13.4 to 35.1 s after the timelapse's start or its last frame, its search and the frame: 23.4 to 35.1 s where the coarse pass was swept again. The baseline's searches alone took 14.0 to 20.9 s there, and 4.6 to 5.0 s on the graphics card.
- **A sweep's accuracy is the stage's and the stamps':** on the simulator, each frame's z is within 0.4 µm of where the stage truly was. A camera whose stamps are estimated (ADR-0038) is placed as well as its estimate.
- **The focus is the measure's:** a slide whose sharpest layer isn't its middle focuses on that layer. Measures are compared within one search, never across setups.
- **The range is the user's to fit:** a focus beyond it isn't found, nor one within half a step of its end, or up to a whole step in a sweep, whose frames fall where the stream puts them. 120 µm covers a slide put back on the stage by hand at the 10×; a 100× needs a smaller range and step.
- **A halt is honoured,** at the cost of a run that fails where the stage was stopped.
- **A shutdown is a cancel too:** the job service waits for each job's thread as it stops, so a run under way puts the stage back first. That takes a second or two, or gives up after a minute on a stage that doesn't answer. The workflow API doesn't say why a job was cancelled, so a run can't tell a shutdown from a user's cancel.
- **M4's scans run `smart_stack` at each field,** each field its own stack dataset. A scan that wants its fields' planes in its own dataset will need the stack's frames given back, or written for it.

## Alternatives considered

- **OpenFlexure's frame timing,** a sweep's frames spread evenly between its move's two ends: each frame's own stamp and the stage's readings place it where the stage was, and a stage that speeds up and slows down at the ends doesn't skew it.
- **OpenFlexure's looping autofocus,** sweeps re-centred on their sharpest, up to ten: the spec asks for steps, coarse to fine, and Tetera's stepped search is that, with its tests.
- **The sharpest sample as the focus,** OpenFlexure's: within half a step at best, and the normalised variance's broad top makes its sharpest sample noise's choice.
- **The centroid for the fine focus and the smart stack's plane too,** microscope's: it places a broad peak's middle from samples some way apart, which is why the coarse pass takes it. The fine pass's samples are close about the top, and the spec asks for a parabola: one through the logarithm of the top, Tetera's, is exact on a Gaussian's, between samples.
- **Leaving the stage where a failure finds it:** the spec puts it back, and a scan that goes on from a stage left out of focus goes on badly. A halt is the exception, as it is the user's.
- **Writing a smart stack's planes as they are taken:** an attempt that fails would leave planes that aren't the stack's. Kept in memory instead, they are 9 frames at the defaults, and 13 keeping 9 planes.
- **Previews and thumbnails for the stacks,** as `capture` makes: the JPEG encoder isn't in P3.03's Uses, and the Gallery shows a stack without them. Left for a later phase.
