//! The specimens' rendering on the GPU (P1.22, ADR-0016): an H&E section's tiles and a
//! calibration target's (P3.08) drawn by `tetera-compute`'s simulator kernels, each the twin
//! of [`crate::render::draw`]'s or [`crate::Target`]'s within the bound its tests hold it to.
//!
//! Every specimen asks [`renderer`] for what draws its tiles as it is made, through
//! [`crate::Options::new`]. None is there until the host installs one, with [`install`], once
//! it has a GPU: `tetera-sim-camera`'s `gpu::install` does, for both crates. Tests never
//! install it, so the CPU draws theirs, and the twin tests make their own [`GpuRenderer`].
//!
//! Only [`Tissue`] and the targets are drawn here. Blobs, pictures and glass are left to the
//! CPU, which draws them quickly, as is a patch whose grids of cells won't fit in
//! [`MOST_CELLS`] or whose tile the simulator's VRAM hasn't the room for.
//!
//! Ported from Tetera's `tetera-sim` `gpu.rs`, which drew its H&E tiles on the GPU.

use crate::he::{HeSample, NUCLEUS_CELL, RED_CELL_CELL};
use crate::render::{Span, points};
use crate::specimen::{Patch, Renderer, Specimen, THIN, Transmittance};
use crate::targets::{self, CHART, Target, TargetKind};
use crate::tissue::Tissue;
use std::fmt;
use std::sync::{Arc, OnceLock};
use tetera_compute::kernels::sim::{
    self as kernels, CellGrid, HeSection, HeTile, MOST_CELLS, MOST_PIECES, Sim, TargetTile,
};
use tetera_core::Result;

/// A renderer, installed once for the process: what [`renderer`] gives.
pub struct Hook<T: ?Sized> {
    installed: OnceLock<Arc<T>>,
}

impl<T: ?Sized> Hook<T> {
    /// None yet.
    pub const fn new() -> Self {
        Self {
            installed: OnceLock::new(),
        }
    }

    /// Installs `it`, unless one is already: whether it was.
    pub fn install(&self, it: Arc<T>) -> bool {
        self.installed.set(it).is_ok()
    }

    /// The one installed, if any.
    pub fn get(&self) -> Option<Arc<T>> {
        self.installed.get().cloned()
    }
}

impl<T: ?Sized> Default for Hook<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: ?Sized> fmt::Debug for Hook<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Hook")
            .field("installed", &self.installed.get().is_some())
            .finish()
    }
}

/// The renderer [`install`] gave.
static RENDERER: Hook<dyn Renderer> = Hook::new();

/// What draws the specimens' tiles on the GPU: the one [`install`] gave, if it has been
/// called, and otherwise none, so the CPU draws them.
pub fn renderer() -> Option<Arc<dyn Renderer>> {
    RENDERER.get()
}

/// Makes `sim` draw the tiles of every specimen made from now on that the GPU draws:
/// whether it does, as it doesn't if a renderer was installed before.
pub fn install(sim: &Sim) -> bool {
    RENDERER.install(Arc::new(GpuRenderer::new(sim.clone())))
}

/// What draws an H&E section's tiles and a target's on the GPU, and leaves the rest to the
/// CPU.
#[derive(Debug, Clone)]
pub struct GpuRenderer {
    sim: Sim,
}

impl GpuRenderer {
    /// One drawing with `sim`'s kernels.
    pub fn new(sim: Sim) -> Self {
        Self { sim }
    }
}

impl Renderer for GpuRenderer {
    fn name(&self) -> &str {
        "the GPU"
    }

    fn draw(&self, specimen: &dyn Specimen, patch: &Patch) -> Option<Result<Transmittance>> {
        let any = specimen.as_any();
        if let Some(target) = any.downcast_ref::<Target>() {
            return draw_target(&self.sim, target, patch).transpose();
        }
        let tissue = any.downcast_ref::<Tissue>()?;
        draw(&self.sim, tissue.sample(), patch).transpose()
    }
}

