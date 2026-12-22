//! The camera's contract suite on fakes shaped as the cameras the drivers will meet (P0.14):
//! pylon's emulator and two of Vimba X's simulated cameras, as P0.05 found them, and the
//! Tucsen MIChrome 20, as Tetera measured it. Each shape is what its driver's capabilities
//! would read, so these tests check that the HAL can say what each camera does, and that
//! the suite asks nothing of a camera that it lacks: no gain, no trigger, no frame rate,
//! no binning, no run `Once`, exposures that hang on the mode and the depth.
//!
//! The sensors are smaller than the cameras', so frames are quick to draw; the rest is as
//! found. The sources: `docs/hardware/basler.md`, `docs/hardware/allied-vision.md` and
//! `docs/hal-walkthrough/camera.md`.

use std::sync::Arc;
use std::time::Duration;
use tetera_core::frame::{BayerPattern, Binning};
use tetera_core::{ErrorKind, PixelFormat, SystemClock};
use tetera_hal::camera::{
    Auto, BinningMode, Camera, CameraCapabilities, CameraConfig, CameraMode, ModeField, ModeFormat,
    RoiSteps, Stamps, Stepped, Trigger, WhiteBalanceRange,
};
use tetera_hal::contract::{WAIT, camera as contract};
use tetera_hal::fake::camera::{FakeCamera, capabilities};
use tetera_hal::span::Span;

fn stepped(min: f64, max: f64, step: Option<f64>) -> Stepped {
    Stepped {
        span: Span { min, max },
        step,
    }
}

fn format(format: PixelFormat, max_fps: f64, exposure_ms: Stepped) -> ModeFormat {
    ModeFormat {
        format,
        max_fps,
        exposure_ms,
    }
}

fn mono16(bits: u8) -> PixelFormat {
    PixelFormat::mono16(bits).unwrap()
}

fn bayer16(bits: u8) -> PixelFormat {
    PixelFormat::bayer16(BayerPattern::Rggb, bits).unwrap()
}

const BAYER8: PixelFormat = PixelFormat::Bayer8 {
    pattern: BayerPattern::Rggb,
};

/// The suite, on a fake that can do what `caps` say.
fn keeps_the_contract(caps: CameraCapabilities) {
    let make = || -> Box<dyn Camera> {
        let clock = Arc::new(SystemClock::new());
        Box::new(FakeCamera::with_capabilities(clock, caps.clone()).expect("a fake of the shape"))
    };
    contract::all(&make, WAIT);
}

/// pylon's camera emulator, as its driver reads it: one mode of `WidthMax` × `HeightMax`;
/// the formats it would offer, RGB for BGR; binning 1 to 4 each way, summed or averaged;
/// `ExposureTime` 1 to 10,000,000 µs with no increment; `Gain` 0 to 48 dB, as a factor;
/// no white balance; `AcquisitionFrameRate` 0.01 to 5,000 Hz; a software trigger; and every
/// frame stamped 0, so stamped as it comes.
fn pylon_emulator() -> CameraCapabilities {
    let exposure = stepped(0.001, 10_000.0, None);
    let formats = [
        PixelFormat::Mono8,
        mono16(12),
        PixelFormat::Rgb8,
        BAYER8,
        bayer16(12),
    ];
    CameraCapabilities {
        model: "Emulation".into(),
        serial: Some("0815-0000".into()),
        modes: vec![CameraMode {
            id: 0,
            name: "full".into(),
            width: 128,
            height: 128,
            field: ModeField::Full,
            formats: (formats.iter())
                .map(|&f| format(f, 100.0, exposure))
                .collect(),
            pixel_um: None,
        }],
        binnings: (1..=4)
            .flat_map(|x| (1..=4).map(move |y| Binning { x, y }))
            .filter(|&b| b != Binning::NONE)
            .collect(),
        binning_modes: vec![BinningMode::Sum, BinningMode::Average],
        roi: Some(RoiSteps {
            offset: (1, 1),
            size: (1, 1),
            min: (1, 1),
        }),
        exposure_auto: vec![Auto::Off, Auto::Once, Auto::Continuous],
        gain: Some(stepped(1.0, 10f64.powf(48.0 / 20.0), None)),
        white_balance: None,
        frame_rate: Some(stepped(0.01, 5_000.0, None)),
        triggers: vec![Trigger::FreeRun, Trigger::Software],
        stamps: Stamps::Arrival,
    }
}

