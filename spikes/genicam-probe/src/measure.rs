//! What a grab measured, frame by frame: how many came, how fast, at what intervals,
//! which the camera numbered but never sent, and how they were laid out. And a BMP
//! writer, for looking at a frame and for giving the simulators our own images.

use std::collections::BTreeSet;
use std::time::Duration;

use crate::camera::{Grabbed, bits_per_pixel};

/// A frame kept, to look at.
#[derive(Debug, Clone, PartialEq)]
pub struct Kept {
    /// Pixels across.
    pub width: u32,
    /// Pixels down.
    pub height: u32,
    /// Its PFNC code.
    pub pixel_format: u32,
    /// Its pixels, unpadded.
    pub data: Vec<u8>,
}

/// Every frame of a grab, tallied as it came.
#[derive(Debug, Default)]
pub struct Tally {
    /// Frames that came whole.
    pub frames: u64,
    /// Frames the SDK marked incomplete or failed.
    pub incomplete: u64,
    /// Bytes of the whole frames' pixels.
    pub bytes: u64,
    /// When each whole frame came, from the grab's start.
    pub arrivals: Vec<Duration>,
    /// Each whole frame's timestamp, in the camera's ticks.
    pub stamps: Vec<u64>,
    /// The last frame number seen.
    pub last_id: Option<u64>,
    /// Frames the camera numbered but never sent: the gaps in its numbers.
    pub missed: u64,
    /// Frames whose number didn't rise.
    pub out_of_order: u64,
    /// Frames with no number.
    pub unnumbered: u64,
    /// The row paddings seen, in bytes.
    pub padding: BTreeSet<usize>,
    /// The sizes and formats seen.
    pub shapes: BTreeSet<(u32, u32, u32)>,
    /// Which whole frame to keep, counting from 1; none if 0.
    pub keep_at: u64,
    /// The frame kept.
    pub kept: Option<Kept>,
}

impl Tally {
    /// A tally that keeps its `keep_at`th whole frame.
    pub fn keeping(keep_at: u64) -> Tally {
        Tally {
            keep_at,
            ..Tally::default()
        }
    }

    /// Counts `frame`, which came `at` after the grab started.
    pub fn record(&mut self, frame: &Grabbed<'_>, at: Duration) {
        match frame.frame_id {
            Some(id) => {
                match self.last_id {
                    Some(last) if id > last => self.missed += id - last - 1,
                    Some(_) => self.out_of_order += 1,
                    None => {}
                }
                self.last_id = Some(id);
            }
            None => self.unnumbered += 1,
        }
        if !frame.complete {
            self.incomplete += 1;
            return;
        }
        self.frames += 1;
        self.bytes += frame.data.len() as u64;
        self.arrivals.push(at);
        self.stamps.push(frame.timestamp);
        self.padding.insert(frame.padding);
        self.shapes
            .insert((frame.width, frame.height, frame.pixel_format));
        if self.frames == self.keep_at {
            self.kept = Some(Kept {
                width: frame.width,
                height: frame.height,
                pixel_format: frame.pixel_format,
                data: frame.data.to_vec(),
            });
        }
    }

    /// The tally's figures, over a grab of `elapsed`.
    pub fn summary(&self, elapsed: Duration) -> Summary {
        let intervals: Vec<f64> = (self.arrivals.windows(2))
            .map(|pair| (pair[1] - pair[0]).as_secs_f64() * 1e3)
            .collect();
        let ticks: Vec<f64> = (self.stamps.windows(2))
            .filter(|pair| pair[1] > pair[0])
            .map(|pair| (pair[1] - pair[0]) as f64)
            .collect();
        let seconds = elapsed.as_secs_f64();
        // The rate between the first and last frames, so that the start's delay isn't in it.
        let span = match (self.arrivals.first(), self.arrivals.last()) {
            (Some(first), Some(last)) if self.frames > 1 => (*last - *first).as_secs_f64(),
            _ => 0.0,
        };
        let fps = match span > 0.0 {
            true => (self.frames - 1) as f64 / span,
            false => 0.0,
        };
        let bytes_per_frame = self.bytes as f64 / self.frames.max(1) as f64;
        Summary {
            seconds,
            frames: self.frames,
            incomplete: self.incomplete,
            missed: self.missed,
            out_of_order: self.out_of_order,
            unnumbered: self.unnumbered,
            fps,
            mb_per_s: fps * bytes_per_frame / 1e6,
            interval_ms: spread(intervals),
            stamp_ticks: spread(ticks),
            stamps: self
                .stamps
                .first()
                .zip(self.stamps.last())
                .map(|(a, b)| (*a, *b)),
            first_ms: self.arrivals.first().map(|at| at.as_secs_f64() * 1e3),
            padding: self.padding.iter().copied().collect(),
            shapes: self.shapes.iter().copied().collect(),
        }
    }
}

