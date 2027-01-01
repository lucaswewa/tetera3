//! The deep-zoom pyramid (P4.04) against the mosaic it is drawn from, in the test's own
//! process: a mosaic of tiles cut from a picture with colour and detail everywhere, drawn a
//! band at a time into its pyramid, each tile a part of an artifact in the in-memory store
//! (P4.11), read back by its name as the data routes read it.
//!
//! - Each level, worked out here by halving the mosaic drawn whole: each tile is its pixels,
//!   with their overlap, encoded as the writer encodes them, byte for byte; decoded, within
//!   JPEG's loss of them; and the overview is its level, exactly.
//! - The parts' names, every level's, column's and row's, against the descriptor's geometry.
//! - The same pyramid, whatever the bands' height.
//! - The writer's memory, on a wide mosaic, bounded by its width and not its height.

use std::collections::BTreeSet;
use std::f64::consts::TAU;
use std::ops::Range;
use std::sync::Arc;
use tetera_ext_api::core::{Cancel, Clock, Id, ManualClock, PointPx, Result};
use tetera_ext_api::data::{
    Artifact, ArtifactKind, Dataset, DatasetKind, DatasetReader, DatasetSpec, MemoryStore,
    NewArtifact, Parts, Store,
};
use tetera_imaging::Image;
use tetera_jpeg::{Options, Pixels, Subsampling};
use tetera_stitch::dzi::{self, BAND_ROWS, Geometry, OVERLAP, Pyramid, TILE_SIZE, Writer};
use tetera_stitch::mosaic::{Layout, Mosaic};

/// How far a decoded tile's pixels may be from its level's, on average over its samples, in
/// 8-bit steps: JPEG's loss at the pyramid's quality, on this picture, at a level of at least
/// [`BLOCKS`] pixels each way.
const LOSS: f64 = 3.0;

/// The least side of a level whose decoded tiles are held to [`LOSS`]: two of JPEG's blocks,
/// whose colour, in 4:2:0, is of two by two pixels. A level smaller, a few pixels each way, is
/// held to its pixels encoded, byte for byte, alone.
const BLOCKS: u32 = 16;

/// The picture the tiles are cut from: fine detail in grey, along both axes, which JPEG keeps
/// at full size, so that a tile a pixel out shows; and colour that changes slowly, red across
/// and blue down, which 4:2:0 keeps at half its size, so that a tile in another's place
/// shows.
fn colour(x: f64, y: f64) -> [u8; 3] {
    let wave = |v: f64, period: f64, depth: f64| depth * (TAU * v / period).sin();
    let detail = wave(y, 29.0, 55.0) + wave(x, 31.0, 45.0);
    let byte = |v: f64| (128.0 + v).round().clamp(0.0, 255.0) as u8;
    [
        byte(detail + wave(x, 700.0, 25.0)),
        byte(detail),
        byte(detail + wave(y, 450.0, 25.0)),
    ]
}

/// `pixels`, RGB, `size` of them, as the writer encodes a tile.
fn encoded(pixels: &[u8], size: (u32, u32)) -> Vec<u8> {
    let pixels = Pixels::rgb(pixels, size.0, size.1, size.0 as usize * 3).expect("pixels");
    let options = Options::new(dzi::QUALITY, Subsampling::S420).expect("options");
    tetera_jpeg::encode(pixels, options).expect("a JPEG")
}

/// A grid of `columns × rows` tiles of `size`, neighbours overlapping by 15 %, each a fraction
/// of a pixel off its grid.
fn places(columns: u32, rows: u32, size: (u32, u32)) -> Vec<PointPx> {
    let step = |side: u32| (f64::from(side) * 0.85).round();
    (0..rows)
        .flat_map(|r| {
            (0..columns).map(move |c| {
                let k = f64::from(r * columns + c);
                PointPx::new(
                    f64::from(c) * step(size.0) + 0.37 * (1.3 * k).sin().abs(),
                    f64::from(r) * step(size.1) + 0.29 * (0.7 * k).cos().abs(),
                )
            })
        })
        .collect()
}

