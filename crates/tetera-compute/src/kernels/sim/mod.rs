//! The simulator's kernels (P1.22, ADR-0016): the H&E specimen's rendering and the
//! calibration targets' (P3.08), the frame's defocus and light, and the sensor's noise and
//! mosaic, on a CUDA device. Ported from Tetera's `he.cu`, `target.cu`, `field.cu` and
//! `sensor.cu`, with its `noise.cuh`, and the Rust that launched them from Tetera's `he.rs`,
//! `field.rs` and `sensor.rs`.
//!
//! Each kernel is the twin of `tetera-sim-sample`'s or `tetera-sim-camera`'s CPU code, in its
//! order of operations, compiled without fused multiply-adds: the blurs agree with the CPU's
//! bit for bit, and the rest within the last bits of CUDA's transcendental functions. The
//! twin tests are in those crates' `gpu` modules, which depend on this one, and
//! [`Sim::broken`] builds each kernel with a fault of its own, for those tests to see caught.
//!
//! - [`Sim`], made once for a device, holds the four modules, a stream of its own and a VRAM
//!   budget, [`USER`]'s.
//! - [`Sim::he_tile`] draws a tile of the H&E model, as [`HeSection`] and [`HeTile`] say.
//! - [`Sim::target_tile`] draws a tile of a calibration target, as [`TargetTile`] says.
//! - [`Sim::frame`] gives a [`Frame`]: the field's optical density, a depth group at a time,
//!   then its light, then the sensor's exposure of it.
//!
//! Every call returns once its result is on the host: nothing it queues is left running. What
//! doesn't fit in the budget's room is refused with `None`, for the CPU to draw.

use crate::CudaBackend;
use crate::budget::{Budget, Grant};
use crate::cuda::hardware;
use crate::kernels::{Header, KernelSource};
use cudarc::driver::{
    CudaFunction, CudaSlice, CudaStream, DeviceRepr, DriverError, LaunchConfig, PushKernelArg,
    ValidAsZeroBits,
};
use std::fmt;
use std::sync::Arc;
use tetera_core::{Error, Result};

/// The header every module includes.
const HEADERS: &[Header] = &[Header {
    name: "sim.cuh",
    source: include_str!("sim.cuh"),
}];

/// NVRTC's options for the build broken on purpose: each kernel's `TETERA_BROKEN` fault.
const FAULTS: &[&str] = &["-DTETERA_BROKEN"];

/// A module of the simulator's kernels, as they are, or broken on purpose.
const fn module(
    name: &'static str,
    source: &'static str,
    options: &'static [&'static str],
) -> KernelSource {
    KernelSource {
        name,
        source,
        headers: HEADERS,
        options,
    }
}

/// A build of the simulator's kernels: their four modules.
#[derive(Debug)]
struct Build {
    he: KernelSource,
    targets: KernelSource,
    field: KernelSource,
    sensor: KernelSource,
}

/// The simulator's kernels, as they are.
static SOUND: Build = Build {
    he: module("sim-he", include_str!("he.cu"), &[]),
    targets: module("sim-targets", include_str!("targets.cu"), &[]),
    field: module("sim-field", include_str!("field.cu"), &[]),
    sensor: module("sim-sensor", include_str!("sensor.cu"), &[]),
};

/// The simulator's kernels, each with the fault its source marks `TETERA_BROKEN`.
static BROKEN: Build = Build {
    he: module("sim-he-broken", include_str!("he.cu"), FAULTS),
    targets: module("sim-targets-broken", include_str!("targets.cu"), FAULTS),
    field: module("sim-field-broken", include_str!("field.cu"), FAULTS),
    sensor: module("sim-sensor-broken", include_str!("sensor.cu"), FAULTS),
};

/// The numbers the simulator's kernels give `name`: a `#define`'s value, or a
/// `__constant__` array's values, as their sources spell them, without a `f` or `u` suffix.
/// None if no kernel defines it. For the twin tests, which hold the kernels' constants to
/// their CPU twins' on any machine, a GPU or none.
pub fn defined(name: &str) -> Option<Vec<&'static str>> {
    let sources = [
        HEADERS[0].source,
        SOUND.he.source,
        SOUND.targets.source,
        SOUND.field.source,
        SOUND.sensor.source,
    ];
    let number = |t: &'static str| t.trim().trim_end_matches(['f', 'u', 'U']);
    for line in sources.iter().flat_map(|s| s.lines()) {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("#define ") {
            let mut words = rest.split_whitespace();
            if words.next() == Some(name) {
                return Some(words.next().into_iter().map(number).collect());
            }
        } else if let Some(rest) = line.strip_prefix("__constant__ ") {
            // `__constant__ float NAME[N] = {a, b, c};`
            let Some((declared, values)) = rest.split_once('=') else {
                continue;
            };
            let named = declared.split_whitespace().nth(1).unwrap_or_default();
            if named.split('[').next() == Some(name) {
                let inner = values.trim().trim_start_matches('{').trim_end_matches("};");
                return Some(inner.split(',').map(number).collect());
            }
        }
    }
    None
}

/// Whose VRAM the simulator's is, in the device's budgets.
pub const USER: &str = "simulator";

/// The VRAM the simulator reserves: 1 GiB, enough for a full frame, a moving one's grid of
/// 32 megapixels and the tiles drawn meanwhile.
pub const BUDGET: u64 = 1 << 30;

/// The most pixels a tile, a frame or a plane may have: 2²⁵, as a specimen's view.
pub const MOST_PIXELS: u64 = 1 << 25;

/// The most cells a tile's grid of nuclei or red cells may have.
pub const MOST_CELLS: u64 = 1 << 24;

/// The most pieces a section is in.
pub const MOST_PIECES: usize = 4;

/// A section of the H&E model and its stain, as `tetera-sim-sample`'s `HeSample` holds them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeSection {
    /// Its seed, folded to 32 bits, as the hashes take it.
    pub seed: u32,
    /// Its thickness, µm, doubled where it is folded.
    pub thickness: f32,
    /// Whether it lies folded in places.
    pub folds: bool,
    /// Its pieces, each its middle's x and y and its half-widths along them, µm; the first
    /// `pieces` of them. None, for a section over the whole slide.
    pub piece: [[f64; 4]; MOST_PIECES],
    /// How many pieces it is in: up to [`MOST_PIECES`].
    pub pieces: usize,
    /// The stain's factors: haematoxylin, eosin and nuclei.
    pub stain: [f32; 3],
}

/// A grid of cells of a tile, each a nucleus's or a red cell's, as the CPU's `Cells` lays
/// them out: every cell the tile's points lie in, and one more around.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellGrid {
    /// Its first cell, across and down.
    pub first: (i32, i32),
    /// Its cells across.
    pub columns: i32,
    /// Its cells down.
    pub rows: i32,
}

impl CellGrid {
    /// Its cells.
    pub fn cells(&self) -> u64 {
        u64::try_from(self.columns).unwrap_or(0) * u64::try_from(self.rows).unwrap_or(0)
    }
}

/// A tile of the H&E model to draw: a patch of a level's pixels, each placed by its index on
/// the level, averaging `points × points` points, summed over its depths.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeTile {
    /// The level's pixel, µm.
    pub pixel: f64,
    /// Its first pixel's place on the level: column, row.
    pub first: (i64, i64),
    /// Its pixels: across, down.
    pub size: (u32, u32),
    /// The points a side each pixel averages: 1 to 4.
    pub points: u32,
    /// The depths it sums, µm above the section's lower face; none for the whole section.
    pub depth: Option<(f32, f32)>,
    /// The nuclei's grid.
    pub nuclei: CellGrid,
    /// The red cells' grid.
    pub red_cells: CellGrid,
}

impl HeTile {
    /// Whether it is one to draw: some pixels and at most [`MOST_PIXELS`], a pixel of a
    /// positive size, 1 to 4 points, finite depths, and grids of some cells, at most
    /// [`MOST_CELLS`] each.
    pub fn check(&self) -> Result<()> {
        let (w, h) = self.size;
        let pixels = u64::from(w) * u64::from(h);
        let grid = |g: &CellGrid| g.columns > 0 && g.rows > 0 && g.cells() <= MOST_CELLS;
        let depth = self
            .depth
            .is_none_or(|(a, b)| a.is_finite() && b.is_finite());
        if pixels == 0
            || pixels > MOST_PIXELS
            || !(self.pixel.is_finite() && self.pixel > 0.0)
            || !(1..=4).contains(&self.points)
            || !depth
            || !grid(&self.nuclei)
            || !grid(&self.red_cells)
        {
            return Err(Error::invalid_argument(format!(
                "an H&E tile of {w} × {h} pixels of {} µm, {} points a side, depth {:?}, \
                 grids {:?} and {:?}: some pixels and at most {MOST_PIXELS}, 1 to 4 points, \
                 and grids of some cells, at most {MOST_CELLS}",
                self.pixel, self.points, self.depth, self.nuclei, self.red_cells
            )));
        }
        Ok(())
    }

