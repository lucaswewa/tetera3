//! Tiles: a specimen drawn in tiles of [`TILE`] × [`TILE`] pixels at levels of detail, kept in
//! an LRU cache within a budget of bytes, and a view resampled from them. The cache and the
//! keys are ported from Tetera's simulator; the drawing and the resampling are new.
//!
//! **Levels.** Level ℓ's pixel is [`FINEST`] × 2^ℓ µm: from 0.04 µm, finer than a 50×
//! objective's sampling, to [`COARSEST`]'s 10.24 µm, whose tiles are 2.6 mm across. A view
//! takes the level just finer than its pixel and averages the level's pixels each of its own
//! covers, a box filter, so that detail finer than a pixel shows as its average at any scale.
//!
//! **Bands.** A view is resampled a row of tiles at a time, so it holds only the tiles its
//! rows of pixels need at once, however large it is.
//!
//! **Drawing.** A tile missing from the cache is drawn by the specimen's renderer, if it has
//! one that draws its kind, or by the CPU, with the cache's lock let go: a view's missing
//! tiles are drawn together, in parallel. Two views that miss the same tile at once both draw
//! it, to the same bits, and the cache keeps one.

use crate::specimen::{Depth, Patch, Renderer, Specimen, Transmittance, View};
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tetera_core::{Error, Result};

/// A tile's side, pixels.
pub const TILE: u32 = 256;
/// Level 0's pixel, µm: finer than a 50× objective's sampling of 0.048 µm.
pub const FINEST: f64 = 0.04;
/// The coarsest level: its pixel is 10.24 µm, and its tile 2.6 mm across. A coarser view is
/// averaged from it.
pub const COARSEST: u8 = 8;
/// The bytes a tile holds: each pixel's transmittance, three `f32`s.
pub const TILE_BYTES: u64 = TILE as u64 * TILE as u64 * 12;
/// The most tiles a view may need.
pub const MOST_TILES: u64 = 4096;
/// The most tiles a view may need at once, for the rows of pixels it resamples together:
/// 192 MiB of them.
pub const MOST_AT_ONCE: u64 = 256;
/// The cache's budget unless a specimen is made with another, bytes: 170 tiles.
pub const DEFAULT_CACHE: u64 = 128 << 20;

/// The level just finer than `pixel` µm, or the coarsest, from which a view of that pixel is
/// resampled. A pixel within a part in a billion of a level's takes that level.
pub fn level_for(pixel: f64) -> u8 {
    (0..=COARSEST)
        .rev()
        .find(|&level| FINEST * f64::from(1u32 << level) <= pixel * (1.0 + 1e-9))
        .unwrap_or(0)
}

/// A tile's key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileKey {
    /// Its level of detail: level ℓ's pixel is [`FINEST`] × 2^ℓ µm.
    pub level: u8,
    /// Its column on the slide, tiles from the origin.
    pub column: i32,
    /// Its row.
    pub row: i32,
    /// The depths it takes in.
    pub depth: Depth,
}

impl TileKey {
    /// Its pixel, µm.
    pub fn pixel(&self) -> f64 {
        FINEST * f64::from(1u32 << self.level.min(COARSEST))
    }

    /// The patch of its level it is.
    pub fn patch(&self) -> Patch {
        Patch {
            level: self.level,
            first: (
                i64::from(self.column) * i64::from(TILE),
                i64::from(self.row) * i64::from(TILE),
            ),
            size: (TILE, TILE),
            depth: self.depth,
        }
    }
}

/// What a cache has done.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CacheStats {
    /// Tiles found.
    pub hits: u64,
    /// Tiles made.
    pub misses: u64,
    /// Tiles let go to stay within the budget.
    pub evictions: u64,
    /// Tiles held.
    pub tiles: usize,
    /// Bytes they hold.
    pub bytes: u64,
}

/// An LRU cache of tiles within a budget of bytes, each tile the same size.
#[derive(Debug)]
pub struct TileCache<V> {
    budget: u64,
    tile_bytes: u64,
    tiles: HashMap<TileKey, (V, u64)>,
    clock: u64,
    stats: CacheStats,
}

