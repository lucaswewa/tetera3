//! Property tests of the configuration check, on cameras of every shape: what a camera
//! offers is taken; what it doesn't is named, setting by setting; rounding is done once.

use proptest::prelude::*;
use std::time::Duration;
use tetera_core::frame::{BayerPattern, Binning, PixelFormat};
use tetera_core::{ErrorKind, Rect};
use tetera_hal::camera::{
    Auto, CameraCapabilities, CameraConfig, CameraMode, ModeField, ModeFormat, RoiSteps, Stepped,
    Trigger, WhiteBalance, WhiteBalanceRange,
};
use tetera_hal::span::Span;

/// Every setting of a `CameraConfig`, by name.
const SETTINGS: [&str; 11] = [
    "mode",
    "format",
    "binning",
    "roi",
    "exposure",
    "exposure_auto",
    "gain",
    "white_balance",
    "white_balance_auto",
    "frame_rate",
    "trigger",
];

const FORMATS: [PixelFormat; 5] = [
    PixelFormat::Bayer16 {
        pattern: BayerPattern::Rggb,
        significant_bits: 12,
    },
    PixelFormat::Bayer8 {
        pattern: BayerPattern::Gbrg,
    },
    PixelFormat::Mono8,
    PixelFormat::Mono16 {
        significant_bits: 10,
    },
    PixelFormat::Rgb8,
];

fn stepped(least: f64) -> impl Strategy<Value = Stepped> {
    (
        least..least + 10.0,
        0.0..1_000.0,
        prop::option::of(0.001..1.0f64),
    )
        .prop_map(|(min, width, step)| Stepped {
            span: Span {
                min,
                max: min + width,
            },
            step,
        })
}

fn autos() -> impl Strategy<Value = Vec<Auto>> {
    (any::<bool>(), any::<bool>()).prop_map(|(once, continuous)| {
        let mut autos = vec![Auto::Off];
        autos.extend(once.then_some(Auto::Once));
        autos.extend(continuous.then_some(Auto::Continuous));
        autos
    })
}

fn mode(id: u32) -> impl Strategy<Value = CameraMode> {
    let formats = prop::sample::subsequence(FORMATS.to_vec(), 1..=FORMATS.len());
    (8u32..400, 8u32..300, formats, 1.0..200.0f64).prop_map(move |(w, h, formats, fps)| {
        CameraMode {
            id,
            name: format!("mode {id}"),
            width: w * 4,
            height: h * 4,
            field: ModeField::Full,
            formats: (formats.into_iter())
                .map(|format| ModeFormat {
                    format,
                    max_fps: fps,
                })
                .collect(),
            pixel_um: None,
        }
    })
}

fn capabilities() -> impl Strategy<Value = CameraCapabilities> {
    let modes =
        (1usize..4).prop_flat_map(|n| (0..n as u32).map(|i| mode(i * 3 + 1)).collect::<Vec<_>>());
    let binnings = prop::sample::subsequence(vec![2u8, 3, 4], 0..=3);
    let roi = prop::option::of((1u32..4, 1u32..4, 1u32..4, 1u32..4, 1u32..16, 1u32..16));
    let balance = prop::option::of((stepped(0.1), autos()));
    let more = (balance, prop::option::of(stepped(0.5)), any::<bool>());
    (
        modes,
        binnings,
        roi,
        stepped(0.001),
        autos(),
        stepped(1.0),
        more,
    )
        .prop_map(
            |(modes, binnings, roi, exposure_ms, exposure_auto, gain, (balance, rate, soft))| {
                CameraCapabilities {
                    model: "Any".into(),
                    serial: None,
                    modes,
                    binnings: (binnings.into_iter())
                        .map(|n| Binning { x: n, y: n })
                        .collect(),
                    roi: roi.map(|(ox, oy, sx, sy, mx, my)| RoiSteps {
                        offset: (ox, oy),
                        size: (sx * 2, sy * 2),
                        min: (mx, my),
                    }),
                    exposure_ms,
                    exposure_auto,
                    gain,
                    white_balance: balance.map(|(ratio, auto)| WhiteBalanceRange { ratio, auto }),
                    frame_rate: rate,
                    triggers: if soft {
                        vec![Trigger::FreeRun, Trigger::Software]
                    } else {
                        vec![Trigger::FreeRun]
                    },
                }
            },
        )
}