    /// The VRAM it takes: its pixels' transmittance and its grids' cells.
    pub fn bytes(&self) -> u64 {
        let pixels = u64::from(self.size.0) * u64::from(self.size.1);
        pixels * PIXEL + self.nuclei.cells() * NUCLEUS + self.red_cells.cells() * RED_CELL
    }
}

/// Which calibration target a tile is of: `tetera-sim-sample`'s `targets`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetKind {
    /// A stage micrometer: chrome lines along x and y.
    Micrometer,
    /// A colour chart of patches.
    ColourChart,
}

/// The patches a colour chart has: six across, four down.
pub const CHART_PATCHES: usize = 24;

/// A tile of a calibration target to draw: a patch of a level's pixels, each placed by its
/// index on the level, the target's transmittance at its middle blurred by its own width.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TargetTile {
    /// Which target.
    pub kind: TargetKind,
    /// Its centre on the slide, µm.
    pub centre: (f64, f64),
    /// The chart's patches' transmittance in red, green and blue, row by row from the least
    /// y, each row from the least x: the colour chart's, unused by the micrometer.
    pub chart: [[f32; 3]; CHART_PATCHES],
    /// The level's pixel, µm.
    pub pixel: f64,
    /// Its first pixel's place on the level: column, row.
    pub first: (i64, i64),
    /// Its pixels: across, down.
    pub size: (u32, u32),
    /// The blur its pixels' own width adds, a Gaussian's σ, µm.
    pub sigma: f32,
    /// The share of the target's depth the tile takes, 0 to 1: the power its transmittance
    /// is raised to.
    pub share: f32,
}

impl TargetTile {
    /// Whether it is one to draw: some pixels and at most [`MOST_PIXELS`], a pixel and a blur
    /// of positive sizes, a share from 0 to 1, a centre and a chart of numbers.
    pub fn check(&self) -> Result<()> {
        let (w, h) = self.size;
        let pixels = u64::from(w) * u64::from(h);
        let finite = self.centre.0.is_finite()
            && self.centre.1.is_finite()
            && self.chart.iter().flatten().all(|t| t.is_finite());
        if pixels == 0
            || pixels > MOST_PIXELS
            || !(self.pixel.is_finite() && self.pixel > 0.0)
            || !(self.sigma.is_finite() && self.sigma > 0.0)
            || !(0.0..=1.0).contains(&self.share)
            || !finite
        {
            return Err(Error::invalid_argument(format!(
                "a {:?} tile of {w} × {h} pixels of {} µm, blurred by {} µm, a share of {}, \
                 centred at {:?}: some pixels and at most {MOST_PIXELS}, a pixel and a blur \
                 above 0, a share from 0 to 1, and numbers throughout",
                self.kind, self.pixel, self.sigma, self.share, self.centre
            )));
        }
        Ok(())
    }

    /// The VRAM it takes: its pixels' transmittance.
    pub fn bytes(&self) -> u64 {
        u64::from(self.size.0) * u64::from(self.size.1) * PIXEL
    }
}

/// A pixel of a plane: red, green and blue, three `f32`s.
const PIXEL: u64 = 12;
/// A nucleus's cell on the device: the kernel's `Nucleus`, six words.
const NUCLEUS: u64 = 48;
/// A red cell's on the device: the kernel's `RedCell`, three words.
const RED_CELL: u64 = 24;

/// How a plane is blurred: not at all, by a Gaussian's weights along the rows and then the
/// columns, or by three box blurs of these radii, each along the rows and then the columns.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Blur<'a> {
    /// Not blurred.
    None,
    /// Each pixel the sum of the weights times the pixels about it, the middle weight its
    /// own, held at the edges: `tetera-sim-camera`'s `optics::gaussian` gives them.
    Gaussian(&'a [f32]),
    /// A running box blur of each radius in turn, each edge repeating its outermost pixel.
    Boxes([u32; 3]),
}

/// How a level weighs a pixel at its height: `tetera-sim-camera`'s `levels::weight`, its hat
/// 1 at `level` and 0 a step away.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Weight {
    /// The level's height, µm.
    pub level: f32,
    /// The levels per µm.
    pub inv_step: f32,
    /// Whether it is the lowest, held at 1 below.
    pub lowest: bool,
    /// Whether it is the highest, held at 1 above.
    pub highest: bool,
}

/// One level of a depth group: its blur, and how it weighs each pixel, if it is one of
/// several.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Level<'a> {
    /// Its blur.
    pub blur: Blur<'a>,
    /// Its weight at each pixel's height; none for a flat specimen's one level, which weighs
    /// every pixel 1.
    pub weight: Option<Weight>,
}

/// The path each pixel of a padded frame averages as the stage moves, or where it looks as
/// the camera is turned on its mount, through the grid the specimen drew wider:
/// `tetera-sim-camera`'s `field.rs`, moving or turned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Path {
    /// Where the padded frame's first pixel's corner looks on the slide, µm.
    pub corner: (f64, f64),
    /// A column's step on the slide, µm, each way: the frame's pixel along x, unturned.
    pub across: (f64, f64),
    /// A row's step on the slide, µm, each way: the frame's pixel along y, unturned.
    pub down: (f64, f64),
    /// The grid's first pixel's corner, µm.
    pub origin: (f64, f64),
    /// The grid's pixel, µm.
    pub grid_pixel: f64,
    /// The grid's pixels, across and down.
    pub grid: (u32, u32),
    /// The stage's velocity, µm a second, each way.
    pub velocity: (f64, f64),
    /// Each row's exposure, s.
    pub exposure: f64,
    /// From one row's start to the next's, s.
    pub line_time: f64,
    /// The padded frame's margin, pixels: its frame row 0 is its row `margin`.
    pub margin: u32,
    /// The samples each pixel averages along its path: 1 to 16.
    pub samples: u32,
}

/// The light a depth group lets through, on the padded frame: drawn there, or a grid to
/// average along each pixel's path as the stage moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Through<'a> {
    /// The padded frame's pixels, row by row.
    Still(&'a [[f32; 3]]),
    /// The grid's pixels, row by row, and the path through them.
    Moving(&'a [[f32; 3]], Path),
}

/// The most specks of dust on the optics a frame's light takes.
pub const MOST_SPECKS: usize = 16;

/// A speck of dust on the optics, fixed on the sensor: `tetera-sim-camera`'s `dust::Speck`, a
/// Gaussian shadow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Speck {
    /// Its middle on the sensor, sites from its first site's corner, across and down.
    pub centre: (f32, f32),
    /// Its radius, the shadow's σ, sites.
    pub radius: f32,
    /// How much of the light it stops at its middle, 0 to 1.
    pub depth: f32,
}

/// The light over the frame: `tetera-sim-camera`'s `Light::at`, at each pixel's place on the
/// whole sensor, in the shadow of the dust on the optics.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lighting<'a> {
    /// The irradiance through glass at the field's middle.
    pub intensity: f32,
    /// Its colour, red, green and blue, as a blackbody's relative to green.
    pub warmth: [f32; 3],
    /// How uneven the field is.
    pub unevenness: f32,
    /// How much darker its corners are.
    pub vignetting: f32,
    /// The frame's first pixel's first site on the sensor.
    pub first: (u32, u32),
    /// Sites to a frame pixel, each way.
    pub binning: u32,
    /// The sensor's sites, across and down.
    pub sensor: (u32, u32),
    /// The dust on the optics: [`MOST_SPECKS`] specks at most.
    pub dust: &'a [Speck],
}

/// A sensor's fixed pattern, as `tetera-sim-camera`'s `FixedPattern` holds it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fixed {
    /// Each site's offset, a Gaussian's σ, electrons.
    pub offset: f32,
    /// Each site's response, a Gaussian's σ about 1.
    pub response: f32,
    /// The share of its sites that are hot.
    pub hot_fraction: f32,
    /// A hot site's dark current, electrons a second.
    pub hot_dark_current: f32,
}