impl<V: Clone> TileCache<V> {
    /// A cache of tiles of `tile_bytes` each, within `budget` bytes: room for one at least.
    pub fn new(budget: u64, tile_bytes: u64) -> Result<Self> {
        if tile_bytes == 0 || budget < tile_bytes {
            return Err(Error::invalid_argument(format!(
                "a budget of {budget} bytes for tiles of {tile_bytes}: it holds one at least"
            )));
        }
        Ok(Self {
            budget,
            tile_bytes,
            tiles: HashMap::new(),
            clock: 0,
            stats: CacheStats::default(),
        })
    }

    /// How many tiles it holds at most.
    pub fn capacity(&self) -> u64 {
        self.budget / self.tile_bytes
    }

    /// The tile for `key`, if it holds it, which is then its most recently used.
    pub fn get(&mut self, key: &TileKey) -> Option<V> {
        self.clock += 1;
        let (tile, used) = self.tiles.get_mut(key)?;
        *used = self.clock;
        self.stats.hits += 1;
        Some(tile.clone())
    }

    /// Keeps `tile`, made for `key`, letting the least recently used go first if the budget
    /// is full. One for `key` already kept is replaced.
    pub fn insert(&mut self, key: TileKey, tile: V) {
        self.clock += 1;
        self.stats.misses += 1;
        if let Some(kept) = self.tiles.get_mut(&key) {
            *kept = (tile, self.clock);
            return;
        }
        while self.tiles.len() as u64 >= self.capacity() {
            let oldest = *self
                .tiles
                .iter()
                // The least recently used; of a tie, which can't happen, the least key.
                .min_by_key(|(key, (_, used))| (*used, **key))
                .map(|(key, _)| key)
                .expect("a full cache holds a tile");
            self.tiles.remove(&oldest);
            self.stats.evictions += 1;
        }
        self.tiles.insert(key, (tile, self.clock));
    }

    /// The tile for `key`: found, or made by `make` and kept. A tile `make` fails to make
    /// isn't kept.
    pub fn get_or_make(
        &mut self,
        key: TileKey,
        make: impl FnOnce(&TileKey) -> Result<V>,
    ) -> Result<V> {
        if let Some(tile) = self.get(&key) {
            return Ok(tile);
        }
        let tile = make(&key)?;
        self.insert(key, tile.clone());
        Ok(tile)
    }

    /// What it has done, and holds.
    pub fn stats(&self) -> CacheStats {
        CacheStats {
            tiles: self.tiles.len(),
            bytes: self.tiles.len() as u64 * self.tile_bytes,
            ..self.stats
        }
    }

    /// Whether it holds `key`'s tile.
    pub fn holds(&self, key: &TileKey) -> bool {
        self.tiles.contains_key(key)
    }
}

/// What a specimen is made with: its cache's budget, and what draws its tiles.
#[derive(Debug, Clone)]
pub struct Options {
    /// The bytes its cache of tiles may hold: one tile's, [`TILE_BYTES`], at least.
    pub cache: u64,
    /// What draws its tiles, if not the CPU.
    pub renderer: Option<Arc<dyn Renderer>>,
}

impl Options {
    /// The default cache, [`DEFAULT_CACHE`], and the renderer [`crate::gpu::renderer`] gives,
    /// if any.
    pub fn new() -> Self {
        Self {
            cache: DEFAULT_CACHE,
            renderer: crate::gpu::renderer(),
        }
    }

    /// The default cache, and the CPU to draw.
    pub fn cpu() -> Self {
        Self {
            cache: DEFAULT_CACHE,
            renderer: None,
        }
    }
}

impl Default for Options {
    fn default() -> Self {
        Self::new()
    }
}

/// A specimen's tiles: drawn by its renderer or the CPU, kept in its cache, and resampled to
/// any view.
#[derive(Debug)]
pub struct Tiles {
    cache: Mutex<TileCache<Arc<Transmittance>>>,
    renderer: Option<Arc<dyn Renderer>>,
}

impl Tiles {
    /// Tiles kept and drawn as `options` says.
    pub fn new(options: &Options) -> Result<Self> {
        Ok(Self {
            cache: Mutex::new(TileCache::new(options.cache, TILE_BYTES)?),
            renderer: options.renderer.clone(),
        })
    }

    /// What its cache has done, and holds.
    pub fn stats(&self) -> CacheStats {
        self.lock().stats()
    }

    /// Its renderer's name, if it has one.
    pub fn renderer(&self) -> Option<&str> {
        self.renderer.as_deref().map(|r| r.name())
    }