/// The median, 99th percentile and most of some values, if there are any.
pub fn spread(mut values: Vec<f64>) -> Option<(f64, f64, f64)> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let at =
        |q: f64| values[((q * values.len() as f64).ceil() as usize).clamp(1, values.len()) - 1];
    Some((at(0.5), at(0.99), values[values.len() - 1]))
}

/// A grab's figures.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    /// How long it grabbed.
    pub seconds: f64,
    /// Whole frames.
    pub frames: u64,
    /// Frames marked incomplete.
    pub incomplete: u64,
    /// Frames numbered but never sent.
    pub missed: u64,
    /// Frames whose number didn't rise.
    pub out_of_order: u64,
    /// Frames with no number.
    pub unnumbered: u64,
    /// Frames a second, from the first to the last.
    pub fps: f64,
    /// Megabytes of pixels a second.
    pub mb_per_s: f64,
    /// The intervals between frames, in ms: median, 99th percentile, most.
    pub interval_ms: Option<(f64, f64, f64)>,
    /// The intervals between the camera's timestamps, in its ticks.
    pub stamp_ticks: Option<(f64, f64, f64)>,
    /// The first whole frame's timestamp and the last's.
    pub stamps: Option<(u64, u64)>,
    /// When the first frame came, in ms from the grab's start.
    pub first_ms: Option<f64>,
    /// The row paddings seen.
    pub padding: Vec<usize>,
    /// The sizes and formats seen: width, height, PFNC code.
    pub shapes: Vec<(u32, u32, u32)>,
}

impl Summary {
    /// A row of the grab's table: format, size, time, frames, rate, data rate, intervals,
    /// gaps, incomplete, padding.
    pub fn row(&self, format: &str) -> String {
        let size = (self.shapes.iter())
            .map(|(w, h, _)| format!("{w} × {h}"))
            .collect::<Vec<_>>()
            .join(", ");
        let intervals = match self.interval_ms {
            Some((median, p99, most)) => format!("{median:.1} / {p99:.1} / {most:.1}"),
            None => "—".into(),
        };
        let padding = match self.padding.as_slice() {
            [] | [0] => "none".to_owned(),
            other => format!("{other:?} bytes"),
        };
        format!(
            "| {format} | {size} | {:.0} s | {} | {:.2} | {:.1} | {intervals} | {} | {} | {padding} |",
            self.seconds, self.frames, self.fps, self.mb_per_s, self.missed, self.incomplete
        )
    }
}

/// The header of the grab's table, for [`Summary::row`].
pub const HEADER: &str = "| Format | Size | Time | Frames | Rate (fps) | Data (MB/s) | Interval median / p99 / most (ms) | Gaps | Incomplete | Padding |\n|---|---|---|---|---|---|---|---|---|---|";

/// A 24-bit BMP of `rgb`, red, green and blue bytes, `width` × `height`, top row first.
pub fn bmp(width: u32, height: u32, rgb: &[u8]) -> Vec<u8> {
    let row = (width as usize * 3).next_multiple_of(4);
    let size = 54 + row * height as usize;
    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(size as u32).to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&((row * height as usize) as u32).to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&[0; 8]);
    for y in (0..height as usize).rev() {
        let line = &rgb[y * width as usize * 3..(y + 1) * width as usize * 3];
        let start = out.len();
        for pixel in line.chunks(3) {
            out.extend_from_slice(&[pixel[2], pixel[1], pixel[0]]);
        }
        out.resize(start + row, 0);
    }
    out
}

/// A kept frame as red, green and blue bytes, for a BMP: grey copied to each, BGR
/// reordered, a Bayer mosaic of `pattern` (`RG`, `GR`, `GB` or `BG`, its top row's first
/// two sites) taken a 2 × 2 tile at a time. Formats over 8 bits keep their high byte.
pub fn to_rgb(frame: &Kept, format: &str) -> Option<(u32, u32, Vec<u8>)> {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let bytes = bits_per_pixel(frame.pixel_format).div_ceil(8) as usize;
    let at = |i: usize| -> u8 {
        match bytes {
            1 => frame.data[i],
            _ => {
                let word = u16::from_le_bytes([frame.data[2 * i], frame.data[2 * i + 1]]);
                let bits = format.trim_start_matches(char::is_alphabetic);
                let bits: u32 = bits.parse().unwrap_or(16);
                (word >> bits.saturating_sub(8)).min(255) as u8
            }
        }
    };
    if format.starts_with("Mono") {
        let rgb = (0..w * h).flat_map(|i| [at(i); 3]).collect();
        return Some((frame.width, frame.height, rgb));
    }
    if let Some(order) = format.get(..3).filter(|o| *o == "RGB" || *o == "BGR") {
        let stride = bits_per_pixel(frame.pixel_format) as usize / 8;
        let rgb = (0..w * h)
            .flat_map(|i| {
                let p = &frame.data[i * stride..i * stride + 3];
                match order {
                    "RGB" => [p[0], p[1], p[2]],
                    _ => [p[2], p[1], p[0]],
                }
            })
            .collect();
        return Some((frame.width, frame.height, rgb));
    }
    let pattern = format.strip_prefix("Bayer")?.get(..2)?;
    let (red, blue) = match pattern {
        "RG" => ((0, 0), (1, 1)),
        "GR" => ((1, 0), (0, 1)),
        "GB" => ((0, 1), (1, 0)),
        "BG" => ((1, 1), (0, 0)),
        _ => return None,
    };
    let (tw, th) = (w / 2, h / 2);
    let mut rgb = Vec::with_capacity(tw * th * 3);
    for ty in 0..th {
        for tx in 0..tw {
            let site = |(dx, dy): (usize, usize)| at((2 * ty + dy) * w + 2 * tx + dx);
            let (r, b) = (site(red), site(blue));
            let greens = [(0, 0), (1, 0), (0, 1), (1, 1)];
            let greens = greens.into_iter().filter(|s| *s != red && *s != blue);
            let g = greens.map(|s| site(s) as u32).sum::<u32>() / 2;
            rgb.extend_from_slice(&[r, g as u8, b]);
        }
    }
    Some((tw as u32, th as u32, rgb))
}

