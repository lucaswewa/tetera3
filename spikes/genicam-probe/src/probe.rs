//! The probe's runs, on a camera either SDK opened: its features as a table, grabs
//! measured, and the checks the HAL's review needs. The runs measure the simulators, on
//! the host's clock: this is a spike, outside the workspace's clock rule.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::SdkError;
use crate::camera::{Camera, Feature, Kind};
use crate::measure::{self, Kept, Summary, Tally};

/// The features the HAL's camera relies on (ADR-0008 and its walk-through), with the
/// names an SDK may give some of them instead, and those that say how the camera is set.
pub const HAL: &[&str] = &[
    "DeviceVendorName",
    "DeviceModelName",
    "DeviceSerialNumber",
    "DeviceFirmwareVersion",
    "SensorWidth",
    "SensorHeight",
    "WidthMax",
    "HeightMax",
    "SensorPixelWidth",
    "SensorPixelHeight",
    "Width",
    "Height",
    "OffsetX",
    "OffsetY",
    "PixelFormat",
    "PayloadSize",
    "BinningSelector",
    "BinningHorizontalMode",
    "BinningHorizontal",
    "BinningVerticalMode",
    "BinningVertical",
    "ExposureMode",
    "ExposureTime",
    "ExposureTimeAbs",
    "ExposureAuto",
    "GainSelector",
    "Gain",
    "GainRaw",
    "GainAuto",
    "BalanceRatioSelector",
    "BalanceRatio",
    "BalanceRatioAbs",
    "BalanceWhiteAuto",
    "AcquisitionMode",
    "AcquisitionStart",
    "AcquisitionStop",
    "AcquisitionFrameRateEnable",
    "AcquisitionFrameRate",
    "AcquisitionFrameRateAbs",
    "ResultingFrameRate",
    "ResultingFrameRateAbs",
    "DeviceLinkSpeed",
    "DeviceLinkThroughputLimitMode",
    "DeviceLinkThroughputLimit",
    "TriggerSelector",
    "TriggerMode",
    "TriggerSource",
    "TriggerActivation",
    "TriggerSoftware",
    "ChunkModeActive",
    "ChunkSelector",
    "ChunkEnable",
    "GevTimestampTickFrequency",
    "TimestampLatch",
    "TimestampLatchValue",
    "UserSetSelector",
    "UserSetLoad",
    "TestImageSelector",
    "TestPattern",
    "ImageFilename",
    "ImageFileMode",
];

/// A feature's type, as the table names it.
fn kind_name(kind: &Kind) -> &'static str {
    match kind {
        Kind::Integer { .. } => "integer",
        Kind::Float { .. } => "float",
        Kind::Enumeration { .. } => "enumeration",
        Kind::Boolean => "boolean",
        Kind::Command => "command",
        Kind::Text => "string",
        Kind::Other(_) => "other",
    }
}

/// A number as the tables give it: without a fraction where it has none.
fn number(v: f64) -> String {
    match () {
        _ if v.abs() >= 1e15 => format!("{v:e}"),
        _ if v.fract() == 0.0 => format!("{v:.0}"),
        _ => format!("{v}"),
    }
}

/// What a feature takes, as the tables give it.
fn range(kind: &Kind) -> String {
    match kind {
        Kind::Integer { min, max, inc } => format!("{min} to {max}, step {inc}"),
        Kind::Float {
            min,
            max,
            inc,
            unit,
        } => {
            let step = inc.map_or("no step given".to_owned(), |s| {
                format!("step {}", number(s))
            });
            let unit = match unit.is_empty() {
                true => String::new(),
                false => format!(" {unit}"),
            };
            format!("{} to {}{unit}, {step}", number(*min), number(*max))
        }
        Kind::Enumeration { choices } => choices.join(", "),
        Kind::Other(what) => what.clone(),
        _ => String::new(),
    }
}

/// A table row for `feature`, named `label`.
fn row(label: &str, feature: &Feature) -> String {
    let access = match (feature.readable, feature.writable) {
        (true, true) => "RW",
        (true, false) => "RO",
        (false, true) => "WO",
        (false, false) => "—",
    };
    let value = feature.value.as_deref().unwrap_or("");
    let (kind, range) = (kind_name(&feature.kind), range(&feature.kind));
    format!("| `{label}` | {kind} | {access} | {value} | {range} |")
}