/// Tile `k` of `places`, of `size`: the picture from its place on, each pixel drawn once.
fn tile(places: &[PointPx], size: (u32, u32), k: usize) -> Result<Image<u8>> {
    let at = places[k];
    let mut samples = Vec::with_capacity(size.0 as usize * size.1 as usize * 3);
    for y in 0..size.1 {
        for x in 0..size.0 {
            samples.extend(colour(at.x + f64::from(x), at.y + f64::from(y)));
        }
    }
    Image::new(size.0, size.1, 3, samples)
}

/// The mosaic of `places`' tiles, of `size`.
fn mosaic(
    places: &[PointPx],
    size: (u32, u32),
) -> Mosaic<impl FnMut(usize) -> Result<Image<u8>> + '_> {
    let layout = Layout::new(places, size).expect("a layout");
    Mosaic::new(layout, move |k| tile(places, size, k))
}

/// The mosaic of `places`' tiles drawn whole, in one band: the pyramid's top level, as the
/// test works it out.
fn whole(places: &[PointPx], size: (u32, u32)) -> Image<u8> {
    let mut mosaic = mosaic(places, size);
    let (w, h) = mosaic.size();
    let rows = mosaic.band(0..h, &Cancel::new()).expect("the mosaic drawn");
    Image::new(w, h, 3, rows).expect("the mosaic")
}

/// `image` halved each way, rounding up: each pixel the mean of the two by two it covers, or
/// of those of them there are at its right and bottom edges, rounded to the nearest, a half
/// up. The test's own, not the writer's.
fn halved(image: &Image<u8>) -> Image<u8> {
    let (w, h) = (image.width(), image.height());
    Image::from_fn(w.div_ceil(2), h.div_ceil(2), 3, |x, y, c| {
        let (mut sum, mut n) = (0.0, 0.0);
        for yy in 2 * y..(2 * y + 2).min(h) {
            for xx in 2 * x..(2 * x + 2).min(w) {
                sum += f64::from(image.row(yy)[(xx * 3 + u32::from(c)) as usize]);
                n += 1.0;
            }
        }
        (sum / n + 0.5).floor() as u8
    })
    .expect("a level")
}

/// Every level of `geometry`'s pyramid of `top`, by its number: `top` halved again and again.
fn levels(geometry: &Geometry, top: Image<u8>) -> Vec<Image<u8>> {
    let mut levels = vec![top];
    while levels.len() < geometry.levels() as usize {
        let next = halved(levels.last().expect("a level"));
        levels.push(next);
    }
    levels.reverse();
    levels
}

/// The pixels of `image` over `across` and `down`, RGB, packed.
fn crop(image: &Image<u8>, across: &Range<u32>, down: &Range<u32>) -> Vec<u8> {
    let (from, to) = (across.start as usize * 3, across.end as usize * 3);
    down.clone()
        .flat_map(|y| image.row(y)[from..to].to_vec())
        .collect()
}

/// How far `a` is from `b`, on average over their samples.
fn mean_difference(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    let sum: u64 = (a.iter().zip(b))
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    sum as f64 / a.len().max(1) as f64
}

/// A pyramid written into the in-memory store, as `stitch` writes one.
struct Written {
    store: MemoryStore,
    dataset: Id<Dataset>,
    artifact: Id<Artifact>,
    parts: Parts,
    pyramid: Pyramid,
}

impl Written {
    fn reader(&self) -> Box<dyn DatasetReader> {
        self.store.read(self.dataset).expect("the dataset")
    }
}