/// The sensor, the exposure and the frame, as `tetera-sim-camera`'s `sensor::expose` takes
/// them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Readout {
    /// Quantum efficiency in red, green and blue.
    pub quantum_efficiency: [f32; 3],
    /// The full well, electrons.
    pub full_well: f32,
    /// Read noise, electrons rms.
    pub read_noise: f32,
    /// Dark current, electrons a second.
    pub dark_current: f32,
    /// The black level, 12-bit counts.
    pub black_level: f32,
    /// Electrons a 12-bit count at a gain of 1.
    pub electrons_per_count: f32,
    /// The fixed pattern; none where every site is alike.
    pub fixed: Option<Fixed>,
    /// Each colour of the mosaic's row of the light's red, green and blue it sees.
    pub crosstalk: [[f32; 3]; 3],
    /// The exposure, ms, as `Duration::as_secs_f32` × 1000.
    pub ms: f32,
    /// The gain.
    pub gain: f32,
    /// Significant bits: 8, 12 or 16.
    pub bits: u8,
    /// Sites to a pixel, across and down.
    pub binning: (u32, u32),
    /// How many of them a pixel's value is the mean of: 1 for a sum.
    pub averaged: u32,
    /// Where the mosaic's first site falls in an RGGB tile.
    pub pattern: (u32, u32),
    /// The seed of its noise, folded to 32 bits.
    pub seed: u32,
    /// The frame's number.
    pub frame: u64,
    /// The frame's first pixel's first site on the sensor.
    pub first: (u32, u32),
}

impl Readout {
    /// Whether it is one the kernel takes: 8, 12 or 16 bits, a site to a pixel or more, and
    /// no more averaged than binned.
    pub fn check(&self) -> Result<()> {
        let (bx, by) = self.binning;
        let area = u64::from(bx) * u64::from(by);
        if !matches!(self.bits, 8 | 12 | 16)
            || area == 0
            || area > u64::from(u32::MAX)
            || self.averaged == 0
            || u64::from(self.averaged) > area
        {
            return Err(Error::invalid_argument(format!(
                "a readout of {} bits, binned {bx} × {by}, {} averaged: 8, 12 or 16 bits, \
                 binned 1 or more, and no more averaged than binned",
                self.bits, self.averaged
            )));
        }
        Ok(())
    }
}

/// What a frame takes on the device: its size, the padded planes its depth groups are drawn
/// on, the grid a moving one reads, and whether its pixels weigh levels by their heights.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameShape {
    /// The frame's pixels, across.
    pub width: u32,
    /// The frame's pixels, down.
    pub height: u32,
    /// The padded planes' pixels, across and down: the frame's and a margin each way.
    pub padded: (u32, u32),
    /// The largest grid a moving depth group reads, if any does.
    pub grid: Option<(u32, u32)>,
    /// Whether its pixels weigh levels by their heights.
    pub weighted: bool,
}

impl FrameShape {
    /// Whether it is one to draw: some pixels and at most [`MOST_PIXELS`] in each plane, and
    /// padded planes at least the frame's size, by the same margin each way.
    pub fn check(&self) -> Result<()> {
        let fits = |(w, h): (u32, u32)| {
            let n = u64::from(w) * u64::from(h);
            n > 0 && n <= MOST_PIXELS
        };
        let (pw, ph) = self.padded;
        let even = pw >= self.width
            && ph >= self.height
            && (pw - self.width).is_multiple_of(2)
            && (pw - self.width) == (ph - self.height);
        if !fits((self.width, self.height))
            || !fits(self.padded)
            || !even
            || self.grid.is_some_and(|g| !fits(g))
        {
            return Err(Error::invalid_argument(format!(
                "a frame of {} × {} pixels, padded to {pw} × {ph}, its grid {:?}: some pixels and \
                 at most {MOST_PIXELS} in each, and the padding the same margin each way",
                self.width, self.height, self.grid
            )));
        }
        Ok(())
    }

    /// Its margin, pixels each way.
    pub fn margin(&self) -> u32 {
        (self.padded.0 - self.width) / 2
    }

    /// The VRAM it takes: the frame's density, then light, its heights and its raw counts;
    /// three padded planes; and the grid.
    pub fn bytes(&self) -> u64 {
        let pixels = u64::from(self.width) * u64::from(self.height);
        let padded = u64::from(self.padded.0) * u64::from(self.padded.1);
        let grid = self.grid.map_or(0, |(w, h)| u64::from(w) * u64::from(h));
        let heights = if self.weighted { pixels * 4 } else { 0 };
        pixels * PIXEL + heights + pixels * 2 + 3 * padded * PIXEL + grid * PIXEL
    }
}

// The kernels' parameters, as their structs lay them out: `repr(C)`, each field where C puts
// it, and padded to a whole number of the widest.

/// `he.cu`'s `Section`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct SectionArg {
    pieces: [f64; 16],
    seed: u32,
    piece_count: u32,
    folds: u32,
    thickness: f32,
    stain: [f32; 3],
    pad: u32,
}

/// `he.cu`'s `Grid`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct GridArg {
    i0: i32,
    j0: i32,
    columns: i32,
    rows: i32,
}

/// `he.cu`'s `Tile`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct TileArg {
    pixel: f64,
    first_x: i64,
    first_y: i64,
    width: u32,
    height: u32,
    points: u32,
    whole: u32,
    from: f32,
    to: f32,
}

/// `targets.cu`'s `Target`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct TargetArg {
    pixel: f64,
    cx: f64,
    cy: f64,
    first_x: i64,
    first_y: i64,
    width: u32,
    height: u32,
    kind: u32,
    sigma: f32,
    share: f32,
    chart: [f32; 3 * CHART_PATCHES],
    pad: u32,
}

/// `field.cu`'s `Path`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct PathArg {
    x: f64,
    y: f64,
    ax: f64,
    ay: f64,
    bx: f64,
    by: f64,
    ox: f64,
    oy: f64,
    q: f64,
    vx: f64,
    vy: f64,
    exposure: f64,
    line_time: f64,
    margin: f64,
    width: u32,
    height: u32,
    grid_width: u32,
    grid_height: u32,
    samples: u32,
    pad: u32,
}

/// `field.cu`'s `Density`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct DensityArg {
    width: u32,
    height: u32,
    padded: u32,
    margin: u32,
    level: f32,
    inv_step: f32,
    lowest: u32,
    highest: u32,
    weighted: u32,
    pad: u32,
}

/// `field.cu`'s `Light`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct LightArg {
    first_x: f64,
    first_y: f64,
    binning: f64,
    sensor_w: f64,
    sensor_h: f64,
    intensity: f32,
    unevenness: f32,
    vignetting: f32,
    warmth: [f32; 3],
    width: u32,
    height: u32,
    specks: u32,
    speck: [f32; 4 * MOST_SPECKS],
    pad: u32,
}

/// `sensor.cu`'s `Sensor`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct SensorArg {
    frame: u64,
    quantum_efficiency: [f32; 3],
    crosstalk: [f32; 9],
    full_well: f32,
    read_noise: f32,
    dark_current: f32,
    black_level: f32,
    electrons_per_count: f32,
    fixed_offset: f32,
    fixed_response: f32,
    hot_fraction: f32,
    hot_dark_current: f32,
    ms: f32,
    gain: f32,
    fixed: u32,
    seed: u32,
    width: u32,
    height: u32,
    first_x: u32,
    first_y: u32,
    bx: u32,
    by: u32,
    averaged: u32,
    px: u32,
    py: u32,
    bits: u32,
    pad: u32,
}

// SAFETY: each is `repr(C)` plain data, every bit pattern of its fields valid, laid out as
// the kernel's struct of the same fields in the same order, which the kernel takes by value.
#[allow(unsafe_code)]
unsafe impl DeviceRepr for SectionArg {}
// SAFETY: as above.
#[allow(unsafe_code)]
unsafe impl DeviceRepr for GridArg {}
// SAFETY: as above.
#[allow(unsafe_code)]
unsafe impl DeviceRepr for TileArg {}
// SAFETY: as above.
#[allow(unsafe_code)]
unsafe impl DeviceRepr for TargetArg {}
// SAFETY: as above.
#[allow(unsafe_code)]
unsafe impl DeviceRepr for PathArg {}
// SAFETY: as above.
#[allow(unsafe_code)]
unsafe impl DeviceRepr for DensityArg {}
// SAFETY: as above.
#[allow(unsafe_code)]
unsafe impl DeviceRepr for LightArg {}
// SAFETY: as above.
#[allow(unsafe_code)]
unsafe impl DeviceRepr for SensorArg {}