/// The mean red, green and blue of each of `bands` vertical bands of an RGB image.
pub fn bands(width: u32, height: u32, rgb: &[u8], bands: u32) -> Vec<[u8; 3]> {
    let (w, h) = (width as usize, height as usize);
    (0..bands as usize)
        .map(|band| {
            let (from, to) = (band * w / bands as usize, (band + 1) * w / bands as usize);
            let mut sum = [0u64; 3];
            for y in 0..h {
                for x in from..to {
                    for (c, total) in sum.iter_mut().enumerate() {
                        *total += rgb[(y * w + x) * 3 + c] as u64;
                    }
                }
            }
            let n = ((to - from) * h).max(1) as u64;
            sum.map(|total| (total / n) as u8)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame<'a>(id: Option<u64>, complete: bool, data: &'a [u8]) -> Grabbed<'a> {
        Grabbed {
            width: 2,
            height: 1,
            pixel_format: 0x0108_0001,
            padding: 0,
            frame_id: id,
            timestamp: id.unwrap_or(0) * 1000,
            complete,
            data,
        }
    }

    #[test]
    fn a_tally_counts_rates_intervals_gaps_and_broken_frames() {
        let mut tally = Tally::keeping(2);
        let ms = Duration::from_millis;
        tally.record(&frame(Some(1), true, &[1, 2]), ms(100));
        tally.record(&frame(Some(2), true, &[3, 4]), ms(200));
        tally.record(&frame(Some(5), true, &[5, 6]), ms(300));
        tally.record(&frame(Some(6), false, &[]), ms(350));
        tally.record(&frame(Some(6), true, &[7, 8]), ms(500));
        let summary = tally.summary(Duration::from_secs(1));
        assert_eq!((summary.frames, summary.incomplete), (4, 1));
        assert_eq!((summary.missed, summary.out_of_order), (2, 1));
        assert!((summary.fps - 7.5).abs() < 1e-9, "{}", summary.fps);
        assert_eq!(summary.interval_ms, Some((100.0, 200.0, 200.0)));
        assert_eq!(summary.first_ms, Some(100.0));
        assert_eq!(tally.kept.expect("kept").data, [3, 4]);
        let row = summary.row("Mono8");
        assert!(
            row.starts_with("| Mono8 | 2 × 1 | 1 s | 4 | 7.50 |"),
            "{row}"
        );
        assert!(row.ends_with("| 2 | 1 | none |"), "{row}");
    }

    #[test]
    fn a_bayer_tile_gives_one_pixel_of_its_four_sites() {
        let kept = Kept {
            width: 2,
            height: 2,
            pixel_format: 0x0108_0009,
            data: vec![200, 10, 30, 90],
        };
        assert_eq!(to_rgb(&kept, "BayerRG8"), Some((1, 1, vec![200, 20, 90])));
        assert_eq!(to_rgb(&kept, "BayerBG8"), Some((1, 1, vec![90, 20, 200])));
        let bgr = Kept {
            width: 1,
            height: 1,
            pixel_format: 0x0218_0015,
            data: vec![1, 2, 3],
        };
        assert_eq!(to_rgb(&bgr, "BGR8"), Some((1, 1, vec![3, 2, 1])));
    }

    #[test]
    fn a_bmp_is_bottom_up_bgr_with_rows_padded_to_four_bytes() {
        let image = bmp(1, 2, &[1, 2, 3, 4, 5, 6]);
        assert_eq!(image.len(), 54 + 8);
        assert_eq!(&image[..2], b"BM");
        assert_eq!(&image[54..62], &[6, 5, 4, 0, 3, 2, 1, 0]);
        assert_eq!(
            bands(2, 1, &[10, 0, 0, 0, 0, 30], 2),
            [[10, 0, 0], [0, 0, 30]]
        );
    }
}