/// Vimba X's `DEV_Cam2`, a G1-510c: colour, RGB8 by default; packed formats unpacked and
/// BGR and YCbCr left out; each format at its own most rate, `AcquisitionFrameRate`'s; ROI
/// steps of 8 across and 2 down; `ExposureTime` 1 to 10,000,000 µs in steps of 1; no gain,
/// no automatic setting, no white balance and no binning; a software trigger; and its
/// frames stamped in its own ticks.
fn vimba_g1_510c() -> CameraCapabilities {
    let exposure = stepped(0.001, 10_000.0, Some(0.001));
    let formats = [
        (PixelFormat::Rgb8, 6.17),
        (PixelFormat::Mono8, 12.39),
        (mono16(10), 8.24),
        (mono16(12), 8.24),
        (BAYER8, 12.39),
        (bayer16(12), 8.24),
    ];
    CameraCapabilities {
        model: "Camera Simulator (G1-510c)".into(),
        serial: Some("02775".into()),
        modes: vec![CameraMode {
            id: 0,
            name: "full".into(),
            width: 160,
            height: 128,
            field: ModeField::Full,
            formats: (formats.iter())
                .map(|&(f, fps)| format(f, fps, exposure))
                .collect(),
            pixel_um: None,
        }],
        binnings: Vec::new(),
        binning_modes: Vec::new(),
        roi: Some(RoiSteps {
            offset: (8, 2),
            size: (8, 2),
            min: (8, 2),
        }),
        exposure_auto: Vec::new(),
        gain: None,
        white_balance: None,
        frame_rate: Some(stepped(0.1, 12.39, None)),
        triggers: vec![Trigger::FreeRun, Trigger::Software],
        stamps: Stamps::Camera,
    }
}

/// Vimba X's `DEV_Cam1`, a G1-030 VSWIR: `DEV_Cam2`'s, but mono, and every ROI step 1.
fn vimba_g1_030() -> CameraCapabilities {
    let exposure = stepped(0.001, 10_000.0, Some(0.001));
    let mut caps = vimba_g1_510c();
    caps.model = "Camera Simulator (G1-030_VSWIR)".into();
    caps.serial = Some("0D512".into());
    let mode = &mut caps.modes[0];
    (mode.width, mode.height) = (82, 65);
    mode.formats = vec![
        format(PixelFormat::Mono8, 23.40, exposure),
        format(mono16(12), 22.00, exposure),
    ];
    caps.roi = Some(RoiSteps {
        offset: (1, 1),
        size: (1, 1),
        min: (1, 1),
    });
    caps.frame_rate = Some(stepped(0.1, 23.40, None));
    caps
}

/// The MIChrome 20 on TUCam: three modes, the full sensor and two binned on the sensor, each
/// in 8 or 16 bits; exposures in steps of a row's time, which the mode and the depth set,
/// a frame taking 3,743 rows' time; even ROI offsets and widths across; a white balance of
/// 0 to 1,366 for each colour, 256 neutral, so 0 to about 5.3 in steps of 1/256; automatic
/// exposure and white balance on or off, never once; no HAL gain, as its steps' factors
/// aren't known; no frame rate and no trigger; and nothing stamped.
fn michrome_20() -> CameraCapabilities {
    // (mode, its binning, its pixel, its row's time in ms at 8 bits, its most at 8 bits)
    let modes = [
        (0, None, 2.4, 0.0184, 19_340.0),
        (1, Some(2), 4.8, 0.0050, 5_272.0),
        (2, Some(3), 7.2, 0.0039, 4_136.0),
    ];
    let modes = (modes.iter())
        .map(|&(id, binned, pixel_um, row, most)| {
            let n = binned.unwrap_or(1u8);
            // At 16 bits, a row takes twice as long.
            let at = |bits: f64| {
                let row = row * bits / 8.0;
                (
                    1e3 / (3_743.0 * row),
                    stepped(row, most * bits / 8.0, Some(row)),
                )
            };
            let (fps8, exposure8) = at(8.0);
            let (fps16, exposure16) = at(16.0);
            CameraMode {
                id,
                name: format!("resolution {id}"),
                width: 288 / u32::from(n),
                height: 192 / u32::from(n),
                field: binned.map_or(ModeField::Full, |n| ModeField::Binned {
                    binning: Binning { x: n, y: n },
                }),
                formats: vec![
                    format(BAYER8, fps8, exposure8),
                    format(bayer16(16), fps16, exposure16),
                ],
                pixel_um: Some(pixel_um),
            }
        })
        .collect();
    CameraCapabilities {
        model: "Tucsen MIChrome 20".into(),
        serial: None,
        modes,
        binnings: Vec::new(),
        binning_modes: Vec::new(),
        roi: Some(RoiSteps {
            offset: (2, 1),
            size: (2, 1),
            min: (2, 1),
        }),
        exposure_auto: vec![Auto::Off, Auto::Continuous],
        gain: None,
        white_balance: Some(WhiteBalanceRange {
            ratio: stepped(0.0, 1_366.0 / 256.0, Some(1.0 / 256.0)),
            auto: vec![Auto::Off, Auto::Continuous],
        }),
        frame_rate: None,
        triggers: vec![Trigger::FreeRun],
        stamps: Stamps::Arrival,
    }
}