impl HeSection {
    fn arg(&self) -> Result<SectionArg> {
        if self.pieces > MOST_PIECES {
            return Err(Error::invalid_argument(format!(
                "a section in {} pieces: at most {MOST_PIECES}",
                self.pieces
            )));
        }
        let mut pieces = [0.0; 16];
        for (k, piece) in self.piece.iter().enumerate().take(self.pieces) {
            pieces[4 * k..4 * k + 4].copy_from_slice(piece);
        }
        Ok(SectionArg {
            pieces,
            seed: self.seed,
            piece_count: self.pieces as u32,
            folds: u32::from(self.folds),
            thickness: self.thickness,
            stain: self.stain,
            pad: 0,
        })
    }
}

impl CellGrid {
    fn arg(&self) -> GridArg {
        GridArg {
            i0: self.first.0,
            j0: self.first.1,
            columns: self.columns,
            rows: self.rows,
        }
    }
}

/// Threads in a block of a two-dimensional launch: 32 across, 8 down.
const BLOCK: (u32, u32) = (32, 8);

/// Threads in a block of a one-dimensional launch.
const LINE: u32 = 128;

/// A launch of a thread for each of `width × height` elements, in blocks of [`BLOCK`].
fn grid(width: u32, height: u32) -> Result<LaunchConfig> {
    let rows = height.div_ceil(BLOCK.1);
    if rows > 65_535 {
        return Err(Error::invalid_argument(format!(
            "{height} rows are more than one launch takes"
        )));
    }
    Ok(LaunchConfig {
        grid_dim: (width.div_ceil(BLOCK.0), rows, 1),
        block_dim: (BLOCK.0, BLOCK.1, 1),
        shared_mem_bytes: 0,
    })
}

/// A launch of a thread for each of `count` elements, in blocks of [`LINE`].
fn line(count: u32) -> LaunchConfig {
    LaunchConfig {
        grid_dim: (count.div_ceil(LINE), 1, 1),
        block_dim: (LINE, 1, 1),
        shared_mem_bytes: 0,
    }
}

/// A launch's result, its failure said as the kernel `name`'s.
fn launched<T>(name: &str, result: std::result::Result<T, DriverError>) -> Result<()> {
    result
        .map(drop)
        .map_err(|e| hardware(&format!("the {name} kernel's launch"), e))
}

/// The simulator's kernels on a CUDA device, from [`Sim::new`], or [`Sim::broken`]. Clones
/// share its modules, its stream and its budget.
#[derive(Clone)]
pub struct Sim {
    inner: Arc<Inner>,
}

struct Inner {
    gpu: CudaBackend,
    stream: Arc<CudaStream>,
    budget: Budget,
    build: &'static Build,
}

impl fmt::Debug for Sim {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sim")
            .field("gpu", &self.inner.gpu.name())
            .field("budget", &self.inner.budget.user())
            .field("broken", &std::ptr::eq(self.inner.build, &BROKEN))
            .finish()
    }
}

impl Sim {
    /// The simulator's kernels on `gpu`: its four modules, compiled or read from the kernel
    /// cache now, so that a device that can't run them is known at once; a stream of its own,
    /// so that its work never waits on another's; and [`BUDGET`] of the device's VRAM, for
    /// [`USER`].
    pub fn new(gpu: &CudaBackend) -> Result<Self> {
        Self::with(gpu, &SOUND, USER)
    }

    /// The simulator's kernels on `gpu`, each built with a fault of its own: the H&E's points
    /// at their squares' corners; the micrometer's lines half a pitch off and the chart's
    /// patches a column over; the moving path's bilinear half a pixel off, the Gaussian's
    /// rows a pixel off, the box blur a repeat of its edge short, each level's weight blind
    /// to the levels' spacing, the light's twist turned and the dust's shadows twice as wide;
    /// and the read noise drawn as the shot noise. Its budget is `simulator, broken`'s. For the twin tests alone, to see each
    /// fault caught (CLAUDE.md, "Tests"); never for a specimen or a camera.
    pub fn broken(gpu: &CudaBackend) -> Result<Self> {
        Self::with(gpu, &BROKEN, "simulator, broken")
    }

    fn with(gpu: &CudaBackend, build: &'static Build, user: &str) -> Result<Self> {
        for source in [&build.he, &build.targets, &build.field, &build.sensor] {
            gpu.module(source)?;
        }
        let budget = gpu.budgets().reserve(user, BUDGET)?;
        let stream = gpu.new_stream()?;
        Ok(Self {
            inner: Arc::new(Inner {
                gpu: gpu.clone(),
                stream,
                budget,
                build,
            }),
        })
    }

    /// The device it runs on.
    pub fn gpu(&self) -> &CudaBackend {
        &self.inner.gpu
    }

    /// The VRAM granted from its budget now, bytes.
    pub fn used(&self) -> u64 {
        self.inner.budget.used()
    }

    /// `tile` of `section`, drawn: each pixel's transmittance in red, green and blue, row by
    /// row, as `tetera-sim-sample`'s `render::draw` and `he::transmittance` make it. None if
    /// the budget hasn't the room.
    #[allow(unsafe_code)]
    pub fn he_tile(&self, section: &HeSection, tile: &HeTile) -> Result<Option<Vec<[f32; 3]>>> {
        let section = section.arg()?;
        tile.check()?;
        let Some(_grant) = self.inner.grant(tile.bytes()) else {
            return Ok(None);
        };
        let s = &self.inner;
        let he = &s.build.he;
        let (w, h) = tile.size;
        let (nuclei_grid, red_grid) = (tile.nuclei.arg(), tile.red_cells.arg());
        let (n_cells, r_cells) = (tile.nuclei.cells() as u32, tile.red_cells.cells() as u32);
        let mut nuclei = s.zeros::<u64>(n_cells as usize * (NUCLEUS / 8) as usize)?;
        let mut red = s.zeros::<u64>(r_cells as usize * (RED_CELL / 8) as usize)?;
        let mut out = s.zeros::<[f32; 3]>(w as usize * h as usize)?;
        let (from, to) = tile.depth.unwrap_or((0.0, 0.0));
        let tile_arg = TileArg {
            pixel: tile.pixel,
            first_x: tile.first.0,
            first_y: tile.first.1,
            width: w,
            height: h,
            points: tile.points,
            whole: u32::from(tile.depth.is_none()),
            from,
            to,
        };
        {
            let function = s.function(he, "he_nuclei")?;
            let mut launch = s.stream.launch_builder(&function);
            (launch.arg(&mut nuclei).arg(&section)).arg(&nuclei_grid);
            // SAFETY: the kernel's parameters are (Nucleus*, Section, Grid), and the arguments
            // match them in order and type, `Section` and `Grid` as their `repr(C)` twins. A
            // thread writes cell k's 48 bytes only for k below the grid's cells, which
            // `nuclei` holds, six words a cell.
            launched("he_nuclei", unsafe { launch.launch(line(n_cells)) })?;
        }
        {
            let function = s.function(he, "he_red_cells")?;
            let mut launch = s.stream.launch_builder(&function);
            (launch.arg(&mut red).arg(&section)).arg(&red_grid);
            // SAFETY: as above, for (RedCell*, Section, Grid): a thread writes cell k's 24
            // bytes only for k below the grid's cells, which `red` holds, three words a cell.
            launched("he_red_cells", unsafe { launch.launch(line(r_cells)) })?;
        }
        {
            let function = s.function(he, "he_render")?;
            let mut launch = s.stream.launch_builder(&function);
            (launch.arg(&mut out).arg(&nuclei).arg(&red).arg(&section))
                .arg(&tile_arg)
                .arg(&nuclei_grid)
                .arg(&red_grid);
            // SAFETY: the kernel's parameters are (float*, const Nucleus*, const RedCell*,
            // Section, Tile, Grid, Grid), and the arguments match them in order and type. A
            // thread writes pixel (x, y)'s three floats, which `out` holds, only for x < w and
            // y < h. It reads a grid's cell only where its index falls inside that grid's
            // columns and rows, which the buffers above hold.
            launched("he_render", unsafe { launch.launch(grid(w, h)?) })?;
        }
        s.download(&out).map(Some)
    }