/// A table of the features `names`: each one's type, access, value, and range or choices,
/// and `BalanceRatio` for each colour its selector offers. A name the camera hasn't is
/// listed as absent.
pub fn feature_table(camera: &dyn Camera, names: &[&str]) -> Result<String, SdkError> {
    let mut table = String::from(
        "| Feature | Type | Access | Value | Range or choices |\n|---|---|---|---|---|\n",
    );
    for &name in names {
        let Some(feature) = camera.feature(name)? else {
            let _ = writeln!(table, "| `{name}` | absent | | | |");
            continue;
        };
        let _ = writeln!(table, "{}", row(name, &feature));
        let selector = name == "BalanceRatioSelector";
        if let (true, Kind::Enumeration { choices }) = (selector, &feature.kind) {
            let before = feature.value.clone();
            for colour in choices {
                camera.set(name, colour)?;
                for ratio in ["BalanceRatio", "BalanceRatioAbs"] {
                    if let Some(ratio_feature) = camera.feature(ratio)? {
                        let label = format!("{ratio}[{colour}]");
                        let _ = writeln!(table, "{}", row(&label, &ratio_feature));
                    }
                }
            }
            if let Some(before) = before {
                camera.set(name, &before)?;
            }
        }
    }
    Ok(table)
}

/// Every feature the camera has, by type: a line for each type, its features' names.
pub fn every_feature(camera: &dyn Camera) -> Result<String, SdkError> {
    let mut by_kind: std::collections::BTreeMap<&str, Vec<String>> = Default::default();
    let names = camera.names()?;
    for name in &names {
        let kind = match camera.feature(name)? {
            Some(feature) => kind_name(&feature.kind),
            None => "unlisted",
        };
        by_kind.entry(kind).or_default().push(format!("`{name}`"));
    }
    let mut out = format!("{} features.\n\n", names.len());
    for (kind, names) in by_kind {
        let _ = writeln!(out, "- **{kind}** ({}): {}", names.len(), names.join(", "));
    }
    Ok(out)
}

/// Grabs for `time`, tallying every frame, and keeps the `keep_at`th whole one.
pub fn grab_for(
    camera: &dyn Camera,
    time: Duration,
    buffers: usize,
    keep_at: u64,
) -> Result<(Summary, Option<Kept>), SdkError> {
    let tally = Arc::new(Mutex::new(Tally::keeping(keep_at)));
    let start = Instant::now();
    let deliver = {
        let tally = Arc::clone(&tally);
        move |frame: crate::camera::Grabbed<'_>| {
            let at = start.elapsed();
            tally
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .record(&frame, at);
        }
    };
    let grabbing = camera.grab(buffers, Box::new(deliver))?;
    std::thread::sleep(time);
    let stopped = grabbing.stop();
    let elapsed = start.elapsed();
    stopped?;
    let tally = tally.lock().unwrap_or_else(|e| e.into_inner());
    Ok((tally.summary(elapsed), tally.kept.clone()))
}