    /// The cache, whose tiles stay whole if a thread holding it panicked: it is only ever
    /// held to find or keep a tile.
    fn lock(&self) -> MutexGuard<'_, TileCache<Arc<Transmittance>>> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The tiles of `specimen` for `keys`, in their order: found, or drawn in parallel and
    /// kept.
    pub fn tiles(
        &self,
        specimen: &dyn Specimen,
        keys: &[TileKey],
    ) -> Result<Vec<Arc<Transmittance>>> {
        let mut found: Vec<Option<Arc<Transmittance>>> = {
            let mut cache = self.lock();
            keys.iter().map(|key| cache.get(key)).collect()
        };
        let missing: Vec<usize> = (0..keys.len()).filter(|&k| found[k].is_none()).collect();
        let drawn: Vec<Result<Transmittance>> = missing
            .par_iter()
            .map(|&k| self.draw(specimen, &keys[k]))
            .collect();
        let mut cache = self.lock();
        for (k, tile) in missing.into_iter().zip(drawn) {
            let tile = Arc::new(tile?);
            cache.insert(keys[k], Arc::clone(&tile));
            found[k] = Some(tile);
        }
        Ok(found
            .into_iter()
            .map(|tile| tile.expect("each tile found or drawn"))
            .collect())
    }

    /// `key`'s tile of `specimen`, drawn by the renderer if it draws it, or by the CPU.
    fn draw(&self, specimen: &dyn Specimen, key: &TileKey) -> Result<Transmittance> {
        let patch = key.patch();
        let rendered = self
            .renderer
            .as_ref()
            .and_then(|r| r.draw(specimen, &patch).map(|drawn| (r.name(), drawn)));
        let (by, tile) = match rendered {
            Some((name, drawn)) => (
                name,
                drawn.map_err(|e| e.context(format!("drawing a tile with {name}")))?,
            ),
            None => ("the CPU", specimen.draw(&patch)?),
        };
        let pixels = TILE as usize * TILE as usize;
        if (tile.width, tile.height) != (TILE, TILE) || tile.rgb.len() != pixels {
            return Err(Error::internal(format!(
                "{by} drew a tile of {} × {} pixels with {} values: a tile is {TILE} × {TILE}",
                tile.width,
                tile.height,
                tile.rgb.len()
            )));
        }
        Ok(tile)
    }

