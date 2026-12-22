# ADR-0005: Units, coordinates and the clock

- **Status:** Accepted
- **Date:** 2026-12-21
- **Phase:** P0.02

## Context

Every crate in Tetera3 speaks lengths, positions and times, and most of them wait for something: a stage to arrive, an exposure to end, a frame to be due. In Tetera and microscope, most of the tests that failed by chance involved time ([lessons-learned.md](../lessons-learned.md), lesson 5), and WSL's clocks made it worse (R11). The camera–stage mapping is an affine map from the image's pixels to the stage's micrometres, and mixing the two up is an easy mistake that the compiler can catch. These types are in `tetera-core`, below every other crate, so changing them later reaches the whole workspace.

## Decision

- **Units.** A length is `Um`, micrometres in an `f64`. A time is a `std::time::Duration`. At the API's edge, lengths are µm and times are ms, as `f64`; the conversions (`duration_from_ms`, `duration_ms`, serde's `units::ms`) live in one place and refuse negative, infinite and NaN values.
- **Coordinates.** Points and vectors carry their space in their type: `Point2<Pixels>` and `Point2<Micrometres>` (`PointPx`, `PointUm`) don't mix. An `Affine2<From, To>` maps one space to another, with its inverse, composition and determinant. A map whose determinant is below `1e-12` has no inverse. Pixel rectangles are `Rect`, in whole pixels; a stage position is `StagePos`, XYZ in µm. In JSON, a point is `{x, y}` and a map its six coefficients; the space shows only in the schema's name, such as `AffinePxToUm`.
- **IDs** are `Id<T>`, a UUID v7 typed by what it names, which sorts by creation within a process.
- **Errors** are one `Error`, with an `ErrorKind` that callers and status codes act on, a message, a chain of context, and a source. The kind is `non_exhaustive`, so kinds can be added without breaking callers.
- **Time.** There are three types:
  - `MonoTime`, nanoseconds since the clock started, for ordering and intervals;
  - `UtcTime`, nanoseconds since 1970, read and written as RFC 3339 (`2026-12-21T12:00:00.25Z`);
  - `Timestamp`, both read together, and `Timestamp::utc_at` to reckon UTC at another monotonic time, such as an exposure's end.
- **The clock.** All time comes from a `Clock`, of which a process has one, shared as `Arc<dyn Clock>`:
  - `now()`, the monotonic time; `utc()`, the wall clock's time, which can jump when the system's time is set, so only records use it; `stamp()`, both;
  - `wait_until(deadline, &Cancel)`, which returns the time it woke at, or `Cancelled` as soon as its token is cancelled from any thread. A cancelled token wins, even over a deadline already passed. `wait_for(d, &Cancel)` waits from now.
- **`Cancel`** is a shared token: `cancel()`, `is_cancelled()`, and `on_cancel(wake)` for a clock's waits, which must wake when it is cancelled.
- **`SystemClock`** uses `Instant`, on QueryPerformanceCounter, and `SystemTime`. Only `tetera-core` reads them. `xtask`'s clock rule refuses `Instant::now` and `SystemTime::now` anywhere else, and the wall clock's reader is private to the crate.
- **`ManualClock`** moves only when a test or the simulator tells it to, and no real time passes in it. `advance(d)` wakes the waiters it passes one at a time, in order of their deadlines, and in order of arrival for equal deadlines. It moves the clock to each deadline, wakes that waiter, and waits until its wait has returned before going on, so when `advance` returns, each waiter it passed has returned with its own deadline. It returns those deadlines in the order it woke them. `waiting()` and `wait_for_waiters(n, at_most)` let a test advance only once its waiters are waiting.
- **No drift check.** Tetera's check of the wall clock against its mapping existed for WSL (R11). On Windows the wall clock is read directly, and nothing measures with it.

## Consequences

- A test drives every wait with `ManualClock`: no sleeps, and each step's waiters are known to have woken when `advance` returns.
- `ManualClock` orders when waits *return*, not what the woken threads do afterwards. A woken thread runs alongside the next one woken, so a test that needs one thread's reaction before the next wake advances one deadline at a time. A simulator that needs each device's reaction before the next device wakes builds that on the same trait.
- Mixing pixels with micrometres, or a calibration map with its inverse, is a compile error.
- Cancellation here has no reason attached. P0.12's job token adds its reason on top of `Cancel`, so that a job's waits on the clock are cancellable.
- Times from two clocks don't compare. Everything in a process shares one clock, which the server makes.