/// A value within `range`, `t` of the way up.
fn within(range: &Stepped, t: f64) -> f64 {
    range.span.min + (range.span.max - range.span.min) * t
}

/// Picks one of `items` by a number from 0 to 1.
fn pick<T: Copy>(items: &[T], t: f64) -> T {
    items[((t * items.len() as f64) as usize).min(items.len() - 1)]
}

/// A camera, and a configuration made of what it offers.
fn offered() -> impl Strategy<Value = (CameraCapabilities, CameraConfig)> {
    let choices = prop::collection::vec(0.0..1.0f64, 14);
    (capabilities(), choices).prop_map(|(caps, t)| {
        let mode = pick(&caps.modes.iter().collect::<Vec<_>>(), t[0]);
        let format = pick(&mode.formats, t[1]).format;
        let mut binnings = vec![Binning::NONE];
        binnings.extend(&caps.binnings);
        let roi = caps.roi.filter(|_| t[2] < 0.7).map(|steps| {
            // Whole steps, at least 16 pixels each way, so that binning leaves pixels. A mode
            // is at least 32 pixels, and a step at most 6, so that there is always one.
            let fit = |len: u32, offset: u32, size: u32, least: u32, a: f64, b: f64| {
                let size_steps = (least.max(16).div_ceil(size)..=len / size).collect::<Vec<_>>();
                let n = pick(&size_steps, a) * size;
                let corner = pick(&(0..=(len - n) / offset).collect::<Vec<_>>(), b) * offset;
                (corner, n)
            };
            let (ox, oy) = steps.offset;
            let (x, w) = fit(mode.width, ox, steps.size.0, steps.min.0, t[3], t[4]);
            let (y, h) = fit(mode.height, oy, steps.size.1, steps.min.1, t[5], t[6]);
            Rect::new(x, y, w, h)
        });
        let ms = within(&caps.exposure_ms, t[7]);
        let config = CameraConfig {
            mode: mode.id,
            format,
            binning: pick(&binnings, t[8]),
            roi,
            exposure: Duration::from_secs_f64(ms / 1e3),
            exposure_auto: pick(&caps.exposure_auto, t[9]),
            gain: within(&caps.gain, t[10]),
            white_balance: caps.white_balance.as_ref().map(|range| WhiteBalance {
                red: within(&range.ratio, t[11]),
                green: within(&range.ratio, 0.5),
                blue: within(&range.ratio, t[12]),
            }),
            white_balance_auto: (caps.white_balance.as_ref())
                .map_or(Auto::Off, |range| pick(&range.auto, t[13])),
            frame_rate: caps.frame_rate.map(|range| within(&range, t[13]).max(0.5)),
            trigger: pick(&caps.triggers, t[2]),
        };
        (caps, config)
    })
}

/// Any configuration at all, most of them wrong.
fn anything() -> impl Strategy<Value = CameraConfig> {
    let roi = prop::option::of((0u32..3_000, 0u32..3_000, 0u32..3_000, 0u32..3_000));
    let balance = prop::option::of((-1.0..20.0f64, -1.0..20.0f64, -1.0..20.0f64));
    let auto = || prop::sample::select(vec![Auto::Off, Auto::Once, Auto::Continuous]);
    let rest = (
        prop::option::of(-10.0..500.0f64),
        prop::sample::select(vec![Trigger::FreeRun, Trigger::Software]),
        auto(),
        auto(),
    );
    (
        0u32..12,
        prop::sample::select(FORMATS.to_vec()),
        (1u8..=4, 1u8..=4),
        roi,
        0.0..20_000.0f64,
        prop_oneof![-5.0..100.0f64, Just(f64::NAN)],
        balance,
        rest,
    )
        .prop_map(|(mode, format, (bx, by), roi, ms, gain, balance, rest)| {
            let (frame_rate, trigger, exposure_auto, white_balance_auto) = rest;
            CameraConfig {
                mode,
                format,
                binning: Binning { x: bx, y: by },
                roi: roi.map(|(x, y, w, h)| Rect::new(x, y, w, h)),
                exposure: Duration::from_secs_f64(ms / 1e3),
                exposure_auto,
                gain,
                white_balance: balance.map(|(red, green, blue)| WhiteBalance { red, green, blue }),
                white_balance_auto,
                frame_rate,
                trigger,
            }
        })
}