    /// `tile` of a calibration target, drawn: each pixel's transmittance in red, green and
    /// blue, row by row, as `tetera-sim-sample`'s `targets` draws it. None if the budget
    /// hasn't the room.
    #[allow(unsafe_code)]
    pub fn target_tile(&self, tile: &TargetTile) -> Result<Option<Vec<[f32; 3]>>> {
        tile.check()?;
        let Some(_grant) = self.inner.grant(tile.bytes()) else {
            return Ok(None);
        };
        let s = &self.inner;
        let (w, h) = tile.size;
        let mut chart = [0.0; 3 * CHART_PATCHES];
        for (to, from) in chart.as_chunks_mut::<3>().0.iter_mut().zip(&tile.chart) {
            *to = *from;
        }
        let arg = TargetArg {
            pixel: tile.pixel,
            cx: tile.centre.0,
            cy: tile.centre.1,
            first_x: tile.first.0,
            first_y: tile.first.1,
            width: w,
            height: h,
            kind: match tile.kind {
                TargetKind::Micrometer => 0,
                TargetKind::ColourChart => 1,
            },
            sigma: tile.sigma,
            share: tile.share,
            chart,
            pad: 0,
        };
        let mut out = s.zeros::<[f32; 3]>(w as usize * h as usize)?;
        let function = s.function(&s.build.targets, "target_tile")?;
        let mut launch = s.stream.launch_builder(&function);
        (launch.arg(&mut out)).arg(&arg);
        // SAFETY: the kernel's parameters are (float*, Target), and the arguments match them
        // in order and type, `Target` as its `repr(C)` twin. A thread writes pixel (x, y)'s
        // three floats, which `out` holds, only for x < w and y < h, and reads a patch of the
        // chart within its 24, as its column and row are held to the chart's.
        launched("target_tile", unsafe { launch.launch(grid(w, h)?) })?;
        s.download(&out).map(Some)
    }

    /// A frame of `shape` to draw: its optical density zero, until its depth groups add
    /// theirs. None if the budget hasn't the room.
    pub fn frame(&self, shape: FrameShape) -> Result<Option<Frame<'_>>> {
        shape.check()?;
        let Some(grant) = self.inner.grant(shape.bytes()) else {
            return Ok(None);
        };
        let od = self
            .inner
            .zeros::<[f32; 3]>(shape.width as usize * shape.height as usize)?;
        Ok(Some(Frame {
            sim: self,
            shape,
            od,
            planes: None,
            heights: None,
            lit: false,
            _grant: grant,
        }))
    }

    /// `plane`, `w × h` pixels row by row, blurred as `blur` says: `tetera-sim-camera`'s
    /// `optics::blur`'s twin, bit for bit. Busy if the budget hasn't the room.
    pub fn blur(
        &self,
        plane: &[[f32; 3]],
        w: u32,
        h: u32,
        blur: &Blur<'_>,
    ) -> Result<Vec<[f32; 3]>> {
        let n = u64::from(w) * u64::from(h);
        if n == 0 || n > MOST_PIXELS || plane.len() as u64 != n {
            return Err(Error::invalid_argument(format!(
                "a plane of {} pixels to blur as {w} × {h}: some pixels, at most {MOST_PIXELS}",
                plane.len()
            )));
        }
        let _grant = self.inner.grant_or_busy(3 * n * PIXEL)?;
        let s = &self.inner;
        let source = s.upload(plane)?;
        let mut a = s.zeros::<[f32; 3]>(n as usize)?;
        let mut b = s.zeros::<[f32; 3]>(n as usize)?;
        match s.blur(&source, &mut a, &mut b, w, h, blur)? {
            Blurred::Source => s.download(&source),
            Blurred::Second => s.download(&b),
        }
    }

    /// `field`, `width × height` pixels of irradiance row by row, exposed as `readout` says:
    /// `tetera-sim-camera`'s `sensor::expose`'s twin. Busy if the budget hasn't the room.
    pub fn expose(
        &self,
        field: &[[f32; 3]],
        width: u32,
        height: u32,
        readout: &Readout,
    ) -> Result<Vec<u16>> {
        let n = u64::from(width) * u64::from(height);
        if n == 0 || n > MOST_PIXELS || field.len() as u64 != n {
            return Err(Error::invalid_argument(format!(
                "a field of {} pixels for a {width} × {height} frame",
                field.len()
            )));
        }
        let _grant = self.inner.grant_or_busy(n * (PIXEL + 2))?;
        let rgb = self.inner.upload(field)?;
        self.inner.expose(&rgb, width, height, readout)
    }
}

/// Which buffer a blur left its result in.
enum Blurred {
    /// The source: no blur.
    Source,
    /// The second of the two it worked in.
    Second,
}

impl Inner {
    fn grant(&self, bytes: u64) -> Option<Grant> {
        self.budget.allocate(bytes).ok()
    }

    fn grant_or_busy(&self, bytes: u64) -> Result<Grant> {
        self.budget.allocate(bytes)
    }

    fn function(&self, source: &KernelSource, name: &str) -> Result<CudaFunction> {
        self.gpu.function(source, name)
    }

    /// `host` copied to the device, on the simulator's stream. It returns once `host` is
    /// read.
    fn upload<T: DeviceRepr>(&self, host: &[T]) -> Result<CudaSlice<T>> {
        (self.stream.clone_htod(host)).map_err(|e| hardware("upload", e))
    }

    /// `len` elements on the device, zeroed.
    fn zeros<T: DeviceRepr + ValidAsZeroBits>(&self, len: usize) -> Result<CudaSlice<T>> {
        (self.stream.alloc_zeros(len)).map_err(|e| hardware(&format!("{len} elements"), e))
    }

    /// `slice` copied to the host, once the stream's work before it is done.
    fn download<T: DeviceRepr + Clone + Default>(&self, slice: &CudaSlice<T>) -> Result<Vec<T>> {
        let mut host = vec![T::default(); slice.len()];
        (self.stream.memcpy_dtoh(slice, &mut host)).map_err(|e| hardware("download", e))?;
        (self.stream.synchronize()).map_err(|e| hardware("synchronize", e))?;
        Ok(host)
    }

    /// `source`, `w × h`, blurred as `blur` says, in `a` and `b`, which hold as many pixels:
    /// where the result is.
    #[allow(unsafe_code)]
    fn blur(
        &self,
        source: &CudaSlice<[f32; 3]>,
        a: &mut CudaSlice<[f32; 3]>,
        b: &mut CudaSlice<[f32; 3]>,
        w: u32,
        h: u32,
        blur: &Blur<'_>,
    ) -> Result<Blurred> {
        let field = &self.build.field;
        match *blur {
            Blur::None => Ok(Blurred::Source),
            Blur::Gaussian(weights) => {
                if weights.len() <= 1 {
                    // One weight is no blur, as the CPU's `separable` has it.
                    return Ok(Blurred::Source);
                }
                if weights.len() % 2 == 0 || weights.len() > 1_025 {
                    return Err(Error::invalid_argument(format!(
                        "a Gaussian of {} weights: an odd number, at most 1,025",
                        weights.len()
                    )));
                }
                let taps = weights.len() as u32;
                let weights = self.upload(weights)?;
                self.gaussian("blur_gaussian_rows", a, source, &weights, taps, w, h)?;
                self.gaussian("blur_gaussian_columns", b, a, &weights, taps, w, h)?;
                Ok(Blurred::Second)
            }
            Blur::Boxes(radii) => {
                if radii.iter().any(|&r| r > 1 << 20) {
                    return Err(Error::invalid_argument(format!(
                        "box blurs of radii {radii:?}: at most 2^20"
                    )));
                }
                let mut first = true;
                for radius in radii {
                    // Rows from the source the first time, from `b` after; columns to `b`.
                    for (name, rows) in [("blur_box_rows", true), ("blur_box_columns", false)] {
                        let function = self.function(field, name)?;
                        let mut launch = self.stream.launch_builder(&function);
                        if rows {
                            launch.arg(&mut *a);
                            launch.arg(if first { source } else { &*b });
                        } else {
                            launch.arg(&mut *b);
                            launch.arg(&*a);
                        }
                        (launch.arg(&w).arg(&h)).arg(&radius);
                        let config = line(if rows { h } else { w });
                        // SAFETY: the kernel's parameters are (float*, const float*, u32,
                        // u32, u32), and the arguments match them in order and type; the
                        // target and the source are two buffers, as the CUDA C reads one
                        // and writes the other. A thread walks one row (one column) of the
                        // w × h plane, reading its pixels clamped into it and writing each
                        // once: all inside the buffers, which hold w × h pixels.
                        launched(name, unsafe { launch.launch(config) })?;
                    }
                    first = false;
                }
                Ok(Blurred::Second)
            }
        }
    }