/// `patch` of `target` drawn by `sim`: [`Target`]'s draw's twin, each pixel's transmittance.
/// None where its VRAM hasn't the room for the tile.
pub fn draw_target(sim: &Sim, target: &Target, patch: &Patch) -> Result<Option<Transmittance>> {
    patch.check()?;
    let (width, height) = patch.size;
    let share = patch.depth.share(THIN);
    if share == 0.0 {
        return Ok(Some(Transmittance::clear(width, height)));
    }
    let pixel = patch.pixel();
    let tile = TargetTile {
        kind: match target.target() {
            TargetKind::Micrometer => kernels::TargetKind::Micrometer,
            TargetKind::ColourChart => kernels::TargetKind::ColourChart,
        },
        centre: (target.config().centre[0], target.config().centre[1]),
        chart: CHART,
        pixel,
        first: patch.first,
        size: patch.size,
        sigma: targets::sigma(pixel),
        share,
    };
    let drawn = sim.target_tile(&tile)?;
    Ok(drawn.map(|rgb| Transmittance { width, height, rgb }))
}

/// `patch` of `sample` drawn by `sim`: [`crate::render::draw`]'s twin, each pixel's transmittance.
/// None where the GPU leaves it to the CPU: grids of more than [`MOST_CELLS`] cells, or a
/// tile its VRAM hasn't the room for.
pub fn draw(sim: &Sim, sample: &HeSample, patch: &Patch) -> Result<Option<Transmittance>> {
    patch.check()?;
    let Some(tile) = tile(patch) else {
        return Ok(None);
    };
    let (width, height) = patch.size;
    let drawn = sim.he_tile(&section(sample), &tile)?;
    Ok(drawn.map(|rgb| Transmittance { width, height, rgb }))
}

/// The section and stain of `sample`, as the kernels take them.
fn section(sample: &HeSample) -> HeSection {
    let config = sample.section();
    let stain = sample.stain();
    let pieces = config.pieces.as_slice();
    let mut piece = [[0.0; 4]; MOST_PIECES];
    for (to, from) in piece.iter_mut().zip(pieces) {
        *to = [from.centre[0], from.centre[1], from.radii[0], from.radii[1]];
    }
    HeSection {
        seed: sample.seed().0,
        thickness: config.thickness,
        folds: config.folds,
        piece,
        // More than the kernels hold, it is refused, never cut short.
        pieces: pieces.len(),
        stain: [stain.haematoxylin, stain.eosin, stain.nuclei],
    }
}

/// `patch` as the kernels draw it: its pixels placed on its level from the level's corner,
/// the slide's origin, and the grids of cells the CPU's `render` makes for it, every cell
/// its points lie in and one more around. None if a grid has more than [`MOST_CELLS`].
fn tile(patch: &Patch) -> Option<HeTile> {
    let pixel = patch.pixel();
    let (width, height) = patch.size;
    let corner = |first: i64| 0.0 + first as f64 * pixel;
    let start = (corner(patch.first.0), corner(patch.first.1));
    let end = (
        corner(patch.first.0 + i64::from(width)),
        corner(patch.first.1 + i64::from(height)),
    );
    let nuclei = cells(NUCLEUS_CELL, start, end);
    let red_cells = cells(RED_CELL_CELL, start, end);
    if nuclei.cells() > MOST_CELLS || red_cells.cells() > MOST_CELLS {
        return None;
    }
    let depth = match Span::from(patch.depth) {
        Span::Whole => None,
        Span::Range(from, to) => Some((from, to)),
    };
    Some(HeTile {
        pixel,
        first: patch.first,
        size: patch.size,
        points: points(pixel),
        depth,
        nuclei,
        red_cells,
    })
}