    /// `view` of `specimen`: each pixel the average of the pixels of the level just finer
    /// that it covers, resampled a band of tiles at a time.
    pub fn render(&self, specimen: &dyn Specimen, view: &View) -> Result<Transmittance> {
        view.check()?;
        let level = view.level();
        let level_pixel = FINEST * f64::from(1u32 << level);
        let xs = Axis::new(view.origin.x, view.pixel, view.width, level_pixel);
        let ys = Axis::new(view.origin.y, view.pixel, view.height, level_pixel);
        let tile = i64::from(TILE);
        let columns = xs.first[0].div_euclid(tile)..=xs.last().div_euclid(tile);
        let rows = ys.first[0].div_euclid(tile)..=ys.last().div_euclid(tile);
        let across = (columns.end() - columns.start() + 1) as u64;
        let down = (rows.end() - rows.start() + 1) as u64;
        // The most tile rows one row of pixels spans.
        let deepest = (0..view.height as usize)
            .map(|j| {
                let last = ys.first[j] + ys.shares[j].len() as i64 - 1;
                (last.div_euclid(tile) - ys.first[j].div_euclid(tile) + 1) as u64
            })
            .max()
            .unwrap_or(1);
        if across * down > MOST_TILES || across * deepest > MOST_AT_ONCE {
            return Err(Error::invalid_argument(format!(
                "a view of {} × {} pixels of {} µm needs {} tiles of level {level}, {} at once: at most {MOST_TILES}, and {MOST_AT_ONCE} at once; draw it in parts",
                view.width,
                view.height,
                view.pixel,
                across * down,
                across * deepest
            )));
        }
        // Each tile column's place in a row of tiles, and each view column's tiles and their
        // pixels, found once.
        let first_column = *columns.start();
        let reads: Vec<Vec<(usize, usize, f64)>> = (0..view.width as usize)
            .map(|i| {
                xs.shares[i]
                    .iter()
                    .enumerate()
                    .map(|(dk, &share)| {
                        let k = xs.first[i] + dk as i64;
                        let column = (k.div_euclid(tile) - first_column) as usize;
                        (column, k.rem_euclid(tile) as usize, share)
                    })
                    .collect()
            })
            .collect();

        // The rows of tiles held, from the first one still needed.
        let mut held: Vec<(i64, Vec<Arc<Transmittance>>)> = Vec::new();
        let mut rgb = Vec::with_capacity(view.width as usize * view.height as usize);
        // The last tile row a row of pixels needs.
        let last_row = |j: usize| (ys.first[j] + ys.shares[j].len() as i64 - 1).div_euclid(tile);
        let mut j = 0;
        while j < view.height as usize {
            // The pixel rows whose last tile row is this one's: all they need is then held.
            let band_row = last_row(j);
            let band_end = (j..view.height as usize)
                .find(|&k| last_row(k) != band_row)
                .unwrap_or(view.height as usize);
            let need_from = ys.first[j].div_euclid(tile);
            held.retain(|(row, _)| *row >= need_from);
            let have_to = held.last().map_or(need_from - 1, |(row, _)| *row);
            for row in (have_to + 1).max(need_from)..=band_row {
                let keys: Vec<TileKey> = columns
                    .clone()
                    .map(|column| TileKey {
                        level,
                        column: column as i32,
                        row: row as i32,
                        depth: view.depth,
                    })
                    .collect();
                held.push((row, self.tiles(specimen, &keys)?));
            }
            let first_held = held[0].0;
            let band: Vec<Vec<[f32; 3]>> = (j..band_end)
                .into_par_iter()
                .map(|j| {
                    let lines: Vec<(&[Arc<Transmittance>], usize, f64)> = ys.shares[j]
                        .iter()
                        .enumerate()
                        .map(|(dl, &share)| {
                            let l = ys.first[j] + dl as i64;
                            let row = (l.div_euclid(tile) - first_held) as usize;
                            (held[row].1.as_slice(), l.rem_euclid(tile) as usize, share)
                        })
                        .collect();
                    reads
                        .iter()
                        .map(|read| {
                            let mut sum = [0.0f64; 3];
                            for &(tiles, line, wy) in &lines {
                                for &(column, k, wx) in read {
                                    let t = tiles[column].rgb[line * TILE as usize + k];
                                    let w = wy * wx;
                                    for (s, v) in sum.iter_mut().zip(t) {
                                        *s += w * f64::from(v);
                                    }
                                }
                            }
                            sum.map(|v| v as f32)
                        })
                        .collect()
                })
                .collect();
            rgb.extend(band.into_iter().flatten());
            j = band_end;
        }
        Ok(Transmittance {
            width: view.width,
            height: view.height,
            rgb,
        })
    }
}

/// One axis of a view's resampling: for each of its pixels, the first of the level's pixels it
/// covers, and the share of it each covers, from that one on.
struct Axis {
    first: Vec<i64>,
    shares: Vec<Vec<f64>>,
}

impl Axis {
    /// `count` pixels of `pixel` µm from `origin`, over a level's of `level` µm.
    fn new(origin: f64, pixel: f64, count: u32, level: f64) -> Self {
        // A pixel's edge in the level's pixels; on one of theirs, if within a millionth.
        let edge = |i: u32| {
            let u = (origin + f64::from(i) * pixel) / level;
            if (u - u.round()).abs() < 1e-6 {
                u.round()
            } else {
                u
            }
        };
        let (mut first, mut shares) = (Vec::new(), Vec::new());
        for i in 0..count {
            let (from, to) = (edge(i), edge(i + 1));
            let (k0, k1) = (from.floor(), (to.ceil() - 1.0).max(from.floor()));
            let span = to - from;
            first.push(k0 as i64);
            shares.push(
                (0..=(k1 - k0) as i64)
                    .map(|dk| {
                        let k = k0 + dk as f64;
                        ((k + 1.0).min(to) - k.max(from)) / span
                    })
                    .collect(),
            );
        }
        Self { first, shares }
    }