    /// One pass of a Gaussian, `name`'s: `to`, `w × h`, from `from`, by `taps` weights.
    #[allow(unsafe_code, clippy::too_many_arguments)]
    fn gaussian(
        &self,
        name: &str,
        to: &mut CudaSlice<[f32; 3]>,
        from: &CudaSlice<[f32; 3]>,
        weights: &CudaSlice<f32>,
        taps: u32,
        w: u32,
        h: u32,
    ) -> Result<()> {
        let function = self.function(&self.build.field, name)?;
        let mut launch = self.stream.launch_builder(&function);
        (launch.arg(to).arg(from).arg(weights))
            .arg(&taps)
            .arg(&w)
            .arg(&h);
        // SAFETY: the kernel's parameters are (float*, const float*, const float*, u32, u32,
        // u32), and the arguments match them in order and type; `to` and `from` are two
        // buffers. A thread writes pixel (x, y), which `to` holds, only for x < w and y < h;
        // it reads `taps` weights, which `weights` holds, and pixels of `from` clamped into
        // 0..w and 0..h, which it holds, as both hold w × h.
        launched(name, unsafe { launch.launch(grid(w, h)?) })
    }

    /// `rgb`, `width × height` pixels of irradiance on the device, exposed as `readout` says.
    #[allow(unsafe_code)]
    fn expose(
        &self,
        rgb: &CudaSlice<[f32; 3]>,
        width: u32,
        height: u32,
        readout: &Readout,
    ) -> Result<Vec<u16>> {
        readout.check()?;
        let fixed = readout.fixed;
        let m = readout.crosstalk;
        let arg = SensorArg {
            frame: readout.frame,
            quantum_efficiency: readout.quantum_efficiency,
            crosstalk: [
                m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1], m[2][2],
            ],
            full_well: readout.full_well,
            read_noise: readout.read_noise,
            dark_current: readout.dark_current,
            black_level: readout.black_level,
            electrons_per_count: readout.electrons_per_count,
            fixed_offset: fixed.map_or(0.0, |f| f.offset),
            fixed_response: fixed.map_or(0.0, |f| f.response),
            hot_fraction: fixed.map_or(0.0, |f| f.hot_fraction),
            hot_dark_current: fixed.map_or(0.0, |f| f.hot_dark_current),
            ms: readout.ms,
            gain: readout.gain,
            fixed: u32::from(fixed.is_some()),
            seed: readout.seed,
            width,
            height,
            first_x: readout.first.0,
            first_y: readout.first.1,
            bx: readout.binning.0,
            by: readout.binning.1,
            averaged: readout.averaged,
            px: readout.pattern.0,
            py: readout.pattern.1,
            bits: u32::from(readout.bits),
            pad: 0,
        };
        let mut raw = self.zeros::<u16>(width as usize * height as usize)?;
        let function = self.function(&self.build.sensor, "sensor_expose")?;
        let mut launch = self.stream.launch_builder(&function);
        (launch.arg(&mut raw).arg(rgb)).arg(&arg);
        // SAFETY: the kernel's parameters are (unsigned short*, const float*, Sensor), and the
        // arguments match them in order and type, `Sensor` as its `repr(C)` twin. A thread
        // writes pixel (x, y)'s word, which `raw` holds, only for x < width and y < height,
        // and reads that pixel's three floats, which `rgb` holds, and a row of the crosstalk.
        launched("sensor_expose", unsafe {
            launch.launch(grid(width, height)?)
        })?;
        self.download(&raw)
    }
}

/// A frame being drawn on the device, from [`Sim::frame`]: its depth groups' optical density
/// added with [`Frame::add`], then its light with [`Frame::light`], then read as the field,
/// [`Frame::field`], or exposed, [`Frame::expose`]. It holds its share of the budget until
/// it drops.
pub struct Frame<'a> {
    sim: &'a Sim,
    shape: FrameShape,
    od: CudaSlice<[f32; 3]>,
    planes: Option<[CudaSlice<[f32; 3]>; 3]>,
    heights: Option<CudaSlice<f32>>,
    lit: bool,
    _grant: Grant,
}

impl fmt::Debug for Frame<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frame")
            .field("shape", &self.shape)
            .field("lit", &self.lit)
            .finish_non_exhaustive()
    }
}