#[test]
fn a_fake_shaped_as_pylons_emulator_keeps_the_contract() {
    keeps_the_contract(pylon_emulator());
}

#[test]
fn fakes_shaped_as_vimba_xs_simulated_cameras_keep_the_contract() {
    keeps_the_contract(vimba_g1_510c());
    keeps_the_contract(vimba_g1_030());
}

#[test]
fn a_fake_shaped_as_the_michrome_20_keeps_the_contract() {
    keeps_the_contract(michrome_20());
}

#[test]
fn each_shape_says_what_its_camera_lacks() {
    let pylon = pylon_emulator();
    let config = pylon.default_config();
    assert_eq!(
        (config.gain, config.white_balance, config.binning_mode),
        (Some(1.0), None, BinningMode::Sum)
    );
    let vimba = vimba_g1_510c();
    let config = vimba.default_config();
    assert_eq!((config.gain, config.frame_gain()), (None, 1.0));
    assert_eq!(
        config.format,
        PixelFormat::Rgb8,
        "RGB8 first, as by default"
    );
    let tucam = michrome_20();
    let config = tucam.default_config();
    assert_eq!(config.trigger, Trigger::FreeRun);
    // The exposure's least and step hang on the mode and the depth, as rows' times: 10 ms
    // is nearest 543 rows in mode 0 at 8 bits, 272 at 16, and 2,564 in mode 2 at 8.
    let at = |mode: u32, format: PixelFormat| {
        let config = CameraConfig {
            mode,
            format,
            exposure: Duration::from_millis(10),
            ..config.clone()
        };
        tucam.rounded(&config).exposure.as_secs_f64() * 1e3
    };
    // To the nanosecond a duration holds.
    let close = |a: f64, b: f64| (a - b).abs() < 1e-5;
    assert!(close(at(0, BAYER8), 543.0 * 0.0184), "{}", at(0, BAYER8));
    assert!(
        close(at(0, bayer16(16)), 272.0 * 0.0368),
        "{}",
        at(0, bayer16(16))
    );
    assert!(close(at(2, BAYER8), 2_564.0 * 0.0039), "{}", at(2, BAYER8));
    let short = CameraConfig {
        mode: 1,
        exposure: Duration::from_millis(6_000),
        ..config.clone()
    };
    assert_eq!(
        tucam.check(&short).unwrap_err().to_string(),
        "exposure: mode 1 in Bayer8 RGGB exposes 0.005 to 5272 ms, not 6000"
    );
    assert_eq!(
        tucam
            .check(&CameraConfig {
                gain: Some(2.0),
                ..config
            })
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidArgument,
        "a gain it hasn't is refused"
    );
}

#[test]
fn a_fake_refuses_capabilities_that_refuse_their_own_default() {
    let clock = Arc::new(SystemClock::new());
    let none = CameraCapabilities {
        modes: Vec::new(),
        ..capabilities(30.0)
    };
    let Err(err) = FakeCamera::with_capabilities(clock, none) else {
        panic!("capabilities without a mode are refused");
    };
    assert_eq!(err.kind(), ErrorKind::InvalidArgument);
    assert!(
        err.to_string()
            .contains("the fake camera's capabilities refuse their own default"),
        "{err}"
    );
}