/// How long `done` took to hold, polled every 10 ms, up to `most`; `None` if it didn't.
fn until(most: Duration, mut done: impl FnMut() -> bool) -> Option<Duration> {
    let start = Instant::now();
    loop {
        if done() {
            return Some(start.elapsed());
        }
        if start.elapsed() > most {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The first of `names` the camera has.
fn first_of(camera: &dyn Camera, names: &[&str]) -> Result<Option<Feature>, SdkError> {
    for name in names {
        if let Some(feature) = camera.feature(name)? {
            return Ok(Some(feature));
        }
    }
    Ok(None)
}

/// `feature`'s choices, if it's an enumeration.
fn choices(feature: &Feature) -> &[String] {
    match &feature.kind {
        Kind::Enumeration { choices } => choices,
        _ => &[],
    }
}

/// Sets `name` to `value`, saying what happened in a few words.
fn try_set(camera: &dyn Camera, name: &str, value: &str) -> String {
    match camera.set(name, value) {
        Ok(()) => format!(
            "`{name}` = {value}: taken, reads {}",
            camera.get(name).unwrap_or_default()
        ),
        Err(error) => format!("`{name}` = {value}: refused ({error})"),
    }
}

/// The checks: automatic settings run `Once`, the software trigger, the rate against the
/// exposure and the limits, changes while grabbing, an ROI and binning. Each is a line of
/// the report; each puts back what it changed.
pub fn checks(camera: &dyn Camera) -> Result<String, SdkError> {
    let mut out = String::new();
    for auto in ["ExposureAuto", "GainAuto", "BalanceWhiteAuto"] {
        let _ = writeln!(out, "- {}", auto_once(camera, auto)?);
    }
    let _ = writeln!(out, "- {}", software_trigger(camera)?);
    let _ = writeln!(out, "- {}", rate_against_exposure(camera)?);
    let _ = writeln!(out, "- {}", frame_rate_limit(camera)?);
    let _ = writeln!(out, "- {}", throughput_limit(camera)?);
    let _ = writeln!(out, "- {}", live_changes(camera)?);
    let _ = writeln!(out, "- {}", roi(camera)?);
    let _ = writeln!(out, "- {}", binning(camera)?);
    Ok(out)
}

/// Whether `name`, run `Once` while grabbing, reads `Off` again, and how soon.
fn auto_once(camera: &dyn Camera, name: &str) -> Result<String, SdkError> {
    let Some(feature) = camera.feature(name)? else {
        return Ok(format!("**`{name}`:** absent"));
    };
    if !choices(&feature).iter().any(|c| c == "Once") {
        return Ok(format!(
            "**`{name}`:** no `Once`; its choices are {}",
            range(&feature.kind)
        ));
    }
    let grabbing = camera.grab(4, Box::new(|_| {}))?;
    let set = camera.set(name, "Once");
    let settled = set.is_ok().then(|| {
        until(Duration::from_secs(10), || {
            camera.get(name).is_ok_and(|v| v != "Once")
        })
    });
    let reads = camera.get(name).unwrap_or_default();
    let _ = camera.set(name, "Off");
    grabbing.stop()?;
    Ok(match (set, settled.flatten()) {
        (Err(error), _) => format!("**`{name}` = Once:** refused ({error})"),
        (Ok(()), Some(after)) => format!(
            "**`{name}` = Once,** while grabbing: reads {reads} after {:.2} s",
            after.as_secs_f64()
        ),
        (Ok(()), None) => {
            format!("**`{name}` = Once,** while grabbing: still reads {reads} after 10 s")
        }
    })
}

/// Whether a software trigger gives one frame for each, and none without.
fn software_trigger(camera: &dyn Camera) -> Result<String, SdkError> {
    if camera.feature("TriggerSoftware")?.is_none() {
        return Ok("**Software trigger:** no `TriggerSoftware`".into());
    }
    if camera.feature("TriggerSelector")?.is_some() {
        camera.set("TriggerSelector", "FrameStart")?;
    }
    let source = camera.get("TriggerSource").unwrap_or_default();
    camera.set("TriggerMode", "On")?;
    camera.set("TriggerSource", "Software")?;
    let count = Arc::new(Mutex::new(0u64));
    let deliver = {
        let count = Arc::clone(&count);
        move |frame: crate::camera::Grabbed<'_>| {
            if frame.complete {
                *count.lock().unwrap_or_else(|e| e.into_inner()) += 1;
            }
        }
    };
    let frames = || *count.lock().unwrap_or_else(|e| e.into_inner());
    let grabbing = camera.grab(4, Box::new(deliver))?;
    // A probe's pause, not a test's: frames that come without a trigger come in it.
    std::thread::sleep(Duration::from_secs(1));
    let untriggered = frames();
    let mut waits = Vec::new();
    for _ in 0..5 {
        let before = frames();
        camera.execute("TriggerSoftware")?;
        let waited = until(Duration::from_secs(5), || frames() > before);
        waits.push(waited.map(|w| w.as_secs_f64() * 1e3));
    }
    std::thread::sleep(Duration::from_millis(500));
    let total = frames();
    grabbing.stop()?;
    camera.set("TriggerMode", "Off")?;
    if !source.is_empty() {
        let _ = camera.set("TriggerSource", &source);
    }
    let waits: Vec<String> = (waits.iter())
        .map(|w| w.map_or("none in 5 s".into(), |ms| format!("{ms:.0} ms")))
        .collect();
    Ok(format!(
        "**Software trigger** (`TriggerMode` On, `TriggerSource` Software): {untriggered} frames \
         in the second before any trigger; 5 triggers, each frame after {}; {} frames in all",
        waits.join(", "),
        total - untriggered
    ))
}

/// The exposure feature, `ExposureTime` or `ExposureTimeAbs`.
fn exposure(camera: &dyn Camera) -> Result<Option<Feature>, SdkError> {
    first_of(camera, &["ExposureTime", "ExposureTimeAbs"])
}

/// The rate at exposures from 1 to 200 ms, against what `ResultingFrameRate` says.
fn rate_against_exposure(camera: &dyn Camera) -> Result<String, SdkError> {
    let Some(feature) = exposure(camera)? else {
        return Ok("**Rate against exposure:** no exposure feature".into());
    };
    let Kind::Float { min, max, .. } = feature.kind else {
        return Ok(format!(
            "**Rate against exposure:** `{}` isn't a float",
            feature.name
        ));
    };
    let resulting = first_of(camera, &["ResultingFrameRate", "ResultingFrameRateAbs"])?;
    let before = feature.value.clone().unwrap_or_default();
    let mut points = Vec::new();
    for us in [1_000.0, 10_000.0, 50_000.0, 100_000.0, 200_000.0] {
        if us < min || us > max {
            continue;
        }
        camera.set(&feature.name, &us.to_string())?;
        let says = match &resulting {
            Some(r) => camera.get(&r.name).unwrap_or_default(),
            None => "—".into(),
        };
        let (summary, _) = grab_for(camera, Duration::from_secs(3), 8, 0)?;
        let says: f64 = says.parse().unwrap_or(f64::NAN);
        points.push(format!(
            "{} ms: {:.2} fps (says {says:.2})",
            us / 1e3,
            summary.fps
        ));
    }
    camera.set(&feature.name, &before)?;
    Ok(format!(
        "**Rate against exposure** (`{}`; the camera's figure from `{}`): {}",
        feature.name,
        resulting.map_or("nothing".into(), |r| r.name),
        points.join("; ")
    ))
}

/// The rate held by `AcquisitionFrameRate`.
fn frame_rate_limit(camera: &dyn Camera) -> Result<String, SdkError> {
    let Some(rate) = first_of(camera, &["AcquisitionFrameRate", "AcquisitionFrameRateAbs"])? else {
        return Ok("**Frame rate limit:** no `AcquisitionFrameRate`".into());
    };
    let enable = camera.feature("AcquisitionFrameRateEnable")?;
    let before = (
        rate.value.clone(),
        enable.as_ref().and_then(|e| e.value.clone()),
    );
    let mut out = format!("**Frame rate limit** (`{}`", rate.name);
    if enable.is_some() {
        out.push_str(", with `AcquisitionFrameRateEnable` true");
        camera.set("AcquisitionFrameRateEnable", "true")?;
    }
    out.push_str("): ");
    let (summary, _) = grab_for(camera, Duration::from_secs(3), 8, 0)?;
    let free = summary.fps;
    let target = match camera.feature(&rate.name)?.map(|f| f.kind) {
        Some(Kind::Float { min, max, .. }) => (free / 2.0).clamp(min, max),
        _ => free / 2.0,
    };
    let set = try_set(camera, &rate.name, &format!("{target:.3}"));
    let (held, _) = grab_for(camera, Duration::from_secs(3), 8, 0)?;
    let _ = write!(
        out,
        "{:.2} fps as it stood; {set}; then {:.2} fps",
        free, held.fps
    );
    if let Some(value) = before.0 {
        let _ = camera.set(&rate.name, &value);
    }
    if let Some(value) = before.1 {
        let _ = camera.set("AcquisitionFrameRateEnable", &value);
    }
    Ok(out)
}

/// The rate under `DeviceLinkThroughputLimit` at a fifth of its most.
fn throughput_limit(camera: &dyn Camera) -> Result<String, SdkError> {
    let Some(limit) = camera.feature("DeviceLinkThroughputLimit")? else {
        return Ok("**Throughput limit:** no `DeviceLinkThroughputLimit`".into());
    };
    let Kind::Integer { min, max, inc } = limit.kind else {
        return Ok(format!("**Throughput limit:** {}", range(&limit.kind)));
    };
    let mode = camera.feature("DeviceLinkThroughputLimitMode")?;
    let before = (
        limit.value.clone(),
        mode.as_ref().and_then(|m| m.value.clone()),
    );
    if mode.is_some() {
        camera.set("DeviceLinkThroughputLimitMode", "On")?;
    }
    let (free, _) = grab_for(camera, Duration::from_secs(3), 8, 0)?;
    let target = (min + ((max / 5 - min) / inc.max(1)) * inc.max(1)).clamp(min, max);
    let set = try_set(camera, "DeviceLinkThroughputLimit", &target.to_string());
    let (held, _) = grab_for(camera, Duration::from_secs(3), 8, 0)?;
    if let Some(value) = before.0 {
        let _ = camera.set("DeviceLinkThroughputLimit", &value);
    }
    if let Some(value) = before.1 {
        let _ = camera.set("DeviceLinkThroughputLimitMode", &value);
    }
    Ok(format!(
        "**Throughput limit:** {:.2} fps ({:.1} MB/s) at {}; {set}; then {:.2} fps ({:.1} MB/s)",
        free.fps,
        free.mb_per_s,
        before_value(&limit),
        held.fps,
        held.mb_per_s
    ))
}

fn before_value(feature: &Feature) -> String {
    feature.value.clone().unwrap_or_default()
}

/// Which settings take a change while grabbing: the exposure, gain and white balance the
/// HAL changes live, and the format and size it doesn't.
fn live_changes(camera: &dyn Camera) -> Result<String, SdkError> {
    let grabbing = camera.grab(4, Box::new(|_| {}))?;
    let mut changes = Vec::new();
    if let Some(exposure) = exposure(camera)? {
        let value = exposure.value.clone().unwrap_or_default();
        let doubled = value
            .parse::<f64>()
            .map(|v| (v * 2.0).to_string())
            .unwrap_or_default();
        changes.push(try_set(camera, &exposure.name, &doubled));
        let _ = camera.set(&exposure.name, &value);
    }
    if let Some(gain) = first_of(camera, &["Gain", "GainRaw"])? {
        let (value, kind) = (gain.value.clone().unwrap_or_default(), gain.kind.clone());
        let other = match kind {
            Kind::Float { min, max, .. } => number((min + max) / 2.0),
            Kind::Integer { min, max, .. } => ((min + max) / 2).to_string(),
            _ => value.clone(),
        };
        changes.push(try_set(camera, &gain.name, &other));
        let _ = camera.set(&gain.name, &value);
    }
    if let Some(format) = camera.feature("PixelFormat")? {
        let value = format.value.clone().unwrap_or_default();
        let other = choices(&format).iter().find(|c| **c != value).cloned();
        if let Some(other) = other {
            changes.push(try_set(camera, "PixelFormat", &other));
            let _ = camera.set("PixelFormat", &value);
        }
    }
    if let Some(Feature {
        kind: Kind::Integer { min, .. },
        value: Some(value),
        ..
    }) = camera.feature("Width")?
    {
        changes.push(try_set(camera, "Width", &min.to_string()));
        let _ = camera.set("Width", &value);
    }
    grabbing.stop()?;
    Ok(format!("**While grabbing:** {}", changes.join("; ")))
}

/// An integer feature's range and step, if it has one.
fn int_range(camera: &dyn Camera, name: &str) -> Result<Option<(i64, i64, i64, String)>, SdkError> {
    Ok(match camera.feature(name)? {
        Some(Feature {
            kind: Kind::Integer { min, max, inc },
            value: Some(value),
            ..
        }) => Some((min, max, inc.max(1), value)),
        _ => None,
    })
}

/// A frame of half the size, offset by a step, and the rate it gives.
fn roi(camera: &dyn Camera) -> Result<String, SdkError> {
    let (Some(width), Some(height)) = (int_range(camera, "Width")?, int_range(camera, "Height")?)
    else {
        return Ok("**ROI:** no `Width` and `Height`".into());
    };
    let (full, _) = grab_for(camera, Duration::from_secs(2), 8, 0)?;
    let half = |(min, max, inc, _): &(i64, i64, i64, String)| (max / 2 / inc * inc).max(*min);
    let (w, h) = (half(&width), half(&height));
    let mut steps = vec![
        try_set(camera, "Width", &w.to_string()),
        try_set(camera, "Height", &h.to_string()),
    ];
    for offset in ["OffsetX", "OffsetY"] {
        if let Some((_, max, inc, _)) = int_range(camera, offset)? {
            steps.push(format!("{offset} takes 0 to {max}, step {inc}"));
            steps.push(try_set(camera, offset, &inc.to_string()));
        }
    }
    let (cut, _) = grab_for(camera, Duration::from_secs(2), 8, 0)?;
    for offset in ["OffsetX", "OffsetY"] {
        let _ = camera.set(offset, "0");
    }
    camera.set("Width", &width.3)?;
    camera.set("Height", &height.3)?;
    let shape = |s: &Summary| {
        s.shapes
            .iter()
            .map(|(w, h, _)| format!("{w} × {h}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    Ok(format!(
        "**ROI:** {}; frames of {} at {:.2} fps, against {} at {:.2} fps whole",
        steps.join("; "),
        shape(&cut),
        cut.fps,
        shape(&full),
        full.fps
    ))
}

/// Binning by 2 each way, and the frames it gives.
fn binning(camera: &dyn Camera) -> Result<String, SdkError> {
    let (Some(horizontal), Some(vertical)) = (
        int_range(camera, "BinningHorizontal")?,
        int_range(camera, "BinningVertical")?,
    ) else {
        return Ok("**Binning:** no `BinningHorizontal` and `BinningVertical`".into());
    };
    let widths = |c: &dyn Camera| {
        let get = |name| c.get(name).unwrap_or_default();
        format!(
            "Width {}, WidthMax {}, Height {}, HeightMax {}",
            get("Width"),
            get("WidthMax"),
            get("Height"),
            get("HeightMax")
        )
    };
    let before = widths(camera);
    let steps = [
        try_set(camera, "BinningHorizontal", "2"),
        try_set(camera, "BinningVertical", "2"),
    ];
    let after = widths(camera);
    let (binned, _) = grab_for(camera, Duration::from_secs(2), 8, 0)?;
    camera.set("BinningHorizontal", &horizontal.3)?;
    camera.set("BinningVertical", &vertical.3)?;
    let restored = widths(camera);
    let shape = binned
        .shapes
        .iter()
        .map(|(w, h, _)| format!("{w} × {h}"))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!(
        "**Binning** (horizontal {} to {}, vertical {} to {}): {}; {before} before, {after} after; \
         frames of {shape} at {:.2} fps; {restored} once put back",
        horizontal.0,
        horizontal.1,
        vertical.0,
        vertical.1,
        steps.join("; "),
        binned.fps
    ))
}

/// One frame in `format`, as an RGB image, kept after a few frames.
pub fn snap(camera: &dyn Camera, format: &str) -> Result<Option<(u32, u32, Vec<u8>)>, SdkError> {
    camera.set("PixelFormat", format)?;
    let (_, kept) = grab_for(camera, Duration::from_millis(1500), 4, 3)?;
    Ok(kept.and_then(|kept| measure::to_rgb(&kept, format)))
}

/// Writes `image` as a BMP to `path`.
pub fn write_bmp(path: &Path, (width, height, rgb): &(u32, u32, Vec<u8>)) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(path, measure::bmp(*width, *height, rgb))
}

/// A test image of our own: eight bars, black to white across, with a red, a green and a
/// blue square on them, so that its colours and its orientation both show.
pub fn our_image(width: u32, height: u32) -> (u32, u32, Vec<u8>) {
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
    (width, height, rgb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_read_as_the_tables_give_them() {
        assert_eq!(
            range(&Kind::Integer {
                min: 16,
                max: 1024,
                inc: 8
            }),
            "16 to 1024, step 8"
        );
        let float = Kind::Float {
            min: 10.0,
            max: 1e6,
            inc: None,
            unit: "us".into(),
        };
        assert_eq!(range(&float), "10 to 1000000 us, no step given");
        let feature = Feature {
            name: "Gain".into(),
            kind: Kind::Float {
                min: 0.0,
                max: 24.5,
                inc: Some(0.1),
                unit: "dB".into(),
            },
            readable: true,
            writable: true,
            value: Some("0".into()),
        };
        assert_eq!(
            row("Gain", &feature),
            "| `Gain` | float | RW | 0 | 0 to 24.5 dB, step 0.1 |"
        );
    }

    #[test]
    fn our_image_has_its_squares_where_it_says() {
        let (w, h, rgb) = our_image(64, 48);
        let at = |x: u32, y: u32| &rgb[((y * w + x) * 3) as usize..((y * w + x) * 3 + 3) as usize];
        assert_eq!(at(16, 12), [255, 0, 0]);
        assert_eq!(at(32, 12), [0, 255, 0]);
        assert_eq!(at(48, 12), [0, 0, 255]);
        assert_eq!(at(0, 40), [0, 0, 0]);
        assert_eq!(at(63, 40), [255, 255, 255]);
        assert_eq!(rgb.len(), (w * h * 3) as usize);
    }
}
