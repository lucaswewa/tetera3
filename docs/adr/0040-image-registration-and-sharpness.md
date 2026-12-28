# ADR-0040: Image registration and sharpness

- **Status:** Accepted
- **Date:** 2026-12-28
- **Phase:** P3.01

## Context

- **M3 measures the instrument by its images** ([m3.md](../phases/m3.md)):
  - the camera–stage mapping (P3.02) and the stage's measurements (P3.05) move the stage, then ask how far the image's content moved, to a fraction of a pixel, and whether that answer can be trusted;
  - autofocus and the smart z-stacks (P3.03) step the focus, and ask which frame is sharpest.
- **Frames come in every format the frame model has** (ADR-0006, ADR-0038), their rows padded: Bayer mosaics of bytes or 16-bit words, from the simulator and pylon's emulator; grey frames, from the Alvium; and RGB, RGBA and planes of floats.
- **Tetera registered by phase correlation** (its P1.18b, `register.rs`): two passes on planes of any size, through `rustfft`, in `f32`. **microscope registered** on its own radix-2 transform, on a square of a power of two cut from the image's middle or shrunk to it (its ADR-0023). **Tetera measured sharpness** four ways on a mosaic's green, binned to 512 across (its P1.16a, `focus.rs`).
- **The workspace has no `rustfft`,** and M3 takes no new dependency (m3.md). P3.01 is CPU only: no kernels.

So four questions: how registration finds a shift, and how it says it is sure; what it reads of each kind of frame; what transform it runs on; and how sharpness is measured, so that P3.03 can compare frames.

## Decision

### Registration is phase correlation in two passes, on a square of a power of two

1. **It reads one grey plane of each image** (`tetera_imaging::register`):
   - a Bayer mosaic's green, each 2 × 2 tile's two greens' mean;
   - a grey image as it is;
   - an RGB or RGBA image's luminance, by Rec. 601's weights, as microscope took it.

   Frames are read in place, row by row, as their format has them. Both images must be of the same size and kind.
2. **Each plane is brought to a square of a power of two,** `Options::size` across, 8 to 1,024. 256 is the default:
   - **`Fit::Bin`,** the default: binned by the largest whole number that leaves its shorter side at least the square, each value its block's mean, then the square cut from its middle. The simulator's 1,600 × 1,200 mosaic is binned by 2 from its 800 × 600 tiles.
   - **`Fit::Cut`:** the square cut from its middle at its own pixels, the most precise and the narrowest.

   A plane smaller than the square takes the largest power of two it holds.
3. **One pass** (`phase_correlate`) works on two grey images of the same size. Each is taken less its mean and laid under a Hann window, so that its edges don't correlate. The cross-power spectrum `F₂ · F₁* / |F₂ · F₁*|` keeps each frequency's phase alone, and is weighted by a raised cosine that falls to 0 at a quarter of a cycle a pixel: beyond, the phases are mostly noise's. A frequency below 10⁻²⁶ of the spectrum's largest is taken as none. There only the transform's rounding is left, at most 10⁻³⁰ of it where measured, and whitened it would weigh as much as the images' content, which was never below 10⁻²⁵. Stripes 8 pixels apart, with nothing at most frequencies, were found 15 pixels down until it was. The inverse transform's peak is the shift:
   - scaled so that two images alike give 1;
   - wrapped past the middle to a negative shift;
   - refined by a parabola through the peak and its neighbours along each axis;
   - the first of equal peaks, so that a flat field's is none.
4. **The second pass** runs over the planes' overlap at the whole pixels the first found, within the square, windowed over its own size and laid in a square of zeros. Content that only one plane shows no longer pulls the fraction. The shift is the first pass's whole pixels and the second's fraction; its peak and ratio are the first's.
5. **The shift is in the images' own pixels:** a mosaic's sites, so a tile counts twice, times the binning. `second(x, y)` shows what `first(x − Shift::x, y − Shift::y)` does.
6. **Its range is a quarter of the square,** each way: 64 of the default square's pixels, so 256 sites, or 61 µm, at the simulator's defaults.

### It says how sure it is

7. **`Shift::ratio` is the peak against the highest of the rest,** beyond 3 pixels of it either way, the surface wrapping round. **`Shift::is_sure` takes a ratio of 2 or more.** Measured on the simulator:

   | Frames | Ratio |
   |---|---|
   | Blobs at its defaults, moved up to a quarter of the square | 4.8 to 92 |
   | Clear glass, its light uneven and vignetted, pairs of frames | 1.0 to 1.22 |
   | Stripes repeating every 8, 16 or 32 pixels | 1.00 |