/// `places`' tiles of `size`, their mosaic drawn `band` rows at a time into its pyramid,
/// written as an artifact in parts of a dataset in the in-memory store.
fn written(places: &[PointPx], size: (u32, u32), band: u32) -> Written {
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    let store = MemoryStore::new(clock);
    let project = store.ensure_project("dzi").expect("a project");
    let mut writer =
        (store.begin(project.id, DatasetSpec::new("tiled", DatasetKind::Scan))).expect("a dataset");
    let artifact = NewArtifact::new(dzi::ARTIFACT, ArtifactKind::Pyramid, dzi::MEDIA_TYPE);
    let mut parts = writer.attach_parts(artifact).expect("the pyramid begun");
    let mut mosaic = mosaic(places, size);
    let geometry = Geometry::of(mosaic.size()).expect("its geometry");
    let folder = dzi::folder(dzi::ARTIFACT);
    let sink = |name: &str, jpeg: &[u8]| parts.part(name, jpeg);
    let mut pyramid = Writer::new(geometry, &folder, dzi::QUALITY, sink).expect("a writer");
    dzi::draw(&mut mosaic, &mut pyramid, band, &Cancel::new(), |_, _| {}).expect("drawn");
    let pyramid = pyramid.finish().expect("the pyramid");
    let parts = parts
        .finish(pyramid.descriptor.as_bytes())
        .expect("its parts");
    let dataset = writer.finish().expect("the dataset").id;
    Written {
        store,
        dataset,
        artifact: parts.artifact.id,
        parts,
        pyramid,
    }
}

/// Tile (`column`, `row`) of `level`'s name, as the DZI format names it beside the
/// descriptor `mosaic.dzi`, and a viewer asks for it: the test's own, not the writer's.
fn name(level: u32, column: u32, row: u32) -> String {
    format!("mosaic_files/{level}/{column}_{row}.jpeg")
}

/// Which of its level's pixels tile (`column`, `row`) of a level `size` holds, across and
/// down, as a viewer reckons them from the descriptor: [`TILE_SIZE`] each way, and
/// [`OVERLAP`] more of its neighbours' on each side it has one. The test's own, not the
/// writer's.
fn reckoned(size: (u32, u32), column: u32, row: u32) -> (Range<u32>, Range<u32>) {
    let span = |n: u32, side: u32| {
        let start = n * TILE_SIZE - if n > 0 { OVERLAP } else { 0 };
        start..((n + 1) * TILE_SIZE + OVERLAP).min(side)
    };
    (span(column, size.0), span(row, size.1))
}

