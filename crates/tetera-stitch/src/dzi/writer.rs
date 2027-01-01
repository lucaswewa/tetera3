//! The pyramid's writer: a picture's rows taken as they come, each level cutting its rows of
//! tiles and halving its rows into the level below as soon as it can, and holding no more.
//! microscope's `dzi::Writer`, taking rows of any number rather than a row of tiles.

use super::{Geometry, OVERVIEW_SIDE, part};
use crate::mosaic::Mosaic;
use rayon::prelude::*;
use tetera_ext_api::core::{Cancel, Error, Result};
use tetera_imaging::Image;
use tetera_jpeg::{Options, Pixels, Subsampling};

/// A pyramid written: its shape, its descriptor and overview, and what it took.
#[derive(Debug, Clone)]
pub struct Pyramid {
    /// Its shape.
    pub geometry: Geometry,
    /// Its descriptor, Deep Zoom's XML: the artifact's own bytes.
    pub descriptor: String,
    /// Its overview, RGB: its level [`overview_level`](Self::overview_level), the largest no
    /// side of which is over [`OVERVIEW_SIDE`] pixels.
    pub overview: Image<u8>,
    /// The overview's level.
    pub overview_level: u32,
    /// Its tiles written, of every level.
    pub tiles: u64,
    /// Their bytes, JPEG.
    pub bytes: u64,
    /// The most bytes of its levels' rows it held at once, the overview's aside: bounded by
    /// the picture's width, whatever its height.
    pub most_held: u64,
}

/// One level, as its rows come.
#[derive(Debug)]
struct Level {
    /// Its number.
    number: u32,
    /// Its width and height.
    size: (u32, u32),
    /// Its rows of tiles.
    tile_rows: u32,
    /// The rows it holds, RGB, the whole width, from row `first` on.
    rows: Vec<u8>,
    /// The first row it holds.
    first: u32,
    /// The rows come so far.
    come: u32,
    /// Its next row of tiles to cut.
    next: u32,
    /// Its rows halved into the level below so far.
    halved: u32,
}

impl Level {
    fn new(geometry: &Geometry, number: u32) -> Self {
        let size = geometry.size_at(number);
        Self {
            number,
            size,
            tile_rows: geometry.tiles_at(number).1,
            rows: Vec::new(),
            first: 0,
            come: 0,
            next: 0,
            halved: 0,
        }
    }

    /// Bytes in one of its rows.
    fn stride(&self) -> usize {
        self.size.0 as usize * 3
    }

    /// Whether every one of its rows has come and been cut into tiles.
    fn done(&self) -> bool {
        self.come == self.size.1 && self.next == self.tile_rows
    }
}

/// Writes a picture's pyramid as its rows come, top to bottom, each tile given to its sink
/// as it is made, by its part's name with its JPEG. [`finish`](Self::finish) it once every row
/// has come: dropped before, it has given its sink some tiles and no descriptor.
pub struct Writer<S: FnMut(&str, &[u8]) -> Result<()>> {
    geometry: Geometry,
    folder: String,
    options: Options,
    /// Each level, by its number.
    levels: Vec<Level>,
    /// The overview's level, and its rows so far.
    overview: (u32, Vec<u8>),
    sink: S,
    tiles: u64,
    bytes: u64,
    most_held: u64,
}

impl<S: FnMut(&str, &[u8]) -> Result<()>> Writer<S> {
    /// The writer of `geometry`'s pyramid, its tiles JPEG of `quality` in 4:2:0, each given to
    /// `sink` by its name in `folder` ([`part`]) as it is made. Refused, as
    /// [`ErrorKind::InvalidArgument`](tetera_ext_api::core::ErrorKind), for a quality JPEG
    /// hasn't.
    pub fn new(geometry: Geometry, folder: &str, quality: u8, sink: S) -> Result<Self> {
        let options = Options::new(quality, Subsampling::S420)?;
        let levels = (0..geometry.levels())
            .map(|n| Level::new(&geometry, n))
            .collect();
        Ok(Self {
            geometry,
            folder: folder.to_string(),
            options,
            levels,
            overview: (geometry.fitting(OVERVIEW_SIDE), Vec::new()),
            sink,
            tiles: 0,
            bytes: 0,
            most_held: 0,
        })
    }

    /// Its shape.
    pub fn geometry(&self) -> &Geometry {
        &self.geometry
    }

    /// The picture's rows come so far.
    pub fn come(&self) -> u32 {
        self.levels[self.geometry.top() as usize].come
    }