proptest! {
    #[test]
    fn what_a_camera_offers_it_takes_and_lays_out((caps, config) in offered()) {
        prop_assert_eq!(caps.problems(&config), vec![]);
        let layout = caps.layout(&config).unwrap();
        let mode = caps.mode(config.mode).unwrap();
        prop_assert!(layout.width > 0 && layout.height > 0);
        prop_assert!(layout.width <= mode.width && layout.height <= mode.height);
        prop_assert!(caps.frame_time(&config).unwrap() >= config.exposure);
        prop_assert!(caps.check(&caps.default_config()).is_ok());
    }

    #[test]
    fn the_check_fails_exactly_when_there_is_a_problem_and_names_them_all(
        caps in capabilities(),
        config in anything(),
    ) {
        let problems = caps.problems(&config);
        for p in &problems {
            prop_assert!(SETTINGS.contains(&p.setting.as_str()), "{}", p.setting);
        }
        match caps.check(&config) {
            Ok(()) => prop_assert!(problems.is_empty()),
            Err(e) => {
                prop_assert_eq!(e.kind(), ErrorKind::InvalidArgument);
                let said: Vec<String> = problems.iter().map(|p| p.to_string()).collect();
                prop_assert_eq!(e.message(), said.join("; "));
            }
        }
        prop_assert_eq!(caps.layout(&config).is_ok(), problems.is_empty());
    }

    #[test]
    fn rounding_is_done_once_and_keeps_a_taken_config_taken((caps, config) in offered()) {
        let once = caps.rounded(&config);
        prop_assert_eq!(&caps.rounded(&once), &once);
        prop_assert_eq!(caps.problems(&once), vec![]);
        prop_assert!(config.same_stream(&once));
        if let Some(step) = caps.exposure_ms.step {
            let (was, now) = (config.exposure.as_secs_f64() * 1e3, once.exposure.as_secs_f64() * 1e3);
            // The nearest step, or the highest within the range when the next is past it.
            let highest = now + step > caps.exposure_ms.span.max;
            prop_assert!((was - now).abs() <= step / 2.0 + 1e-6 || highest, "{} to {}", was, now);
        }
        if caps.gain.step.is_none() {
            prop_assert_eq!(once.gain, config.gain);
        }
    }

    #[test]
    fn one_setting_out_of_its_range_is_named_alone(
        (caps, config) in offered(),
        which in 0usize..5,
    ) {
        let mut bad = config.clone();
        let setting = match which {
            0 => {
                bad.mode = 999;
                "mode"
            }
            1 => {
                bad.exposure = Duration::from_secs_f64(caps.exposure_ms.span.max * 2.0 / 1e3 + 1.0);
                "exposure"
            }
            2 => {
                bad.gain = caps.gain.span.min - 1.0;
                "gain"
            }
            3 => match (&caps.frame_rate, &mut bad.frame_rate) {
                (Some(range), Some(fps)) => {
                    *fps = range.span.max + 1.0;
                    "frame_rate"
                }
                _ => {
                    bad.frame_rate = if caps.frame_rate.is_some() { Some(-1.0) } else { Some(1.0) };
                    "frame_rate"
                }
            },
            _ => match (&caps.white_balance, &mut bad.white_balance) {
                (Some(range), Some(balance)) => {
                    balance.red = range.ratio.span.max + 1.0;
                    "white_balance"
                }
                _ => {
                    bad.white_balance = Some(WhiteBalance::NEUTRAL);
                    "white_balance"
                }
            },
        };
        let named: Vec<String> = caps.problems(&bad).into_iter().map(|p| p.setting).collect();
        // A missing mode hides what depends on it: the format, the ROI, the binning's room.
        prop_assert_eq!(named, vec![setting.to_string()]);
    }
}
