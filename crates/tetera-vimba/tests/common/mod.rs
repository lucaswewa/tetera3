//! What the tests on Vimba X's Camera Simulator TL share: whether they run, Vimba X started
//! with the simulator's transport layer alone, so that it can list no other camera, and an
//! image of our own as a BMP the simulator reads (P0.05's spike, `probe.rs` and
//! `measure.rs`).
//!
//! Each test file holds one test, and so runs alone in its process, as the simulator is
//! shared by nothing and Vimba X starts once a process (plan §7.4).

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use tetera_vimba::{Session, VimbaX};

/// The variable that turns the tests on the simulator on.
pub const VARIABLE: &str = "TETERA_VIMBA";

/// How long a check waits for the simulator, at most: a safety net, not a measure. Its
/// largest camera sends 15 MB frames six times a second, and the machine may be busy.
pub const NET: std::time::Duration = std::time::Duration::from_secs(30);

/// Whether the tests on the simulator run: only with `TETERA_VIMBA=1`.
pub fn on(test: &str) -> bool {
    let on = tetera_testkit::is_on(std::env::var(VARIABLE).ok().as_deref());
    if !on {
        eprintln!(
            "skipped {test}: set {VARIABLE}=1 to run it on Vimba X's Camera Simulator TL, with \
             Vimba X installed"
        );
    }
    on
}

/// The simulator's transport layer, as Vimba X's installer put it.
pub fn simulator() -> PathBuf {
    let installed = tetera_vimba::simulator::installed();
    installed.unwrap_or_else(|e| panic!("Vimba X's Camera Simulator TL: {e}"))
}

/// Vimba X, started with the transport layer `cti` alone: a copy of the simulator's, or
/// its own. Every transport layer VmbC loaded is checked to be the simulator, and every
/// camera it lists to be simulated, so that no real camera is ever opened: the test stops
/// first, leaving it closed.
pub fn start(cti: &Path) -> Arc<Session> {
    let vimba = VimbaX::load().unwrap_or_else(|e| panic!("Vimba X: {e}"));
    let session = (vimba.start(Some(cti))).unwrap_or_else(|e| panic!("Vimba X starts: {e}"));
    let transports = session.transports().expect("its transport layers");
    let others: Vec<_> = (transports.iter())
        .filter(|t| !t.path.to_lowercase().ends_with(".cti") || !t.name.contains("Simulator"))
        .collect();
    assert!(
        others.is_empty() && !transports.is_empty(),
        "VmbC loaded a transport layer other than the simulator's: {transports:?}"
    );
    let cameras = session.cameras().expect("its cameras");
    let real: Vec<_> = (cameras.iter())
        .filter(|c| !c.transport.contains("Simulator"))
        .collect();
    assert!(
        real.is_empty(),
        "Vimba X lists a camera that isn't simulated; it is left closed: {real:?}"
    );
    session
}

/// A folder of its own under the system's temporary folder, removed when dropped.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(name: &str) -> Scratch {
        let path = std::env::temp_dir().join(format!("tetera-vimba-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("a scratch folder");
        Scratch(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Our image, `width` × `height`, as red, green and blue bytes: eight grey bars, black to
/// white, with a red, a green and a blue square on them (P0.05).
pub fn our_image(width: u32, height: u32) -> Vec<u8> {
    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        for x in 0..width {
            let grey = (x * 8 / width * 255 / 7) as u8;
            let square =
                |cx: u32| x.abs_diff(cx) < width / 16 && y.abs_diff(height / 4) < height / 12;
            let pixel = match () {
                _ if square(width / 4) => [255, 0, 0],
                _ if square(width / 2) => [0, 255, 0],
                _ if square(3 * width / 4) => [0, 0, 255],
                _ => [grey; 3],
            };
            rgb.extend_from_slice(&pixel);
        }
    }
    rgb
}

/// `rgb`, `width` × `height`, as a 24-bit BMP: its rows bottom up, each blue, green, red and
/// padded to 4 bytes.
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

/// The width and height in `jpeg`'s frame header (`tetera-api-media`'s tests).
pub fn jpeg_size(jpeg: &[u8]) -> (u32, u32) {
    assert_eq!(
        jpeg[..2],
        [0xFF, 0xD8],
        "a JPEG begins with its start of image"
    );
    let mut at = 2;
    while at + 9 <= jpeg.len() {
        assert_eq!(jpeg[at], 0xFF, "a marker at {at}");
        let length = u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]);
        if (0xC0..=0xC2).contains(&jpeg[at + 1]) {
            let height = u16::from_be_bytes([jpeg[at + 5], jpeg[at + 6]]);
            let width = u16::from_be_bytes([jpeg[at + 7], jpeg[at + 8]]);
            return (u32::from(width), u32::from(height));
        }
        at += 2 + usize::from(length);
    }
    panic!("the JPEG has no frame header");
}