    /// The bytes of its levels' rows it holds now, the overview's aside.
    pub fn held(&self) -> u64 {
        self.levels.iter().map(|l| l.rows.len() as u64).sum()
    }

    /// Takes the picture's next rows, `rgb`: 8-bit red, green and blue, row by row, the whole
    /// width. Each row of tiles they complete, at any level, is cut and given to the sink.
    /// Refused, as [`ErrorKind::InvalidArgument`](tetera_ext_api::core::ErrorKind), for part
    /// of a row, or rows past the picture's last; and as the sink refuses a tile.
    pub fn rows(&mut self, rgb: &[u8]) -> Result<()> {
        let top = self.geometry.top();
        let (stride, height, come) = {
            let level = &self.levels[top as usize];
            (level.stride(), level.size.1, level.come)
        };
        if rgb.is_empty() {
            return Ok(());
        }
        if !rgb.len().is_multiple_of(stride) {
            return Err(Error::invalid_argument(format!(
                "{} bytes aren't whole rows of a picture {} pixels wide",
                rgb.len(),
                self.geometry.size.0
            )));
        }
        let count = (rgb.len() / stride) as u64;
        if u64::from(come) + count > u64::from(height) {
            return Err(Error::invalid_argument(format!(
                "{count} rows more after {come} of a picture {height} high"
            )));
        }
        self.take(top, rgb.to_vec())
    }

    /// Level `number` takes its next rows, `rgb`, whole; then each level below takes what it
    /// halves of them.
    fn take(&mut self, number: u32, rgb: Vec<u8>) -> Result<()> {
        let mut coming = Some((number, rgb));
        while let Some((number, rgb)) = coming.take() {
            let level = &mut self.levels[number as usize];
            let count = (rgb.len() / level.stride()) as u32;
            if level.come + count > level.size.1 {
                return Err(Error::internal(format!(
                    "level {number} given {count} rows more after {} of {}",
                    level.come, level.size.1
                )));
            }
            if number == self.overview.0 {
                self.overview.1.extend_from_slice(&rgb);
            }
            level.rows.extend_from_slice(&rgb);
            level.come += count;
            drop(rgb);
            self.most_held = self.most_held.max(self.held());
            self.cut(number)?;
            let level = &mut self.levels[number as usize];
            // The rows it can halve now: in pairs, and the last alone once they have all come.
            let upto = if level.come == level.size.1 {
                level.come
            } else {
                level.come & !1
            };
            if number > 0 && upto > level.halved {
                let stride = level.stride();
                let from = (level.halved - level.first) as usize * stride;
                let to = (upto - level.first) as usize * stride;
                let halves = halve(&level.rows[from..to], level.size.0, upto - level.halved);
                level.halved = upto;
                coming = Some((number - 1, halves));
            } else if number == 0 {
                level.halved = level.come;
            }
            // What it needs no more: rows above its next row of tiles, and halved.
            let wanted = if level.next < level.tile_rows {
                self.geometry.bounds(level.number, 0, level.next).1.start
            } else {
                level.come
            };
            let keep = wanted.min(level.halved);
            if keep > level.first {
                let gone = (keep - level.first) as usize * level.stride();
                level.rows.drain(..gone);
                level.first = keep;
            }
        }
        Ok(())
    }

    /// Cuts every row of tiles level `number` holds whole, each tile given to the sink: its
    /// row's tiles encoded side by side, then given in order.
    fn cut(&mut self, number: u32) -> Result<()> {
        loop {
            let level = &self.levels[number as usize];
            if level.next >= level.tile_rows {
                return Ok(());
            }
            let (columns, _) = self.geometry.tiles_at(number);
            let down = self.geometry.bounds(number, 0, level.next).1;
            if down.end > level.come {
                return Ok(());
            }
            let (geometry, options, folder) = (&self.geometry, self.options, &self.folder);
            let stride = level.stride();
            let row = level.next;
            let made = (0..columns)
                .into_par_iter()
                .map(|column| {
                    let across = geometry.bounds(number, column, row).0;
                    let at =
                        (down.start - level.first) as usize * stride + across.start as usize * 3;
                    let pixels = Pixels::rgb(
                        &level.rows[at..],
                        across.len() as u32,
                        down.len() as u32,
                        stride,
                    )?;
                    let jpeg = tetera_jpeg::encode(pixels, options)?;
                    Ok((part(folder, number, column, row), jpeg))
                })
                .collect::<Result<Vec<_>>>()?;
            for (name, jpeg) in made {
                (self.sink)(&name, &jpeg)?;
                self.tiles += 1;
                self.bytes += jpeg.len() as u64;
            }
            self.levels[number as usize].next += 1;
        }
    }

