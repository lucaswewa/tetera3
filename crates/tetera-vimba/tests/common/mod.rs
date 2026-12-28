//! What the tests through Vimba X share: whether they run, and Vimba X started for them.
//!
//! - **On the Camera Simulator TL** (P2.05): with `TETERA_VIMBA=1`, Vimba X started with the
//!   simulator's transport layer alone, so that it can list no other camera, and an image of
//!   our own as a BMP the simulator reads (P0.05's spike, `probe.rs` and `measure.rs`).
//! - **On a real camera** (P2.26): with `TETERA_VIMBA_CAMERA` set to Vimba X's ID for it,
//!   Vimba X started with the transport layers `VmbC.xml` names, as the server starts it,
//!   and that camera chosen among all it finds, the simulator's beside it; no simulated
//!   camera is opened.
//!
//! Each test file holds one test, and so runs alone in its process, as a camera is opened
//! by one test at a time and Vimba X starts once a process (plan §7.4).

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tetera_core::{Frame, PixelFormat};
use tetera_genicam::CameraInfo;
use tetera_vimba::{Session, VimbaX};

/// The variable that turns the tests on the simulator on.
pub const VARIABLE: &str = "TETERA_VIMBA";

/// The variable that names the real camera the tests on one run on: Vimba X's ID for it,
/// such as `DEV_1AB22C00CBC8`, or its serial number.
pub const CAMERA: &str = "TETERA_VIMBA_CAMERA";

/// How long a check waits for the simulator, at most: a safety net, not a measure. Its
/// largest camera sends 15 MB frames six times a second, and the machine may be busy.
pub const NET: Duration = Duration::from_secs(30);

/// How long a check waits for a real camera, at most: a safety net, not a measure. A run of
/// its automatic exposure in the dark may reach `ExposureAutoMax`, 9 s on the Alvium 1800
/// U-507m, before the core turns it off.
pub const CAMERA_NET: Duration = Duration::from_secs(60);

/// The real camera a test runs on, as `TETERA_VIMBA_CAMERA` names it; none, and the test
/// says it was skipped, if the variable isn't set.
pub fn camera(test: &str) -> Option<String> {
    let named = std::env::var(CAMERA).ok();
    let named = named.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
    if named.is_none() {
        eprintln!(
            "skipped {test}: set {CAMERA} to Vimba X's ID for an Allied Vision camera, such \
             as DEV_1AB22C00CBC8, to run it on that camera"
        );
    }
    named
}

/// Vimba X started with the transport layers `VmbC.xml` names, as the server starts it when
/// its settings name none, and the camera `id` names among all it finds, by its ID or its
/// serial number. One that isn't there, or is simulated, fails the test before anything
/// is opened; the simulator's cameras beside it are listed, and left closed.
pub fn start_for(id: &str) -> (Arc<Session>, CameraInfo) {
    let vimba = VimbaX::load().unwrap_or_else(|e| panic!("Vimba X: {e}"));
    let session = (vimba.start(None)).unwrap_or_else(|e| panic!("Vimba X starts: {e}"));
    let cameras = session.cameras().expect("its cameras");
    let found = (cameras.iter())
        .find(|c| c.id == id || c.serial == id)
        .unwrap_or_else(|| panic!("Vimba X finds no camera {id}: it finds {cameras:?}"))
        .clone();
    assert!(
        !found.transport.contains("Simulator"),
        "{CAMERA} names a simulated camera, {found:?}: the tests on a camera want a real one"
    );
    let beside: Vec<&str> = (cameras.iter())
        .filter(|c| c.id != found.id)
        .map(|c| c.id.as_str())
        .collect();
    eprintln!(
        "{}: {}, serial number {}, through {}; beside it, left closed: {beside:?}",
        found.id, found.model, found.serial, found.transport
    );
    (session, found)
}

/// The value of a mono frame's pixel `x` across and `y` down, of 8 bits or 16.
pub fn pixel(frame: &Frame, x: u32, y: u32) -> u32 {
    let layout = frame.layout();
    let row = y as usize * layout.stride;
    match layout.format {
        PixelFormat::Mono8 => u32::from(frame.data()[row + x as usize]),
        PixelFormat::Mono16 { .. } => {
            let at = row + 2 * x as usize;
            u32::from(u16::from_le_bytes([frame.data()[at], frame.data()[at + 1]]))
        }
        other => panic!("the tests on a camera read mono frames, not {other:?}"),
    }
}

/// The mean of a mono frame's pixels, every `every`th across and down.
pub fn mean(frame: &Frame, every: u32) -> f64 {
    let layout = frame.layout();
    let (mut sum, mut n) = (0u64, 0u64);
    for y in (0..layout.height).step_by(every as usize) {
        for x in (0..layout.width).step_by(every as usize) {
            sum += u64::from(pixel(frame, x, y));
            n += 1;
        }
    }
    sum as f64 / n.max(1) as f64
}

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
