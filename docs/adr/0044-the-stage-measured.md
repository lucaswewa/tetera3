# ADR-0044: The stage measured

- **Status:** Accepted
- **Date:** 2026-12-28
- **Phase:** P3.05

## Context

- **M3 measures what the stage can do by the image** ([m3.md](../phases/m3.md#p305-the-stage-measured-range-of-motion-recentring-the-z-direction-backlash)): how far it travels along x and y, where its middle is, which way its z goes, and how much it loses turning back. The wizard (P3.09) runs them on a new instrument, before the camera–stage mapping; Settings (P3.12) runs them again; Checkpoint C's steps 1, 4 and 5 need them on the simulator and on grblHAL's.
- **A flexure stage can't tell where its ends are.** Its motors count steps and know nothing of the carriage, which the flexures hold back at the end of its travel while the motors count on. Only the image says so, by no longer following. P3.08's simulator does the same: its end of travel holds the carriage while its motors count on, with no alarm. grblHAL's simulator has no end at all.
- **OpenFlexure's range-of-motion test** and microscope's port of it (its P30, `stage_measure.rs`) find each end by big steps and a check step measured by the image, then back off until it moves again. microscope sized its steps by the camera–stage mapping. The behaviour, in our own words, is in [P3.05's notes](../notes/P3.05.md#the-behaviour).
- **Registration** (P3.01, [ADR-0040](0040-image-registration-and-sharpness.md)) finds a shift up to a quarter of its square, in the frame's own pixels, and says how sure it is. A pattern fixed in the frame correlates at no shift, sure, so a caller checks that a shift follows its move.
- **The mapping** (P3.02) is measured in the same wave, and after the range in the wizard.
- **The stage's frame** (P1.17): workflows drive the stage as the `stage` Thing counts, from the zero `set_zero_position` set, which isn't kept, each axis the way `axis_inverted` says, which is. The stage's backlash compensation is the drive's, along its own axes.
- **[ADR-0039](0039-calibration-what-is-measured-where-it-is-kept-and-who-reads-it.md)** keeps each calibration as a record its workflows write whole, which carries its setup, and has the app, not a workflow, write a device's settings.

So five questions: how the steps are sized without a mapping; how an end is found, and trusted; what bounds the search where nothing ends it; how the backlash and the z direction are measured; and what the record keeps, and when it is stale.

## Decision

### A probe sizes every step, so that no mapping is needed

1. **The probe** (`tetera-wf-stage`'s `probe`) finds how the image moves for a move along an axis: how many of its pixels a µm of the stage is, and which way. It moves the stage a little first, unmeasured, to take up the slack the way it goes. Then it moves by 2 µm, doubled until registration is sure of a shift of at least 8 % of the image's shorter side, or 40 % of registration's reach where that is less. Then moves of that size go on until two in a row agree to 2 %, in size and in way, each halved where registration isn't sure of it: so slack a first move took up, and a move past registration's reach, don't skew it. The last of the two is the scale.
2. **Up the axis first, then down,** each way from where the stage started, as the stage may stand at an end. Neither way shows anything, and the run is refused, saying what each way saw: a view with no detail, or one that only looks still, its shifts sure and nil.
3. **A measured move is at most 80 % of registration's reach** ([`REACH_USE`](../../crates/tetera-wf-stage/src/probe.rs)), which is a quarter of its square in the frame's own pixels (ADR-0040's decision 6). So the check step is 15 % of the image's shorter side where that is within it, as it is on the simulator and on the Alvium; and less on a sensor whose registration reaches less.

### The range is found where the image stops following

4. **The search** follows OpenFlexure's and microscope's, from where the stage stands, x then y, each end from that start:
   - a big step of ten check steps, then a check step measured, while the check step moves the image at least 65 % of itself;
   - then back by check steps, at most 15, until one moves the image more than a tenth of one. The end is where the stage reads after that step, plus the motion it showed: exact whether the stage stops counting at its end or counts on;
   - if none moves it again, the field only looks still: it steps aside and seeks the end again.
5. **What it trusts:** a registration sure, or one that found the move asked for within a fifth of a check step, along the axis and across it. One it doesn't trust is made again once, after focusing where `autofocus` is registered. Still not trusted, the stage steps aside, across the axis, by the image's shorter side, one way, then the other, then twice as far, and so on, and carries on. Ten steps aside for one end, and the run fails, saying where the stage was, with the stage put back.
6. **The parasitic z:** where `autofocus` (P3.03) is registered, it is run by its ID, within the same job, at the start and at each end, and the record keeps how far the focus moved at each. Where it isn't, or fails, the range is measured without it, and a failure is said to the log.

### Limits hold the search where nothing ends it

7. **Each move is held within the stage's travel,** where its capabilities give one, **and within a bound** of where it started, 25 mm each way by default, a setting: as grblHAL's simulator has no end, and a stage with none would otherwise be followed until the sample ran out. Reached, the end is that limit, kept as `travel` or `bound`, not as an end the image found (`image`).

### The backlash is the motion lost turning, and the z direction the user's word

8. **`backlash`,** along x and y, with the stage's compensation off and put back however the run ends:
   - a probe, which sizes a move of 10 % of the image's shorter side, within registration's reach;
   - a turn: moves of that size one way, each registered against the frame before, until one shows at least 90 % of itself in the image. The motion lost is the moves' sum less the image's;
   - a turn up first, which takes up the slack and isn't counted, as its loss depends on where the drive stood; then turns down and up in turn, two each way by default;
   - the median of the turns is the axis's backlash, in µm and in the stage's steps.

   A turn the image can't follow is made again from a fresh field aside, after a turn the other way there that isn't counted, at most ten times. A turn whose moves the image never follows in 20 is refused, as the stage may be against an end of its travel: recentre first. z's backlash isn't measured: the image shows no motion along z but its focus.
9. **`z_direction`** keeps which way the user saw the stage go for a move up, `up` or `down`, given as that run's setting, and what `stage`'s `axis_inverted.z` must be for a move up to go up, from what the `stage` owner's settings say it is now. It moves nothing: the app moves z up through the `stage` Thing, and asks.
10. **`recentre`** moves x and y to the middle of the kept range, z where it is, measuring the range first, by `range_of_motion` run by its ID within the same job, where the record has none of this stage, or when its setting asks. The app then sets the zero there, through `set_zero_position`. None of the four writes the `stage` owner's settings (ADR-0039, 10).

### The record keeps each part, and is stale by its stage

11. **`calibration.stage`,** version 1, is `tetera_calibration::stage::StageCalibration`: the stage it was measured on, and three parts, `range`, `backlash` and `z_direction`, each written whole by its workflow once a run succeeds. Each workflow reads the record just before it writes, and keeps the other parts as they were.
12. **It is stale by its stage, not by the camera's setup.** A record names its stage by its model, its step and the length of each axis's travel. One of another stage is taken as missing (`StageCalibration::load`), and the next run starts it afresh. The range and the backlash are the stage's own, in µm, so another camera setup doesn't make them stale: they keep their setup (ADR-0039's 9) as what they were measured with.
13. **Positions count in the frame they were measured in.** The range keeps each axis's travel as the stage's capabilities gave it then, and whether the axis counted the other way. `Range::in_frame` and `Range::middle` give them as the frame counts now: after `set_zero_position`, the middle is the zero.

## Consequences

- **The range and the backlash can be measured before the mapping,** on any camera, turned or flipped on its mount.
- **An end is found to a check step,** 15 % of the image's shorter side: 43 µm on the simulator's defaults, 18 µm on a 512-site sensor. In fact closer: where the stage read after the step back that moved, plus that step's motion, is exact on the simulator but for registration's error, under a µm. With play in the drive, each end is where the stage reads coming back from it, half the play inside where it reads going to it; the middle is the same either way.
- **P3.09 and P3.12 read the record** through the `settings` Thing's `read` of `calibration.stage`. They tell it stale by comparing its `stage` with the `stage` Thing's `capabilities`: the model, the resolution, and each axis's travel's length. They apply its results with the user's word: `backlash.x.steps` and `y.steps` as `backlash_steps`, `z_direction.inverted` as `axis_inverted.z`, and `set_zero_position` after `recentre`.
- **The arc a flexure stage's carriage swings in** isn't fitted: recentring goes to the middle of the ends. The parasitic z is kept for a phase that wants the arc.
- **On grblHAL's simulator,** with no end, the range found is its travel or the bound, whichever is nearer; and its backlash, of which it has none, is measured as about nothing.

## Alternatives considered

- **The camera–stage mapping for the steps,** as microscope sized them. The mapping is measured in the same wave and after the range in the wizard; a probe needs neither, and holds for a camera turned on its mount.
- **A fixed check step in µm,** set by the user. It would be wrong for every objective but one, and for every camera but one.
- **A single turn each way for the backlash,** as the spec's words have it. Two each way and their median hold against one turn spoiled by a field with too little detail, or by the end of travel.
- **Recentring to the top of the arc,** as OpenFlexure does, from the focus along each axis. The simulator's stage moves in no arc, so nothing could test it, and the ends are what was measured.
- **The workflows setting the stage's `axis_inverted` and `backlash_steps` themselves.** ADR-0039's 10: they would bypass the `stage` Thing, which checks them and holds them in memory.
- **Stale by the camera's setup,** as ADR-0039's 9 has it for the records that depend on the camera. The stage's travel and backlash don't change with the camera's mode, and a range of motion takes minutes to measure again.