    /// The pyramid, once every row of the picture has come: its descriptor, its overview, and
    /// what it took. Refused, as [`ErrorKind::InvalidArgument`](tetera_ext_api::core::ErrorKind),
    /// before then.
    pub fn finish(self) -> Result<Pyramid> {
        let top = &self.levels[self.geometry.top() as usize];
        if top.come != top.size.1 {
            return Err(Error::invalid_argument(format!(
                "a pyramid finished after {} rows of its picture's {}",
                top.come, top.size.1
            )));
        }
        if let Some(level) = self.levels.iter().find(|l| !l.done()) {
            return Err(Error::internal(format!(
                "level {} of the pyramid has {} rows of {} and {} rows of tiles of {}",
                level.number, level.come, level.size.1, level.next, level.tile_rows
            )));
        }
        let (number, rows) = self.overview;
        let (w, h) = self.geometry.size_at(number);
        let overview = Image::new(w, h, 3, rows)?;
        Ok(Pyramid {
            geometry: self.geometry,
            descriptor: self.geometry.descriptor(),
            overview,
            overview_level: number,
            tiles: self.tiles,
            bytes: self.bytes,
            most_held: self.most_held,
        })
    }
}

/// `count` rows of a picture `width` pixels wide, 8-bit RGB, halved each way, rounding up:
/// each pixel the mean of the two by two it comes from, rounded, or of those of them there
/// are at the picture's right edge and its last odd row.
pub fn halve(rgb: &[u8], width: u32, count: u32) -> Vec<u8> {
    let (w, h) = (width as usize, count as usize);
    let (half_w, half_h) = (w.div_ceil(2), h.div_ceil(2));
    let stride = w * 3;
    let mut out = vec![0u8; half_w * half_h * 3];
    if half_w == 0 {
        return out;
    }
    out.par_chunks_mut(half_w * 3)
        .enumerate()
        .for_each(|(y, line)| {
            let ys = 2 * y..(2 * y + 2).min(h);
            for x in 0..half_w {
                let xs = 2 * x..(2 * x + 2).min(w);
                let n = (ys.len() * xs.len()) as u32;
                for c in 0..3 {
                    let mut sum = 0u32;
                    for yy in ys.clone() {
                        for xx in xs.clone() {
                            sum += u32::from(rgb[yy * stride + xx * 3 + c]);
                        }
                    }
                    line[x * 3 + c] = ((sum + n / 2) / n) as u8;
                }
            }
        });
    out
}