    /// The last of the level's pixels it covers.
    fn last(&self) -> i64 {
        let n = self.first.len() - 1;
        self.first[n] + self.shares[n].len() as i64 - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::specimen::{Area, Kind, Nucleus};
    use crate::surface::Surface;
    use std::any::Any;
    use std::sync::atomic::{AtomicU64, Ordering};
    use tetera_core::PointUm;

    fn key(column: i32) -> TileKey {
        TileKey {
            level: 3,
            column,
            row: -2,
            depth: Depth::Whole,
        }
    }

    #[test]
    fn a_tile_covers_its_place_at_its_level() {
        let k = TileKey {
            level: 3,
            column: 2,
            row: -1,
            depth: Depth::Layers { first: 5, count: 3 },
        };
        assert!((k.pixel() - 0.32).abs() < 1e-12);
        let p = k.patch();
        assert_eq!((p.first, p.size, p.level), ((512, -256), (256, 256), 3));
        let origin = p.origin();
        assert!((origin.x - 163.84).abs() < 1e-9 && (origin.y + 81.92).abs() < 1e-9);
        assert_eq!(p.depth, Depth::Layers { first: 5, count: 3 });
        assert_eq!(key(0).patch().depth, Depth::Whole);
        let coarsest = TileKey { level: 200, ..k };
        assert_eq!(
            coarsest.pixel(),
            FINEST * 256.0,
            "no coarser than the coarsest"
        );
    }

    #[test]
    fn a_sampling_takes_the_level_just_finer() {
        assert_eq!(level_for(0.048), 0, "50×");
        assert_eq!(level_for(0.12), 1, "20×: 0.08 µm");
        assert_eq!(level_for(0.48), 3, "5×: 0.32 µm");
        assert_eq!(level_for(0.08), 1, "exactly a level");
        assert_eq!(
            level_for(0.32 * (1.0 - 1e-12)),
            3,
            "a level, but for rounding"
        );
        assert_eq!(level_for(0.01), 0, "finer than the finest");
        assert_eq!(level_for(1e9), COARSEST);
    }

    #[test]
    fn a_budget_holds_one_tile_at_least() {
        assert!(TileCache::<u8>::new(99, 100).is_err());
        assert!(TileCache::<u8>::new(100, 0).is_err());
        assert_eq!(TileCache::<u8>::new(350, 100).unwrap().capacity(), 3);
    }

    #[test]
    fn the_least_recently_used_tile_goes_first() {
        let mut cache = TileCache::new(300, 100).unwrap();
        let made = std::cell::Cell::new(0);
        let get = |cache: &mut TileCache<i32>, column| {
            cache
                .get_or_make(key(column), |k| {
                    made.set(made.get() + 1);
                    Ok(k.column * 10)
                })
                .unwrap()
        };
        assert_eq!(
            (get(&mut cache, 1), get(&mut cache, 2), get(&mut cache, 3)),
            (10, 20, 30)
        );
        assert_eq!(get(&mut cache, 1), 10, "found, and now the most recent");
        get(&mut cache, 4);
        assert!(!cache.holds(&key(2)), "the least recent went");
        assert!(cache.holds(&key(1)) && cache.holds(&key(3)) && cache.holds(&key(4)));
        get(&mut cache, 5);
        assert!(!cache.holds(&key(3)));
        assert_eq!(
            cache.stats(),
            CacheStats {
                hits: 1,
                misses: 5,
                evictions: 2,
                tiles: 3,
                bytes: 300
            }
        );
        assert_eq!(made.get(), 5);
    }

    #[test]
    fn a_tile_that_fails_to_be_made_is_not_kept() {
        let mut cache = TileCache::<i32>::new(200, 100).unwrap();
        assert!(
            cache
                .get_or_make(key(1), |_| Err(Error::hardware("no")))
                .is_err()
        );
        assert!(!cache.holds(&key(1)));
        assert_eq!(cache.get_or_make(key(1), |_| Ok(7)).unwrap(), 7);
        assert_eq!(cache.stats().misses, 1);
    }

    #[test]
    fn a_tile_kept_again_replaces_the_one_kept() {
        let mut cache = TileCache::<i32>::new(200, 100).unwrap();
        cache.insert(key(1), 1);
        cache.insert(key(1), 2);
        assert_eq!(cache.get(&key(1)), Some(2));
        assert_eq!(cache.stats().tiles, 1);
        assert_eq!(cache.stats().evictions, 0);
    }

    /// A specimen whose every pixel tells where it is: its column, its row and its level,
    /// as the tiles of a level hold them. It counts the patches it draws.
    #[derive(Debug, Default)]
    struct Places {
        drawn: AtomicU64,
    }

    impl Places {
        fn value(level: u8, k: i64, l: i64) -> [f32; 3] {
            [k as f32, l as f32, f32::from(level)]
        }
    }

    impl Specimen for Places {
        fn kind(&self) -> Kind {
            Kind::Glass
        }
        fn render(&self, _: &View) -> Result<Transmittance> {
            unreachable!("drawn by tiles alone")
        }
        fn draw(&self, patch: &Patch) -> Result<Transmittance> {
            patch.check()?;
            self.drawn.fetch_add(1, Ordering::Relaxed);
            let (w, h) = patch.size;
            Ok(Transmittance {
                width: w,
                height: h,
                rgb: (0..i64::from(h))
                    .flat_map(|l| {
                        (0..i64::from(w)).map(move |k| {
                            Self::value(patch.level, patch.first.0 + k, patch.first.1 + l)
                        })
                    })
                    .collect(),
            })
        }
        fn nuclei(&self, _: &Area) -> Result<Vec<Nucleus>> {
            Ok(Vec::new())
        }
        fn tissue(&self, _: PointUm) -> f32 {
            0.0
        }
        fn surface(&self) -> Surface {
            Surface::FLAT
        }
        fn thickness(&self, _: PointUm) -> f32 {
            0.0
        }
        fn cache(&self) -> CacheStats {
            CacheStats::default()
        }
        fn renderer(&self) -> Option<&str> {
            None
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    fn tiles() -> Tiles {
        Tiles::new(&Options::cpu()).unwrap()
    }

    /// The average of a level's places, each its pixel's index, from `from` to `to` level
    /// pixels: what a view's pixel over them holds.
    fn mean_place(from: f64, to: f64) -> f64 {
        // The integral of floor(u) from 0.
        let integral = |u: f64| {
            let n = u.floor();
            n * (n - 1.0) / 2.0 + n * (u - n)
        };
        (integral(to) - integral(from)) / (to - from)
    }

    #[test]
    fn a_view_on_a_levels_own_pixels_is_its_pixels_exactly() {
        let (specimen, tiles) = (Places::default(), tiles());
        // Level 2's pixels, 0.16 µm, from its pixel (−300, 200): across two tiles each way.
        let p = FINEST * 4.0;
        let view = View::new(PointUm::new(-300.0 * p, 200.0 * p), 300, 100, p);
        let t = tiles.render(&specimen, &view).unwrap();
        for j in 0..100u32 {
            for i in 0..300u32 {
                let want = Places::value(2, i64::from(i) - 300, i64::from(j) + 200);
                assert_eq!(t.at(i, j), want, "({i}, {j})");
            }
        }
        // Columns −2 and −1, and rows 0 and 1: four tiles, each drawn once.
        assert_eq!(specimen.drawn.load(Ordering::Relaxed), 4);
        assert_eq!(tiles.stats().misses, 4);
        let again = tiles.render(&specimen, &view).unwrap();
        assert_eq!(again, t);
        assert_eq!(specimen.drawn.load(Ordering::Relaxed), 4, "found");
        assert_eq!(tiles.stats().hits, 4);
    }

    #[test]
    fn a_view_on_a_tile_up_to_rounding_needs_that_tile_alone() {
        // Edges on tiles' edges, in µm, which a level's pixels divide only up to rounding.
        for level in [0, 3] {
            let p = FINEST * f64::from(1u32 << level);
            for k in -40..40 {
                let (specimen, tiles) = (Places::default(), tiles());
                let corner = f64::from(k * 256) * p;
                let view = View::new(PointUm::new(corner, -corner), 256, 256, p);
                let t = tiles.render(&specimen, &view).unwrap();
                assert_eq!(tiles.stats().misses, 1, "level {level}, tile {k}");
                let want = Places::value(level, i64::from(k) * 256, -i64::from(k) * 256);
                assert_eq!(t.at(0, 0), want, "level {level}, tile {k}");
            }
        }
    }

    #[test]
    fn a_coarser_view_averages_what_each_pixel_covers() {
        let (specimen, tiles) = (Places::default(), tiles());
        // Pixels of 1.5 level-0 pixels, from within one: each covers parts of two or three.
        let view = View::new(PointUm::new(10.5 * FINEST, -3.25 * FINEST), 400, 3, 0.06);
        assert_eq!(view.level(), 0);
        let t = tiles.render(&specimen, &view).unwrap();
        for j in 0..3u32 {
            for i in 0..400u32 {
                let (u, v) = (10.5 + 1.5 * f64::from(i), -3.25 + 1.5 * f64::from(j));
                let want = [mean_place(u, u + 1.5), mean_place(v, v + 1.5)];
                let got = t.at(i, j);
                assert!(
                    (f64::from(got[0]) - want[0]).abs() < 1e-3
                        && (f64::from(got[1]) - want[1]).abs() < 1e-3,
                    "({i}, {j}): {got:?} against {want:?}"
                );
            }
        }
    }

    #[test]
    fn a_view_finer_than_the_finest_level_takes_its_pixels_value() {
        let (specimen, tiles) = (Places::default(), tiles());
        let view = View::new(PointUm::new(0.0, 0.0), 16, 1, 0.01);
        let t = tiles.render(&specimen, &view).unwrap();
        let columns: Vec<f32> = (0..16).map(|i| t.at(i, 0)[0]).collect();
        assert_eq!(
            columns,
            [
                0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0
            ]
        );
    }

    #[test]
    fn a_view_coarser_than_the_coarsest_level_averages_it() {
        let (specimen, tiles) = (Places::default(), tiles());
        let p = FINEST * 256.0;
        // Pixels of 3 coarsest pixels: each averages three, from the view's corner.
        let view = View::new(PointUm::new(0.0, 0.0), 4, 2, 3.0 * p);
        assert_eq!(view.level(), COARSEST);
        let t = tiles.render(&specimen, &view).unwrap();
        for i in 0..4u32 {
            let want = 3.0 * i as f32 + 1.0;
            assert!((t.at(i, 1)[0] - want).abs() < 1e-4, "{i}: {:?}", t.at(i, 1));
            assert!((t.at(i, 1)[1] - 4.0).abs() < 1e-4);
            assert_eq!(t.at(i, 1)[2], f32::from(COARSEST));
        }
    }

    #[test]
    fn a_view_of_many_bands_holds_its_rows_in_order() {
        let (specimen, tiles) = (Places::default(), tiles());
        // 4.5 tiles down, a column of pixels each 1.25 level pixels: the bands meet within
        // pixels.
        let view = View::new(PointUm::new(0.0, -2.0 * FINEST), 2, 922, 1.25 * FINEST);
        let t = tiles.render(&specimen, &view).unwrap();
        for j in 0..922u32 {
            let v = -2.0 + 1.25 * f64::from(j);
            let want = mean_place(v, v + 1.25);
            assert!(
                (f64::from(t.at(0, j)[1]) - want).abs() < 1e-3,
                "{j}: {:?} against {want}",
                t.at(0, j)
            );
        }
        assert_eq!(
            specimen.drawn.load(Ordering::Relaxed),
            6,
            "rows −1 to 4, each once"
        );
    }

    #[test]
    fn a_view_that_needs_too_many_tiles_is_refused() {
        let (specimen, tiles) = (Places::default(), tiles());
        // 4000 pixels of 50 µm each way: 77 coarsest tiles a row, and 77 rows.
        let wide = View::new(PointUm::new(0.0, 0.0), 4000, 4000, 50.0);
        let e = tiles.render(&specimen, &wide).unwrap_err();
        assert!(e.message().contains("needs 5929 tiles of level 8"), "{e}");
        // One row of pixels across 306 coarsest tiles: few, but all at once.
        let long = View::new(PointUm::new(0.0, 0.0), 8000, 1, 100.0);
        let e = tiles.render(&specimen, &long).unwrap_err();
        assert!(
            e.message()
                .contains("needs 306 tiles of level 8, 306 at once"),
            "{e}"
        );
        assert_eq!(
            specimen.drawn.load(Ordering::Relaxed),
            0,
            "refused before drawing"
        );
        assert!(tiles.render(&specimen, &View { width: 0, ..long }).is_err());
    }

    #[test]
    fn a_cache_too_small_for_a_view_still_draws_it() {
        let specimen = Places::default();
        let tiles = Tiles::new(&Options {
            cache: TILE_BYTES * 2,
            renderer: None,
        })
        .unwrap();
        let p = FINEST;
        let view = View::new(PointUm::new(0.0, 0.0), 768, 512, p);
        let t = tiles.render(&specimen, &view).unwrap();
        assert_eq!(t.at(767, 511), Places::value(0, 767, 511));
        let stats = tiles.stats();
        assert_eq!((stats.misses, stats.tiles, stats.evictions), (6, 2, 4));
        assert_eq!(stats.bytes, 2 * TILE_BYTES);
        assert!(
            Tiles::new(&Options {
                cache: TILE_BYTES - 1,
                renderer: None
            })
            .is_err()
        );
    }

    /// A renderer that draws every tile as a place's, plus 1000 on its third channel, or
    /// declines, or fails.
    #[derive(Debug)]
    enum Fake {
        Draws,
        Declines,
        Fails,
        Wrong,
    }

    impl Renderer for Fake {
        fn name(&self) -> &str {
            "the fake"
        }
        fn draw(&self, specimen: &dyn Specimen, patch: &Patch) -> Option<Result<Transmittance>> {
            match self {
                Fake::Draws => Some(specimen.draw(patch).map(|mut t| {
                    t.rgb.iter_mut().for_each(|p| p[2] += 1000.0);
                    t
                })),
                Fake::Declines => None,
                Fake::Fails => Some(Err(Error::hardware("the device is gone"))),
                Fake::Wrong => Some(Ok(Transmittance::clear(8, 8))),
            }
        }
    }

    fn with(fake: Fake) -> Tiles {
        Tiles::new(&Options {
            cache: DEFAULT_CACHE,
            renderer: Some(Arc::new(fake)),
        })
        .unwrap()
    }

    #[test]
    fn a_renderer_draws_the_tiles_or_leaves_them_to_the_cpu() {
        let specimen = Places::default();
        let view = View::new(PointUm::new(0.0, 0.0), 4, 4, FINEST);
        let drawn = with(Fake::Draws);
        assert_eq!(drawn.renderer(), Some("the fake"));
        assert_eq!(
            drawn.render(&specimen, &view).unwrap().at(1, 2),
            [1.0, 2.0, 1000.0]
        );
        let declined = with(Fake::Declines);
        assert_eq!(
            declined.render(&specimen, &view).unwrap().at(1, 2),
            [1.0, 2.0, 0.0]
        );
        assert_eq!(tiles().renderer(), None);
        assert_eq!(Options::cpu().renderer.map(|r| r.name().to_owned()), None);
    }

    #[test]
    fn a_renderers_failure_is_the_views_and_nothing_is_kept() {
        let specimen = Places::default();
        let view = View::new(PointUm::new(0.0, 0.0), 4, 4, FINEST);
        let failing = with(Fake::Fails);
        let e = failing.render(&specimen, &view).unwrap_err();
        assert_eq!(e.message(), "the device is gone");
        assert_eq!(
            e.contexts().collect::<Vec<_>>(),
            ["drawing a tile with the fake"]
        );
        assert_eq!(failing.stats().tiles, 0);
        let wrong = with(Fake::Wrong);
        let e = wrong.render(&specimen, &view).unwrap_err();
        assert!(e.message().contains("the fake drew a tile of 8 × 8"), "{e}");
    }

    #[test]
    fn tiles_drawn_from_many_threads_are_drawn_once_each_when_found() {
        let (specimen, tiles) = (Places::default(), tiles());
        let view = View::new(PointUm::new(0.0, 0.0), 512, 512, FINEST);
        let first = tiles.render(&specimen, &view).unwrap();
        let drawn = specimen.drawn.load(Ordering::Relaxed);
        std::thread::scope(|s| {
            let handles: Vec<_> = (0..4)
                .map(|_| s.spawn(|| tiles.render(&specimen, &view).unwrap()))
                .collect();
            for h in handles {
                assert_eq!(h.join().unwrap(), first);
            }
        });
        assert_eq!(specimen.drawn.load(Ordering::Relaxed), drawn);
        assert_eq!(tiles.stats().hits, 16);
    }

    #[test]
    fn a_thread_that_panics_holding_the_cache_leaves_it_whole() {
        let (specimen, tiles) = (Places::default(), tiles());
        let view = View::new(PointUm::new(0.0, 0.0), 8, 8, FINEST);
        let before = tiles.render(&specimen, &view).unwrap();
        let panicked = std::thread::scope(|s| {
            s.spawn(|| {
                let _held = tiles.lock();
                panic!("a thread dies holding the cache");
            })
            .join()
        });
        assert!(panicked.is_err() && tiles.cache.is_poisoned());
        assert_eq!(tiles.render(&specimen, &view).unwrap(), before);
        assert_eq!(tiles.stats().hits, 1);
    }
}