/// Tile (`column`, `row`) of `level`, read back by its name: its JPEG, and it decoded.
fn read_tile(
    reader: &dyn DatasetReader,
    artifact: Id<Artifact>,
    level: u32,
    column: u32,
    row: u32,
) -> (Vec<u8>, tetera_jpeg::Decoded) {
    let name = name(level, column, row);
    let jpeg = (reader.artifact_part(artifact, &name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    let decoded = tetera_jpeg::decode(&jpeg, 1 << 24).unwrap_or_else(|e| panic!("{name}: {e}"));
    (jpeg, decoded)
}

#[test]
fn each_level_is_the_one_above_halved_and_its_tiles_make_it_up() {
    let size = (300, 220);
    let places = places(4, 3, size);
    let written = written(&places, size, BAND_ROWS);
    let geometry = written.pyramid.geometry;
    let levels = levels(&geometry, whole(&places, size));
    assert_eq!(geometry.size, (1_065, 594), "the mosaic's size");
    // Its levels from a pixel up: 1,065 wide wants 11 halvings, as 2¹¹ = 2,048 ≥ 1,065.
    assert_eq!((geometry.top(), geometry.levels()), (11, 12));
    for (number, level) in levels.iter().enumerate() {
        let size = (level.width(), level.height());
        assert_eq!(
            geometry.size_at(number as u32),
            size,
            "level {number}'s size"
        );
    }
    let reader = written.reader();
    let mut worst = vec![(0.0, String::new()); geometry.levels() as usize];
    for level in 0..geometry.levels() {
        let reference = &levels[level as usize];
        let (w, h) = geometry.size_at(level);
        let (columns, rows) = geometry.tiles_at(level);
        // The level as its tiles make it up, each giving its own pixels, its overlap aside.
        let mut made = vec![0u8; w as usize * h as usize * 3];
        for row in 0..rows {
            for column in 0..columns {
                let (jpeg, tile) = read_tile(reader.as_ref(), written.artifact, level, column, row);
                let (across, down) = reckoned((w, h), column, row);
                assert_eq!(
                    geometry.bounds(level, column, row),
                    (across.clone(), down.clone())
                );
                let said = format!("level {level}'s tile ({column}, {row})");
                let size = (across.len() as u32, down.len() as u32);
                assert_eq!((tile.width(), tile.height()), size, "{said}'s size");
                let own = crop(reference, &across, &down);
                assert!(
                    jpeg == encoded(&own, size),
                    "{said} isn't its pixels, encoded"
                );
                let off = mean_difference(tile.samples(), &own);
                if w.min(h) >= BLOCKS {
                    assert!(off <= LOSS, "{said} is {off:.2} from its level's pixels");
                }
                if off > worst[level as usize].0 {
                    worst[level as usize] = (off, said);
                }
                let own_x = column * TILE_SIZE..((column + 1) * TILE_SIZE).min(w);
                let own_y = row * TILE_SIZE..((row + 1) * TILE_SIZE).min(h);
                for y in own_y {
                    let from = ((y - down.start) * across.len() as u32 + own_x.start - across.start)
                        as usize
                        * 3;
                    let to = from + own_x.len() * 3;
                    let at = (y as usize * w as usize + own_x.start as usize) * 3;
                    made[at..at + own_x.len() * 3].copy_from_slice(&tile.samples()[from..to]);
                }
            }
        }
        let off = mean_difference(&made, reference.samples());
        println!(
            "level {level}, {w} × {h}: {off:.2} from the mosaic's, its worst tile {:.2}",
            worst[level as usize].0
        );
        if w.min(h) >= BLOCKS {
            assert!(
                off <= LOSS,
                "level {level}, made of its tiles, is {off:.2} from the mosaic's"
            );
        }
    }
    let overview = &written.pyramid.overview;
    assert_eq!(
        overview, &levels[written.pyramid.overview_level as usize],
        "the overview is its level"
    );
    assert_eq!(written.pyramid.overview_level, geometry.top());
}

#[test]
fn its_parts_are_every_tile_by_its_name_beside_its_descriptor() {
    let size = (300, 220);
    let places = places(4, 3, size);
    let written = written(&places, size, BAND_ROWS);
    let geometry = written.pyramid.geometry;
    let mut expected = BTreeSet::new();
    for level in 0..geometry.levels() {
        let (w, h) = geometry.size_at(level);
        let (columns, rows) = (w.div_ceil(TILE_SIZE), h.div_ceil(TILE_SIZE));
        assert_eq!(
            geometry.tiles_at(level),
            (columns, rows),
            "level {level}'s tiles"
        );
        for row in 0..rows {
            for column in 0..columns {
                expected.insert(name(level, column, row));
            }
        }
    }
    let reader = written.reader();
    let listed = (reader.artifact_parts(written.artifact, 0, usize::MAX)).expect("its parts");
    let names: BTreeSet<String> = listed.iter().map(|p| p.name.clone()).collect();
    assert_eq!(names.len(), listed.len(), "each part once");
    assert_eq!(names, expected);
    assert_eq!(written.parts.count, geometry.count());
    assert_eq!(written.pyramid.tiles, geometry.count());
    assert_eq!(written.parts.folder, "mosaic_files");
    let bytes: u64 = listed.iter().map(|p| p.bytes).sum();
    assert_eq!((written.parts.bytes, written.pyramid.bytes), (bytes, bytes));
    // The descriptor, the artifact's own bytes, says the geometry the names are of.
    let descriptor = reader
        .artifact_bytes(written.artifact)
        .expect("its descriptor");
    let descriptor = String::from_utf8(descriptor).expect("text");
    for said in [
        "xmlns=\"http://schemas.microsoft.com/deepzoom/2008\"",
        "Format=\"jpeg\"",
        &format!("Overlap=\"{OVERLAP}\""),
        &format!("TileSize=\"{TILE_SIZE}\""),
        "<Size Width=\"1065\" Height=\"594\"/>",
    ] {
        assert!(descriptor.contains(said), "{said} in {descriptor}");
    }
    let artifacts = reader.artifacts().expect("its artifacts");
    let pyramid = artifacts
        .iter()
        .find(|a| a.id == written.artifact)
        .expect("it");
    assert_eq!(
        (pyramid.name.as_str(), pyramid.kind),
        (dzi::ARTIFACT, ArtifactKind::Pyramid)
    );
}

#[test]
fn drawn_in_bands_of_any_height_it_is_the_same_pyramid() {
    let size = (200, 150);
    let places = places(3, 2, size);
    let every = |written: &Written| -> Vec<(String, Vec<u8>)> {
        let reader = written.reader();
        (reader.artifact_parts(written.artifact, 0, usize::MAX))
            .expect("its parts")
            .into_iter()
            .map(|p| {
                let bytes = reader
                    .artifact_part(written.artifact, &p.name)
                    .expect("a part");
                (p.name, bytes)
            })
            .collect::<std::collections::BTreeMap<_, _>>()
            .into_iter()
            .collect()
    };
    let banded = every(&written(&places, size, BAND_ROWS));
    for band in [1, 17, 255, 10_000] {
        assert!(
            every(&written(&places, size, band)) == banded,
            "drawn {band} rows at a time"
        );
    }
}

#[test]
fn a_mosaic_of_one_small_tile_is_a_pyramid_down_to_a_pixel() {
    let size = (40, 30);
    let places = [PointPx::new(0.0, 0.0)];
    let written = written(&places, size, BAND_ROWS);
    let geometry = written.pyramid.geometry;
    assert_eq!((geometry.size, geometry.levels()), ((40, 30), 7));
    assert_eq!(written.parts.count, 7, "a tile a level");
    let reader = written.reader();
    let (_, pixel) = read_tile(reader.as_ref(), written.artifact, 0, 0, 0);
    assert_eq!((pixel.width(), pixel.height()), (1, 1));
    let levels = levels(&geometry, whole(&places, size));
    let off = mean_difference(pixel.samples(), levels[0].samples());
    assert!(
        off <= LOSS,
        "the last pixel is {off:.2} from the mosaic's mean"
    );
}

#[test]
fn a_tile_a_pixel_out_is_far_more_than_jpegs_loss() {
    // The test's own check of itself: were a tile cut a row or a column out, or another's
    // pixels given its name, it would be this far from its level's, decoded; many times what
    // JPEG loses of it, so that its loss can't hide one.
    let size = (300, 220);
    let places = places(4, 3, size);
    let top = whole(&places, size);
    let geometry = Geometry::of((top.width(), top.height())).expect("its geometry");
    let levels = levels(&geometry, top);
    let shifted =
        |r: &Range<u32>, by: u32, end: u32| (r.end + by <= end).then(|| r.start + by..r.end + by);
    for level in [geometry.top(), geometry.top() - 1, geometry.top() - 2] {
        let reference = &levels[level as usize];
        let (w, h) = geometry.size_at(level);
        let (across, down) = geometry.bounds(level, 1, 0);
        let own = crop(reference, &across, &down);
        let size = (across.len() as u32, down.len() as u32);
        let decoded = tetera_jpeg::decode(&encoded(&own, size), 1 << 24).expect("decoded");
        let loss = mean_difference(decoded.samples(), &own);
        assert!(loss <= LOSS, "level {level}: JPEG loses {loss:.2}");
        let outs = [
            (
                "a row",
                shifted(&down, 1, h).map(|d| crop(reference, &across, &d)),
            ),
            (
                "a column",
                shifted(&across, 1, w).map(|a| crop(reference, &a, &down)),
            ),
            (
                "a tile",
                shifted(&across, TILE_SIZE, w).map(|a| crop(reference, &a, &down)),
            ),
        ];
        for (what, other) in outs {
            let Some(other) = other else { continue };
            let off = mean_difference(&own, &other);
            println!("level {level}: {what} out, {off:.2} from its own; JPEG loses {loss:.2}");
            assert!(
                off > 3.0 * loss && off > 1.0,
                "level {level}: {what} out is only {off:.2}, JPEG losing {loss:.2}"
            );
        }
    }
}

#[test]
fn its_memory_is_bounded_by_the_mosaics_width_not_its_height() {
    // A wide mosaic of plain tiles, each its own grey, drawn as `stitch` draws one; at each
    // band, what the mosaic and the writer hold.
    let size = (300, 200);
    let columns = 14;
    let mut held = Vec::new();
    for rows in [4, 40] {
        let places = places(columns, rows, size);
        let layout = Layout::new(&places, size).expect("a layout");
        let (width, height) = layout.size;
        let grey = |k: usize| Image::filled(size.0, size.1, 3, (40 + (k * 37) % 180) as u8);
        let mut mosaic = Mosaic::new(layout, grey);
        let geometry = Geometry::of((width, height)).expect("its geometry");
        let folder = dzi::folder(dzi::ARTIFACT);
        let mut writer = Writer::new(geometry, &folder, dzi::QUALITY, |_: &str, _: &[u8]| Ok(()))
            .expect("a writer");
        let (mut most_tiles, mut from) = (0, 0);
        while from < height {
            let to = (from + BAND_ROWS).min(height);
            let band = mosaic.band(from..to, &Cancel::new()).expect("a band");
            writer.rows(&band).expect("its rows");
            most_tiles = most_tiles.max(mosaic.held());
            from = to;
        }
        assert_eq!(
            mosaic.asked(),
            (columns * rows) as usize,
            "each tile asked once"
        );
        let pyramid = writer.finish().expect("the pyramid");
        // Each level holds its row of tiles and the rows coming, of its width: the top's
        // width, and half of it, a quarter, and so on, less than twice the top's in all.
        let row_bytes = u64::from(width) * 3;
        let bound = 2 * row_bytes * u64::from(TILE_SIZE + 2 * OVERLAP + BAND_ROWS);
        let picture = row_bytes * u64::from(height);
        println!(
            "{columns} × {rows} tiles, {width} × {height} pixels: the writer held {} bytes at \
             most, of a bound of {bound} and a picture of {picture}; the mosaic {most_tiles} \
             tiles",
            pyramid.most_held
        );
        assert!(
            pyramid.most_held <= bound,
            "{} > {bound}",
            pyramid.most_held
        );
        assert!(
            most_tiles <= 2 * columns as usize,
            "the mosaic held {most_tiles} tiles, more than two rows of them"
        );
        held.push((height, pyramid.most_held, picture));
    }
    let (short, tall) = (held[0], held[1]);
    assert!(
        tall.0 > 3 * short.0,
        "the tall mosaic is {} rows to {}",
        tall.0,
        short.0
    );
    assert!(
        tall.1 < tall.2 / 8,
        "a mosaic {} rows high held {} bytes of its {}",
        tall.0,
        tall.1,
        tall.2
    );
    // Ten times as high, it holds a few rows more of its lower levels, which the short one's
    // were too short to reach, and no more.
    assert!(
        tall.1 < short.1 + short.1 / 2,
        "{} rows held {} bytes, {} rows {}",
        tall.0,
        tall.1,
        short.0,
        short.1
    );
}