/// Draws `mosaic` into `writer`, a band of `band` rows at a time, top to bottom, telling
/// `told` the rows drawn so far of the mosaic's height after each band. Cancelled between
/// bands, and between tiles in one, by `cancel`. Refused, as
/// [`ErrorKind::InvalidArgument`](tetera_ext_api::core::ErrorKind), for a writer not of the
/// mosaic's size, one that has taken rows already, or bands of no rows.
pub fn draw<F, S>(
    mosaic: &mut Mosaic<F>,
    writer: &mut Writer<S>,
    band: u32,
    cancel: &Cancel,
    mut told: impl FnMut(u32, u32),
) -> Result<()>
where
    F: FnMut(usize) -> Result<Image<u8>>,
    S: FnMut(&str, &[u8]) -> Result<()>,
{
    let (_, height) = mosaic.size();
    if writer.geometry().size != mosaic.size() || writer.come() != 0 || band == 0 {
        return Err(Error::invalid_argument(format!(
            "a mosaic of {:?} drawn in bands of {band} rows into a pyramid of {:?} after {} \
             of its rows",
            mosaic.size(),
            writer.geometry().size,
            writer.come()
        )));
    }
    let mut from = 0;
    while from < height {
        if cancel.is_cancelled() {
            return Err(Error::cancelled("the pyramid was cancelled"));
        }
        let to = from.saturating_add(band).min(height);
        let rows = mosaic.band(from..to, cancel)?;
        writer.rows(&rows)?;
        from = to;
        told(from, height);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// A picture `w × h`, RGB, its pixel (x, y) of `colour(x, y)`, packed.
    fn picture(w: u32, h: u32, colour: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
        let mut rgb = Vec::with_capacity(w as usize * h as usize * 3);
        for y in 0..h {
            for x in 0..w {
                rgb.extend_from_slice(&colour(x, y));
            }
        }
        rgb
    }

    /// Every tile `geometry`'s writer gives, by name, of `rgb` given `band` rows at a time.
    fn tiles(geometry: Geometry, rgb: &[u8], band: usize) -> (BTreeMap<String, Vec<u8>>, Pyramid) {
        let mut made = BTreeMap::new();
        let mut writer = Writer::new(geometry, "p_files", 95, |name: &str, jpeg: &[u8]| {
            assert!(
                made.insert(name.to_string(), jpeg.to_vec()).is_none(),
                "{name} twice"
            );
            Ok(())
        })
        .unwrap();
        let stride = geometry.size.0 as usize * 3;
        for rows in rgb.chunks(band * stride) {
            writer.rows(rows).unwrap();
        }
        let pyramid = writer.finish().unwrap();
        (made, pyramid)
    }

    #[test]
    fn halving_takes_the_mean_of_two_by_two_and_of_what_there_is_at_an_edge() {
        let rgb = [
            [0, 0, 0],
            [4, 8, 12],
            [9, 9, 9],
            [2, 2, 2],
            [4, 4, 4],
            [1, 1, 1],
            [100, 100, 100],
            [200, 200, 200],
            [50, 50, 50],
        ]
        .concat();
        let half = halve(&rgb, 3, 3);
        assert_eq!(
            half,
            [[3, 4, 5], [5, 5, 5], [150, 150, 150], [50, 50, 50]].concat()
        );
        assert_eq!(halve(&[1, 2, 3], 1, 1), vec![1, 2, 3]);
    }

    #[test]
    fn every_tile_of_every_level_is_given_once_by_its_name_whatever_the_bands() {
        let geometry = Geometry::of((600, 300)).unwrap();
        let rgb = picture(600, 300, |x, y| [(x % 256) as u8, (y % 256) as u8, 128]);
        let (one, pyramid) = tiles(geometry, &rgb, 1);
        let (many, _) = tiles(geometry, &rgb, 97);
        let (all, _) = tiles(geometry, &rgb, 300);
        assert_eq!(one.len() as u64, geometry.count());
        assert_eq!(pyramid.tiles, geometry.count());
        assert_eq!(one, many);
        assert_eq!(one, all);
        assert!(one.contains_key("p_files/10/2_1.jpeg"));
        assert!(one.contains_key("p_files/0/0_0.jpeg"));
        assert!(!one.contains_key("p_files/10/3_0.jpeg"));
        assert_eq!(
            (pyramid.overview.width(), pyramid.overview.height()),
            (600, 300)
        );
        assert_eq!(pyramid.overview_level, 10);
    }

    #[test]
    fn it_finishes_only_once_every_row_has_come_and_takes_no_more() {
        use tetera_ext_api::core::ErrorKind;
        let geometry = Geometry::of((10, 4)).unwrap();
        let mut writer = Writer::new(geometry, "p_files", 90, |_: &str, _: &[u8]| Ok(())).unwrap();
        let part = writer.rows(&[0; 29]).unwrap_err();
        assert_eq!(part.kind(), ErrorKind::InvalidArgument, "{part}");
        writer.rows(&[0; 30 * 3]).unwrap();
        let past = writer.rows(&[0; 30 * 2]).unwrap_err();
        assert_eq!(past.kind(), ErrorKind::InvalidArgument, "{past}");
        let mut early = Writer::new(geometry, "p_files", 90, |_: &str, _: &[u8]| Ok(())).unwrap();
        early.rows(&[0; 30 * 3]).unwrap();
        // Refused as finished early, by the rows it had, not as a level left undone.
        let refused = early.finish().unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::InvalidArgument, "{refused}");
        assert!(
            refused
                .message()
                .contains("after 3 rows of its picture's 4"),
            "{refused}"
        );
        writer.rows(&[0; 30]).unwrap();
        let pyramid = writer.finish().unwrap();
        assert_eq!(pyramid.geometry.size, (10, 4));
    }

    #[test]
    fn a_tile_the_sink_refuses_stops_the_writer() {
        let geometry = Geometry::of((10, 4)).unwrap();
        let mut writer = Writer::new(geometry, "p_files", 90, |name: &str, _: &[u8]| {
            Err(Error::invalid_argument(format!("no {name}")))
        })
        .unwrap();
        assert!(writer.rows(&[0; 30 * 4]).is_err());
        assert!(Writer::new(geometry, "p_files", 0, |_: &str, _: &[u8]| Ok(())).is_err());
    }
}