/// The grid of cells of `cell` µm from (`x0`, `y0`) to (`x1`, `y1`) µm, and one more around,
/// as `render`'s `Cells` lays it out.
fn cells(cell: f64, (x0, y0): (f64, f64), (x1, y1): (f64, f64)) -> CellGrid {
    let first = (
        (x0 / cell).floor() as i32 - 1,
        (y0 / cell).floor() as i32 - 1,
    );
    CellGrid {
        first,
        columns: (x1 / cell).floor() as i32 + 2 - first.0,
        rows: (y1 / cell).floor() as i32 + 2 - first.1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::he::{EOSIN, HAEMATOXYLIN, MOST_PIECES as CPU_PIECES, Piece, Stain};
    use crate::specimen::{Depth, LAYER, MOST_PIXELS};
    use crate::tiles::{Options, TILE};
    use crate::tissue::TissueConfig;
    use crate::{BlobConfig, Blobs, Glass, GlassConfig, Surface};
    use tetera_compute::kernels::sim::{self as kernels, defined};
    use tetera_compute::twin::{Comparison, Tolerance, compare};
    use tetera_compute::{CudaBackend, cuda_or_skip};

    /// A fake renderer, to see the hook work.
    #[derive(Debug)]
    struct Fake;

    impl Renderer for Fake {
        fn name(&self) -> &str {
            "the fake"
        }
        fn draw(&self, _: &dyn Specimen, _: &Patch) -> Option<Result<Transmittance>> {
            None
        }
    }

    #[test]
    fn a_hook_holds_the_first_renderer_installed_and_none_before() {
        let hook: Hook<dyn Renderer> = Hook::new();
        assert!(hook.get().is_none());
        assert!(hook.install(Arc::new(Fake)));
        assert!(!hook.install(Arc::new(Fake)), "the first stays");
        assert_eq!(
            hook.get().map(|r| r.name().to_owned()),
            Some("the fake".into())
        );
        assert!(format!("{hook:?}").contains("installed: true"));
    }

    #[test]
    fn until_one_is_installed_the_cpu_draws() {
        // No test installs the process's renderer: every other test's specimens are drawn on
        // the CPU, as they expect.
        assert!(renderer().is_none());
        assert!(Options::new().renderer.is_none());
    }

    /// The numbers a kernel defines as `name`, parsed.
    fn numbers<T: std::str::FromStr>(name: &str) -> Vec<T> {
        let texts = defined(name).unwrap_or_else(|| panic!("the kernels define no {name}"));
        texts
            .iter()
            .map(|t| t.parse().ok().unwrap_or_else(|| panic!("{name}: {t}")))
            .collect()
    }

    #[test]
    fn the_kernels_constants_are_the_models() {
        assert_eq!(numbers::<f64>("NUCLEUS_CELL"), [NUCLEUS_CELL]);
        assert_eq!(numbers::<f64>("RED_CELL_CELL"), [RED_CELL_CELL]);
        assert_eq!(numbers::<f64>("EDGE_UM"), [crate::he::EDGE_UM]);
        assert_eq!(numbers::<f32>("LAYER"), [LAYER]);
        assert_eq!(numbers::<f32>("HAEMATOXYLIN"), HAEMATOXYLIN);
        assert_eq!(numbers::<f32>("EOSIN"), EOSIN);
        assert_eq!(
            (MOST_PIECES, kernels::MOST_PIXELS),
            (CPU_PIECES, MOST_PIXELS)
        );
    }

    /// A section in two pieces, folded, stained unevenly, its seed `seed`.
    fn section_config(seed: u64) -> TissueConfig {
        TissueConfig {
            seed,
            folds: true,
            pieces: vec![
                Piece {
                    centre: [900.0, 1_100.0],
                    radii: [700.0, 400.0],
                },
                Piece {
                    centre: [2_000.0, 600.0],
                    radii: [500.0, 900.0],
                },
            ],
            stain: Stain {
                haematoxylin: 1.3,
                eosin: 0.8,
                nuclei: 0.7,
            },
            ..TissueConfig::default()
        }
    }

    fn cpu_tissue(config: TissueConfig) -> Tissue {
        Tissue::with(config, &Options::cpu()).unwrap()
    }

    #[test]
    fn a_tiles_grids_are_the_cpus_and_its_section_the_samples() {
        let patch = Patch {
            level: 2,
            first: (-3, 5),
            size: (256, 256),
            depth: Depth::Layers { first: 1, count: 3 },
        };
        let t = tile(&patch).unwrap();
        // 0.16 µm pixels from (-0.48, 0.8) to (40.48, 41.76) µm.
        assert_eq!(
            t.nuclei,
            CellGrid {
                first: (-2, -1),
                columns: 8,
                rows: 7
            }
        );
        assert_eq!(t.red_cells.first, (-2, -1));
        assert_eq!((t.points, t.depth), (1, Some((0.5, 2.0))));
        let whole = tile(&Patch {
            depth: Depth::Whole,
            ..patch
        });
        assert_eq!(whole.unwrap().depth, None);
        let s = section(cpu_tissue(section_config(3)).sample());
        assert_eq!((s.pieces, s.folds, s.stain), (2, true, [1.3, 0.8, 0.7]));
        assert_eq!(s.piece[1], [2_000.0, 600.0, 500.0, 900.0]);
        assert_eq!(s.piece[2], [0.0; 4], "the rest left empty");
    }

    #[test]
    fn grids_too_large_are_left_to_the_cpu() {
        let huge = Patch {
            level: 8,
            first: (0, 0),
            size: (5_000, 5_000),
            depth: Depth::Whole,
        };
        assert!(tile(&huge).is_none());
    }

    // The twins, on a CUDA device.

    /// The bound a tile of transmittance keeps to its CPU twin's: each value within 2 × 10⁻⁶
    /// of it, and 10⁻⁵ of itself. Only CUDA's sines, cosines, arctangents and power differ
    /// from the CPU's, in their last bits; every nucleus and red cell, the tissue and its
    /// thickness are the CPU's to the bit.
    const BOUND: Tolerance = Tolerance {
        absolute: 2e-6,
        relative: 1e-5,
    };

    fn flat(t: &Transmittance) -> Vec<f32> {
        t.rgb.iter().flatten().copied().collect()
    }

    /// `patch` of `tissue`, drawn by `sim` and by the CPU, compared.
    fn twins(sim: &Sim, tissue: &Tissue, patch: &Patch) -> Comparison {
        let gpu = draw(sim, tissue.sample(), patch)
            .unwrap()
            .expect("room for a tile");
        let cpu = tissue.draw(patch).unwrap();
        assert_eq!((gpu.width, gpu.height), (cpu.width, cpu.height));
        compare(&flat(&cpu), &flat(&gpu), BOUND).unwrap()
    }

    /// Patches at every few levels, whole and sliced, over tissue and its edge.
    fn patches() -> Vec<Patch> {
        let tile = |level: u8, at: (f64, f64), depth| {
            let pixel = crate::FINEST * f64::from(1u32 << level);
            Patch {
                level,
                first: ((at.0 / pixel) as i64, (at.1 / pixel) as i64),
                size: (TILE, TILE),
                depth,
            }
        };
        let slice = Depth::Layers { first: 2, count: 3 };
        vec![
            tile(0, (1_000.0, 1_000.0), Depth::Whole),
            tile(0, (1_000.0, 1_000.0), slice),
            tile(2, (300.0, 1_100.0), Depth::Whole),
            tile(3, (1_500.0, 700.0), slice),
            tile(5, (0.0, 0.0), Depth::Whole),
            tile(8, (-1_000.0, -1_000.0), Depth::Whole),
        ]
    }

    fn sim(gpu: &CudaBackend) -> Sim {
        Sim::new(gpu).unwrap()
    }

    #[test]
    fn tissue_drawn_on_the_gpu_is_its_cpu_twin() {
        let gpu = cuda_or_skip!();
        let sim = sim(&gpu);
        for (seed, config) in [
            (0, TissueConfig::default()),
            (1, section_config(1)),
            (2, section_config(77)),
        ] {
            let tissue = cpu_tissue(config);
            for patch in patches() {
                let c = twins(&sim, &tissue, &patch);
                eprintln!("{seed}: {patch:?}: {c}");
                c.check()
                    .unwrap_or_else(|e| panic!("{seed}, {patch:?}: {e}"));
            }
        }
    }

    #[test]
    fn a_tilted_section_and_a_thin_slice_too() {
        let gpu = cuda_or_skip!();
        let sim = sim(&gpu);
        let tissue = cpu_tissue(TissueConfig {
            thickness: 3.2,
            surface: Surface {
                tilt: [2.0, -1.0],
                ..Surface::default()
            },
            ..section_config(5)
        });
        for depth in [
            Depth::Layers { first: 0, count: 1 },
            Depth::Layers { first: 6, count: 1 },
            Depth::Layers { first: 9, count: 4 },
        ] {
            let patch = Patch {
                level: 1,
                first: (12_000, 12_500),
                size: (TILE, TILE),
                depth,
            };
            twins(&sim, &tissue, &patch).check().unwrap();
        }
    }

    #[test]
    fn a_tile_drawn_twice_is_the_same_bits() {
        let gpu = cuda_or_skip!();
        let sim = sim(&gpu);
        let tissue = cpu_tissue(section_config(9));
        let patch = patches()[2];
        let first = draw(&sim, tissue.sample(), &patch).unwrap().unwrap();
        let again = draw(&sim, tissue.sample(), &patch).unwrap().unwrap();
        assert_eq!(first, again);
    }

    #[test]
    fn the_renderer_draws_tissue_and_leaves_the_rest_to_the_cpu() {
        let gpu = cuda_or_skip!();
        let renderer = Arc::new(GpuRenderer::new(sim(&gpu)));
        let options = Options {
            renderer: Some(renderer.clone()),
            ..Options::cpu()
        };
        let tissue = Tissue::with(section_config(4), &options).unwrap();
        assert_eq!(tissue.renderer(), Some("the GPU"));
        let patch = patches()[0];
        assert!(renderer.draw(&tissue, &patch).is_some());
        let blobs = Blobs::with(BlobConfig::default(), &options).unwrap();
        assert!(renderer.draw(&blobs, &patch).is_none(), "blobs on the CPU");
        let glass = Glass::new(GlassConfig::default()).unwrap();
        assert!(renderer.draw(&glass, &patch).is_none(), "glass on the CPU");
        // A view through the cache, drawn on the GPU, is the CPU's within the bound.
        let view = crate::View::new(tetera_core::PointUm::new(1_000.0, 1_000.0), 300, 200, 0.3);
        let cpu = cpu_tissue(section_config(4)).render(&view).unwrap();
        let drawn = tissue.render(&view).unwrap();
        compare(&flat(&cpu), &flat(&drawn), BOUND)
            .unwrap()
            .check()
            .unwrap();
    }

    #[test]
    fn a_patch_out_of_reach_is_refused_as_the_cpu_refuses_it() {
        let gpu = cuda_or_skip!();
        let sim = sim(&gpu);
        let tissue = cpu_tissue(TissueConfig::default());
        let far = Patch {
            level: 8,
            first: (1 << 40, 0),
            size: (TILE, TILE),
            depth: Depth::Whole,
        };
        let gpu_says = draw(&sim, tissue.sample(), &far).unwrap_err();
        let cpu_says = tissue.draw(&far).unwrap_err();
        assert_eq!(gpu_says.to_string(), cpu_says.to_string());
    }

    #[test]
    fn the_broken_kernel_is_caught() {
        let gpu = cuda_or_skip!();
        let broken = Sim::broken(&gpu).unwrap();
        let tissue = cpu_tissue(section_config(1));
        // Points at their squares' corners: off by half a point everywhere there is
        // structure, past the bound.
        let c = twins(&broken, &tissue, &patches()[0]);
        assert!(!c.passes(), "the fault went unseen: {c}");
    }

    // The targets' twins (P3.08).

    fn cpu_target(kind: TargetKind) -> Target {
        let config = crate::TargetConfig {
            centre: [2_000.0, -3_000.0],
            ..crate::TargetConfig::default()
        };
        Target::with(kind, config, &Options::cpu()).unwrap()
    }

    /// Tiles of a target at the levels a camera takes, over its lines, its patches, their
    /// edges and the glass beyond, whole and sliced.
    fn target_patches(kind: TargetKind) -> Vec<Patch> {
        let at = |level: u8, (x, y): (f64, f64), depth| {
            let pixel = crate::FINEST * f64::from(1u32 << level);
            Patch {
                level,
                first: (
                    ((2_000.0 + x) / pixel).floor() as i64 - i64::from(TILE / 2),
                    ((-3_000.0 + y) / pixel).floor() as i64 - i64::from(TILE / 2),
                ),
                size: (TILE, TILE),
                depth,
            }
        };
        let slice = Depth::Layers { first: 0, count: 1 };
        let above = Depth::Layers { first: 1, count: 1 };
        let edge = match kind {
            TargetKind::Micrometer => (995.0, -1_000.0),
            TargetKind::ColourChart => (-450.0 - 75.0, 270.0 + 75.0),
        };
        vec![
            at(0, (3.0, 0.5), Depth::Whole),
            at(2, (0.0, 0.0), Depth::Whole),
            at(3, (-100.0, 90.0), slice),
            at(3, edge, Depth::Whole),
            at(5, (0.0, 0.0), above),
            at(6, (500.0, -2_000.0), Depth::Whole),
        ]
    }

    /// `patch` of `target`, drawn by `sim` and by the CPU, compared.
    fn target_twins(sim: &Sim, target: &Target, patch: &Patch) -> Comparison {
        let gpu = draw_target(sim, target, patch)
            .unwrap()
            .expect("room for a tile");
        let cpu = target.draw(patch).unwrap();
        assert_eq!((gpu.width, gpu.height), (cpu.width, cpu.height));
        compare(&flat(&cpu), &flat(&gpu), BOUND).unwrap()
    }

    #[test]
    fn the_targets_constants_are_the_cpus() {
        assert_eq!(
            numbers::<f64>("MICROMETER_PITCH"),
            [targets::MICROMETER_PITCH]
        );
        assert_eq!(
            numbers::<f32>("MICROMETER_LINE"),
            [targets::MICROMETER_LINE]
        );
        assert_eq!(
            numbers::<f32>("MICROMETER_LINE_T"),
            [targets::MICROMETER_LINE_T]
        );
        assert_eq!(
            numbers::<f64>("MICROMETER_HALF"),
            [targets::MICROMETER_HALF]
        );
        assert_eq!(numbers::<usize>("CHART_COLUMNS"), [targets::CHART_COLUMNS]);
        assert_eq!(numbers::<usize>("CHART_ROWS"), [targets::CHART_ROWS]);
        assert_eq!(numbers::<f32>("PATCH"), [targets::PATCH]);
        assert_eq!(numbers::<f64>("PATCH_PITCH"), [targets::PATCH_PITCH]);
        assert_eq!(kernels::CHART_PATCHES, CHART.len());
    }

    #[test]
    fn a_target_drawn_on_the_gpu_is_its_cpu_twin() {
        let gpu = cuda_or_skip!();
        let sim = sim(&gpu);
        for kind in [TargetKind::Micrometer, TargetKind::ColourChart] {
            let target = cpu_target(kind);
            for patch in target_patches(kind) {
                let c = target_twins(&sim, &target, &patch);
                eprintln!("{kind:?}: {patch:?}: {c}");
                c.check()
                    .unwrap_or_else(|e| panic!("{kind:?}, {patch:?}: {e}"));
            }
        }
    }

    #[test]
    fn the_renderer_draws_the_targets_through_their_cache() {
        let gpu = cuda_or_skip!();
        let renderer = Arc::new(GpuRenderer::new(sim(&gpu)));
        let options = Options {
            renderer: Some(renderer.clone()),
            ..Options::cpu()
        };
        for kind in [TargetKind::Micrometer, TargetKind::ColourChart] {
            let config = *cpu_target(kind).config();
            let target = Target::with(kind, config, &options).unwrap();
            assert_eq!(target.renderer(), Some("the GPU"));
            assert!(renderer.draw(&target, &target_patches(kind)[0]).is_some());
            let view = crate::View::new(
                tetera_core::PointUm::new(1_900.0, -3_050.0),
                300,
                200,
                0.345,
            );
            let cpu = cpu_target(kind).render(&view).unwrap();
            let drawn = target.render(&view).unwrap();
            compare(&flat(&cpu), &flat(&drawn), BOUND)
                .unwrap()
                .check()
                .unwrap();
        }
    }

    #[test]
    fn the_broken_target_kernel_is_caught() {
        let gpu = cuda_or_skip!();
        let broken = Sim::broken(&gpu).unwrap();
        // The micrometer's lines along x half a pitch off, the chart's patches a column over.
        for (kind, k) in [(TargetKind::Micrometer, 0), (TargetKind::ColourChart, 2)] {
            let target = cpu_target(kind);
            let c = target_twins(&broken, &target, &target_patches(kind)[k]);
            assert!(!c.passes(), "{kind:?}: the fault went unseen: {c}");
        }
    }
}