8. **Registration finds what the image's content did,** and a pattern fixed in the frame, such as the sensor's own, vignetting or dust on the optics, correlates where it lies, at no shift. On a field with nothing else in it, that is what it finds. **Its callers check that the shift follows the move:** P3.02 leaves out a move that registration is unsure of, or that doesn't move as the others do.

### The transform is microscope's radix-2, in the crate

9. **`register::fft` is microscope's radix-2,** ported: bit reversal and butterflies, its twiddles computed once a transform, lengths checked, in `f64`. In two dimensions, its rows run on rayon's pool, the grid is transposed, and its columns run as rows. No `rustfft`.
10. **It is fast enough for M3,** on the laptop's debug build, whose `tetera-imaging` is built at `opt-level = 2`:

    | What | Time |
    |---|---|
    | A transform of 256 × 256, 512 × 512 and 1,024 × 1,024 | 1.7, 5.6 and 24 ms |
    | Two of the simulator's 1,600 × 1,200 frames registered, the default square | 20 ms |
    | The same, a square of 512 | 56 ms |

    A camera streaming at 15 frames a second gives 66 ms a frame. P3.02's mapping and P3.05's measurements register tens of frames, each after a move that takes longer.

### Sharpness is measured four ways, on the green binned to 512 across

11. **Each measure reads the image's green,** binned by the least whole number that leaves it at most 512 across (`focus::GREEN_WIDTH`):
    - a mosaic's greens, as registration reads them;
    - an RGB or RGBA image's green channel;
    - a grey image as it is.

    The rest of each block is left out at the right and the bottom.
12. **The four measures** (`focus::Measure`) are Tetera's, each greatest in focus:
    - Brenner's gradient;
    - the Laplacian's variance;
    - **the normalised variance,** the default: the best overall of those compared by Groen, Young and Ligthart (1985) and by Sun, Duthaler and Nelson (2004), as Tetera's P1.16a found;
    - Tenengrad.

    Each is summed by rows on rayon's pool and added in order, so a frame gives the same value on every run.
13. **A measure compares frames of one camera's setup,** its format, size, binning, exposure and gain, in the image's own counts. It isn't comparable across setups: a measure from bytes isn't one from 12 bits.

## Consequences

- **The mapping, the stage's measurements and autofocus share one reading of every format,** and a new format needs one place changed: `register::plane`.
- **A caller chooses precision or range:** a larger square is more precise in the image's pixels and slower; a cut square is precise and narrow. At the defaults, the simulator's moves are found to 0.02 of the square's pixel, 0.08 sites.
- **A move past a quarter of the square isn't promised:** as the overlap shrinks, the peak sinks into the rest, and the shift is found wrong, and mostly said unsure. Callers keep their moves within it: binned, the square spans most of the field's shorter side, so its quarter is about a quarter of the field's.
- **A field with nothing in it is unsure,** and a fixed pattern can make an empty field look still: the callers' check of the shift against the move (8) is part of the contract.
- **The measures' values mean nothing alone:** P3.03 compares them within one stack, and never against a threshold carried across setups.
- **If a later phase needs registration faster,** on larger squares or on every frame of a stream, the transform is one module to replace: by `rustfft`, a new dependency, or by a kernel on the compute backends (ADR-0017).

## Alternatives considered

- **`rustfft`, as Tetera's,** with planes of any size: faster, and its second pass could take the overlap at its own size. A new dependency, which M3 takes none of, for a speed M3 doesn't need.
- **Tetera's planes of any size, on a mixed-radix transform:** the second pass would take the overlap whole. Laid in a square of zeros instead, it still finds the simulator's moves to 0.02 of a pixel.
- **Cross-correlation without the whitening:** a broader peak, pulled towards the images' strongest content, and no height to compare across pairs.
- **Refining the peak by an upsampled transform** (Guizar-Sicairos and others, 2008): to a hundredth of a pixel, at several times the cost. The need is a tenth.
- **A threshold on the peak's height** rather than its ratio: the height falls as the overlap shrinks, to under a half at a quarter of the square on the simulator, and with how much of the spectrum the content fills, so its threshold would depend on the specimen. The ratio compares each surface with itself.
- **Sharpness on every pixel of the frame:** 64 times the values on a frame of 4,096 × 4,096, each with its own noise, which the binned green averages. Tetera's measures read the binned green.
- **Kernels on the GPU:** P3.01 is CPU only, and the CPU's time is within what M3 needs.