impl Frame<'_> {
    /// Its shape.
    pub fn shape(&self) -> &FrameShape {
        &self.shape
    }

    /// Each frame pixel's height, row by row, µm, which its levels weigh it by: for a frame
    /// whose shape is weighted, before its depth groups are added.
    pub fn heights(&mut self, heights: &[f32]) -> Result<()> {
        let n = self.shape.width as usize * self.shape.height as usize;
        if !self.shape.weighted || heights.len() != n {
            return Err(Error::invalid_argument(format!(
                "{} heights for a frame of {n} pixels{}",
                heights.len(),
                if self.shape.weighted {
                    ""
                } else {
                    " that weighs none"
                }
            )));
        }
        self.heights = Some(self.sim.inner.upload(heights)?);
        Ok(())
    }

    /// Adds a depth group's optical density: the light it lets through, `through`, on the
    /// padded planes, blurred at each of `levels`, each pixel taking each level's share by
    /// its weight.
    #[allow(unsafe_code)]
    pub fn add(&mut self, through: Through<'_>, levels: &[Level<'_>]) -> Result<()> {
        if self.lit {
            return Err(Error::invalid_argument(
                "a frame's light is already through its density: add its groups first",
            ));
        }
        let s = &self.sim.inner;
        let shape = self.shape;
        let (pw, ph) = shape.padded;
        let padded = pw as usize * ph as usize;
        let margin = shape.margin();
        if levels.iter().any(|l| l.weight.is_some()) && self.heights.is_none() {
            return Err(Error::invalid_argument(
                "a level weighs the frame's pixels by heights it hasn't been given",
            ));
        }
        if self.planes.is_none() {
            self.planes = Some([s.zeros(padded)?, s.zeros(padded)?, s.zeros(padded)?]);
        }
        let Some([t, a, b]) = self.planes.as_mut() else {
            return Err(Error::internal("a frame's planes, made just now, are gone"));
        };
        match through {
            Through::Still(plane) => {
                if plane.len() != padded {
                    return Err(Error::invalid_argument(format!(
                        "{} pixels of light for a padded frame of {pw} × {ph}",
                        plane.len()
                    )));
                }
                (s.stream.memcpy_htod(plane, t)).map_err(|e| hardware("upload", e))?;
            }
            Through::Moving(plane, path) => {
                let (gw, gh) = path.grid;
                let fits = shape.grid.is_some_and(|(w, h)| {
                    u64::from(gw) * u64::from(gh) <= u64::from(w) * u64::from(h)
                });
                if plane.len() as u64 != u64::from(gw) * u64::from(gh)
                    || plane.is_empty()
                    || !fits
                    || path.margin != margin
                    || !(1..=16).contains(&path.samples)
                {
                    return Err(Error::invalid_argument(format!(
                        "a grid of {} pixels as {gw} × {gh}, margin {}, {} samples, for a \
                         frame whose largest grid is {:?} and margin {margin}",
                        plane.len(),
                        path.margin,
                        path.samples,
                        shape.grid
                    )));
                }
                let grid_buffer = s.upload(plane)?;
                let arg = PathArg {
                    x: path.corner.0,
                    y: path.corner.1,
                    ax: path.across.0,
                    ay: path.across.1,
                    bx: path.down.0,
                    by: path.down.1,
                    ox: path.origin.0,
                    oy: path.origin.1,
                    q: path.grid_pixel,
                    vx: path.velocity.0,
                    vy: path.velocity.1,
                    exposure: path.exposure,
                    line_time: path.line_time,
                    margin: f64::from(path.margin),
                    width: pw,
                    height: ph,
                    grid_width: gw,
                    grid_height: gh,
                    samples: path.samples,
                    pad: 0,
                };
                let function = s.function(&s.build.field, "field_path")?;
                let mut launch = s.stream.launch_builder(&function);
                (launch.arg(&mut *t).arg(&grid_buffer)).arg(&arg);
                // SAFETY: the kernel's parameters are (float*, const float*, Path), and the
                // arguments match them in order and type, `Path` as its `repr(C)` twin. A
                // thread writes padded pixel (x, y), which `t` holds, only for x < pw and
                // y < ph; it reads the grid's pixels clamped into its gw × gh, which
                // `grid_buffer` holds.
                launched("field_path", unsafe { launch.launch(grid(pw, ph)?) })?;
            }
        }
        let config = grid(shape.width, shape.height)?;
        for level in levels {
            let blurred = match s.blur(t, a, b, pw, ph, &level.blur)? {
                Blurred::Source => &*t,
                Blurred::Second => &*b,
            };
            let weight = level.weight.unwrap_or(Weight {
                level: 0.0,
                inv_step: 0.0,
                lowest: true,
                highest: true,
            });
            let arg = DensityArg {
                width: shape.width,
                height: shape.height,
                padded: pw,
                margin,
                level: weight.level,
                inv_step: weight.inv_step,
                lowest: u32::from(weight.lowest),
                highest: u32::from(weight.highest),
                weighted: u32::from(level.weight.is_some()),
                pad: 0,
            };
            // No heights: a null pointer, which the kernel reads only when it weighs.
            let none = 0u64;
            let function = s.function(&s.build.field, "field_density")?;
            let mut launch = s.stream.launch_builder(&function);
            launch.arg(&mut self.od).arg(blurred);
            match &self.heights {
                Some(heights) => launch.arg(heights),
                None => launch.arg(&none),
            };
            launch.arg(&arg);
            // SAFETY: the kernel's parameters are (float*, const float*, const float*,
            // Density), and the arguments match them in order and type, a pointer of 8 bytes
            // either way for the heights. A thread writes frame pixel (x, y), which `od`
            // holds, only for x < width and y < height; it reads the padded plane's pixel
            // (x + margin, y + margin), inside its pw × ph as the shape was checked, and that
            // pixel's height only when the level weighs, which `add` checked it has.
            launched("field_density", unsafe { launch.launch(config) })?;
        }
        Ok(())
    }

    /// Turns each pixel's optical density into its irradiance, in place: the light through
    /// it, at its place on the sensor, in the shadow of the dust on the optics.
    #[allow(unsafe_code)]
    pub fn light(&mut self, light: &Lighting<'_>) -> Result<()> {
        if self.lit {
            return Err(Error::invalid_argument(
                "a frame's light is already through it",
            ));
        }
        if light.dust.len() > MOST_SPECKS {
            return Err(Error::invalid_argument(format!(
                "{} specks of dust: at most {MOST_SPECKS}",
                light.dust.len()
            )));
        }
        let mut speck = [0.0; 4 * MOST_SPECKS];
        for (to, from) in speck.as_chunks_mut::<4>().0.iter_mut().zip(light.dust) {
            *to = [from.centre.0, from.centre.1, from.radius, from.depth];
        }
        let s = &self.sim.inner;
        let arg = LightArg {
            first_x: f64::from(light.first.0),
            first_y: f64::from(light.first.1),
            binning: f64::from(light.binning),
            sensor_w: f64::from(light.sensor.0),
            sensor_h: f64::from(light.sensor.1),
            intensity: light.intensity,
            unevenness: light.unevenness,
            vignetting: light.vignetting,
            warmth: light.warmth,
            width: self.shape.width,
            height: self.shape.height,
            specks: light.dust.len() as u32,
            speck,
            pad: 0,
        };
        let config = grid(self.shape.width, self.shape.height)?;
        let function = s.function(&s.build.field, "field_light")?;
        let mut launch = s.stream.launch_builder(&function);
        (launch.arg(&mut self.od)).arg(&arg);
        // SAFETY: the kernel's parameters are (float*, Light), and the arguments match them
        // in order and type, `Light` as its `repr(C)` twin. A thread reads and writes pixel
        // (x, y)'s three floats, which `od` holds, only for x < width and y < height, and
        // reads the first `specks` of the struct's specks, which `light` checked fit.
        launched("field_light", unsafe { launch.launch(config) })?;
        self.lit = true;
        Ok(())
    }

    /// The field: each pixel's irradiance, row by row, once its light is through it.
    pub fn field(&self) -> Result<Vec<[f32; 3]>> {
        self.lit_or_refuse()?;
        self.sim.inner.download(&self.od)
    }

    /// The raw frame: each pixel's count, row by row, once its light is through it, exposed
    /// as `readout` says.
    pub fn expose(&self, readout: &Readout) -> Result<Vec<u16>> {
        self.lit_or_refuse()?;
        let shape = self.shape;
        self.sim
            .inner
            .expose(&self.od, shape.width, shape.height, readout)
    }

    fn lit_or_refuse(&self) -> Result<()> {
        if !self.lit {
            return Err(Error::invalid_argument(
                "a frame's light isn't through its density yet",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cuda_or_skip;

    #[test]
    fn each_parameter_is_laid_out_as_its_kernels_struct() {
        // The sizes CUDA C gives the kernels' structs: their fields in order, each aligned to
        // its size, and the whole to its widest.
        assert_eq!(size_of::<SectionArg>(), 160);
        assert_eq!(size_of::<GridArg>(), 16);
        assert_eq!(size_of::<TileArg>(), 48);
        assert_eq!(size_of::<TargetArg>(), 352);
        assert_eq!(size_of::<PathArg>(), 136);
        assert_eq!(size_of::<DensityArg>(), 40);
        assert_eq!(size_of::<LightArg>(), 336);
        assert_eq!(size_of::<SensorArg>(), 152);
        assert_eq!((NUCLEUS, RED_CELL), (48, 24), "the kernel's records");
    }

    fn tile() -> HeTile {
        let grid = CellGrid {
            first: (-1, -1),
            columns: 4,
            rows: 4,
        };
        HeTile {
            pixel: 0.04,
            first: (0, 0),
            size: (256, 256),
            points: 1,
            depth: None,
            nuclei: grid,
            red_cells: grid,
        }
    }

    #[test]
    fn a_tile_has_pixels_points_and_grids_and_its_bytes_are_theirs() {
        assert!(tile().check().is_ok());
        assert_eq!(tile().bytes(), 256 * 256 * 12 + 16 * 48 + 16 * 24);
        let bad = [
            HeTile {
                size: (0, 256),
                ..tile()
            },
            HeTile {
                size: (1 << 13, 1 << 13),
                ..tile()
            },
            HeTile {
                pixel: 0.0,
                ..tile()
            },
            HeTile {
                points: 5,
                ..tile()
            },
            HeTile {
                depth: Some((0.0, f32::NAN)),
                ..tile()
            },
            HeTile {
                nuclei: CellGrid {
                    columns: 0,
                    ..tile().nuclei
                },
                ..tile()
            },
        ];
        for t in bad {
            assert!(t.check().is_err(), "{t:?}");
        }
    }

    #[test]
    fn a_section_is_in_four_pieces_at_most() {
        let section = HeSection {
            seed: 7,
            thickness: 4.0,
            folds: false,
            piece: [[1.0, 2.0, 300.0, 400.0]; MOST_PIECES],
            pieces: 2,
            stain: [1.0; 3],
        };
        let arg = section.arg().unwrap();
        assert_eq!(arg.piece_count, 2);
        assert_eq!(
            &arg.pieces[..8],
            &[1.0, 2.0, 300.0, 400.0, 1.0, 2.0, 300.0, 400.0]
        );
        assert_eq!(&arg.pieces[8..], &[0.0; 8], "the rest left empty");
        assert!(
            HeSection {
                pieces: 5,
                ..section
            }
            .arg()
            .is_err()
        );
    }

    fn shape() -> FrameShape {
        FrameShape {
            width: 100,
            height: 50,
            padded: (120, 70),
            grid: None,
            weighted: false,
        }
    }

    #[test]
    fn a_frames_planes_are_padded_alike_each_way_and_its_bytes_are_theirs() {
        assert!(shape().check().is_ok());
        assert_eq!(shape().margin(), 10);
        assert_eq!(shape().bytes(), 5_000 * 12 + 5_000 * 2 + 3 * 8_400 * 12);
        let moving = FrameShape {
            grid: Some((200, 100)),
            weighted: true,
            ..shape()
        };
        assert_eq!(moving.bytes(), shape().bytes() + 5_000 * 4 + 20_000 * 12);
        for bad in [
            FrameShape {
                padded: (121, 71),
                ..shape()
            },
            FrameShape {
                padded: (120, 60),
                ..shape()
            },
            FrameShape {
                padded: (90, 40),
                ..shape()
            },
            FrameShape {
                width: 0,
                ..shape()
            },
            FrameShape {
                grid: Some((1 << 13, 1 << 13)),
                ..shape()
            },
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
    }

    fn readout() -> Readout {
        Readout {
            quantum_efficiency: [0.45, 0.62, 0.42],
            full_well: 15_000.0,
            read_noise: 2.2,
            dark_current: 0.5,
            black_level: 100.0,
            electrons_per_count: 3.76,
            fixed: None,
            crosstalk: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            ms: 10.0,
            gain: 1.0,
            bits: 12,
            binning: (1, 1),
            averaged: 1,
            pattern: (0, 0),
            seed: 1,
            frame: 0,
            first: (0, 0),
        }
    }

    #[test]
    fn a_readout_takes_its_bits_and_no_more_averaged_than_binned() {
        assert!(readout().check().is_ok());
        for bad in [
            Readout {
                bits: 10,
                ..readout()
            },
            Readout {
                binning: (0, 1),
                ..readout()
            },
            Readout {
                averaged: 2,
                ..readout()
            },
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
        let binned = Readout {
            binning: (2, 2),
            averaged: 4,
            ..readout()
        };
        assert!(binned.check().is_ok());
    }

    fn target_tile() -> TargetTile {
        TargetTile {
            kind: TargetKind::Micrometer,
            centre: (0.0, 0.0),
            chart: [[0.5; 3]; CHART_PATCHES],
            pixel: 0.04,
            first: (-128, -128),
            size: (256, 256),
            sigma: 0.04 / 12f32.sqrt(),
            share: 1.0,
        }
    }

    #[test]
    fn a_target_tile_has_pixels_a_blur_and_a_share_and_its_bytes_are_its_pixels() {
        assert!(target_tile().check().is_ok());
        assert_eq!(target_tile().bytes(), 256 * 256 * 12);
        let mut chart = [[0.5; 3]; CHART_PATCHES];
        chart[7][1] = f32::NAN;
        for bad in [
            TargetTile {
                size: (0, 1),
                ..target_tile()
            },
            TargetTile {
                size: (1 << 13, 1 << 13),
                ..target_tile()
            },
            TargetTile {
                pixel: -0.04,
                ..target_tile()
            },
            TargetTile {
                sigma: 0.0,
                ..target_tile()
            },
            TargetTile {
                share: 1.5,
                ..target_tile()
            },
            TargetTile {
                centre: (f64::INFINITY, 0.0),
                ..target_tile()
            },
            TargetTile {
                chart,
                ..target_tile()
            },
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_kernels_constants_are_read_from_their_sources() {
        assert_eq!(defined("MICROMETER_PITCH"), Some(vec!["10.0"]));
        assert_eq!(defined("PATCH_PITCH"), Some(vec!["180.0"]));
        assert_eq!(defined("MOST_SPECKS"), Some(vec!["16"]));
        assert_eq!(MOST_SPECKS, 16, "the kernel's array is the Rust's");
        assert_eq!(defined("SHOT"), Some(vec!["40"]));
        assert_eq!(defined("POISSON_EXACT"), Some(vec!["16.0"]));
        assert_eq!(defined("LAYER"), Some(vec!["0.5"]));
        assert_eq!(defined("EOSIN"), Some(vec!["0.072", "0.990", "0.105"]));
        assert_eq!(defined("TETERA_BROKEN"), None, "a switch, not a constant");
        assert_eq!(defined("NOTHING"), None);
    }

    #[test]
    fn both_builds_compile_and_reserve_their_budgets() {
        let gpu = cuda_or_skip!();
        let sound = Sim::new(&gpu).unwrap();
        let broken = Sim::broken(&gpu).unwrap();
        let users: Vec<String> = (gpu.budgets().accounts().into_iter())
            .map(|a| a.user)
            .collect();
        assert!(users.contains(&USER.to_owned()) && users.contains(&"simulator, broken".into()));
        assert!(Sim::new(&gpu).is_err(), "one budget a user");
        assert_eq!((sound.used(), broken.used()), (0, 0));
    }

    #[test]
    fn a_blur_of_an_even_plane_keeps_it_and_none_is_a_copy() {
        let gpu = cuda_or_skip!();
        let sim = Sim::new(&gpu).unwrap();
        let plane = vec![[0.25f32, 0.5, 1.0]; 64 * 32];
        for blur in [
            Blur::None,
            Blur::Gaussian(&[0.25, 0.5, 0.25]),
            Blur::Boxes([1, 2, 3]),
        ] {
            let out = sim.blur(&plane, 64, 32, &blur).unwrap();
            assert_eq!(out, plane, "{blur:?}");
        }
        assert_eq!(sim.used(), 0, "each grant given back");
    }

    #[test]
    fn a_tile_is_refused_what_the_budget_hasnt_room_for() {
        let gpu = cuda_or_skip!();
        let sim = Sim::new(&gpu).unwrap();
        let section = HeSection {
            seed: 7,
            thickness: 4.0,
            folds: false,
            piece: [[0.0; 4]; MOST_PIECES],
            pieces: 0,
            stain: [1.0; 3],
        };
        // A frame that leaves less of the budget than a tile takes.
        let shape = |m: u32| FrameShape {
            width: 4_096,
            height: 4_096,
            padded: (4_096 + 2 * m, 4_096 + 2 * m),
            grid: None,
            weighted: true,
        };
        let m = (0..2_000)
            .take_while(|&m| shape(m).bytes() <= BUDGET)
            .last();
        let m = m.expect("a frame within the budget");
        assert!(BUDGET - shape(m).bytes() < tile().bytes());
        let frame = sim.frame(shape(m)).unwrap().expect("room for the frame");
        assert_eq!(
            sim.he_tile(&section, &tile()).unwrap(),
            None,
            "left to the CPU"
        );
        drop(frame);
        let drawn = sim.he_tile(&section, &tile()).unwrap();
        assert_eq!(
            drawn.map(|t| t.len()),
            Some(256 * 256),
            "drawn once there is room"
        );
    }

    #[test]
    fn a_frame_is_refused_what_the_budget_hasnt_room_for_and_steps_in_order() {
        let gpu = cuda_or_skip!();
        let sim = Sim::new(&gpu).unwrap();
        let huge = FrameShape {
            width: 4_096,
            height: 4_096,
            padded: (5_000, 5_000),
            grid: Some((5_000, 5_000)),
            weighted: true,
        };
        assert!(huge.bytes() > BUDGET);
        assert!(sim.frame(huge).unwrap().is_none(), "left to the CPU");
        let mut frame = sim.frame(shape()).unwrap().unwrap();
        assert!(sim.used() >= shape().bytes());
        assert!(frame.field().is_err(), "not lit yet");
        let level = Level {
            blur: Blur::None,
            weight: Some(Weight {
                level: 0.0,
                inv_step: 1.0,
                lowest: true,
                highest: true,
            }),
        };
        let through = vec![[1.0f32; 3]; 120 * 70];
        assert!(
            frame.add(Through::Still(&through), &[level]).is_err(),
            "no heights"
        );
        let speck = Speck {
            centre: (50.0, 25.0),
            radius: 5.0,
            depth: 0.5,
        };
        let light = Lighting {
            intensity: 1_000.0,
            warmth: [1.0; 3],
            unevenness: 0.0,
            vignetting: 0.0,
            first: (0, 0),
            binning: 1,
            sensor: (100, 50),
            dust: &[],
        };
        let dusty = [speck; MOST_SPECKS + 1];
        assert!(
            frame
                .light(&Lighting {
                    dust: &dusty,
                    ..light
                })
                .is_err(),
            "more specks than the kernel holds"
        );
        frame.light(&light).unwrap();
        let field = frame.field().unwrap();
        assert!(
            field.iter().all(|p| *p == [1_000.0; 3]),
            "even light, no density"
        );
        assert!(
            frame.add(Through::Still(&through), &[]).is_err(),
            "already lit"
        );
        drop(frame);
        assert_eq!(sim.used(), 0);
    }
}
