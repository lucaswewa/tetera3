//! A frame exposed after the camera took its settings (ADR-0043, 7), and the setup a record
//! measured now is measured with. Both workflows take their frames so.

use std::time::Duration;
use tetera_calibration::Setup;
use tetera_ext_api::core::{ErrorKind, Frame, Result};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::workflow::Context;

/// How long a wait for a frame allows beyond two of the camera's frame times and its
/// exposure: a net, for a loaded machine.
pub const SLACK: Duration = Duration::from_secs(10);

/// A raw frame exposed from now on, with the camera's settings as they are now: the
/// preview's first exposed from now, while the camera streams, as a frame in flight may
/// have been taken with the settings before (ADR-0038); a snap, while it doesn't.
pub(crate) fn frame(ctx: &Context, camera: &dyn Camera) -> Result<Frame> {
    let patience = patience(camera)?;
    let since = ctx.now();
    if !camera.is_streaming() {
        match ctx.snap(patience) {
            // The preview started meanwhile: its frames, then.
            Err(e) if e.kind() == ErrorKind::Busy && camera.is_streaming() => {}
            taken => return taken,
        }
    }
    ctx.latest_frame(since, patience)
}

/// How long a frame of `camera`, as it is set, may take: two frame times and its exposure,
/// and [`SLACK`].
fn patience(camera: &dyn Camera) -> Result<Duration> {
    let config = camera.config();
    let frame_time = camera.capabilities().frame_time(&config)?;
    Ok((frame_time.saturating_mul(2))
        .saturating_add(config.exposure)
        .saturating_add(SLACK))
}

/// The objective in place, by its name: none if the instrument has no turret, or if it is
/// turning or hasn't been told.
pub(crate) fn objective(ctx: &Context) -> Result<Option<String>> {
    match ctx.objective() {
        Ok(turret) => Ok(turret.reading()?.objective.map(|o| o.name)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// What a record measured now with `camera` is measured with: the camera as it is set, and
/// the objective in place.
pub(crate) fn setup(ctx: &Context, camera: &dyn Camera) -> Result<Setup> {
    Setup::of(camera, objective(ctx)?.as_deref())
}

/// `value` as a message says it: to four significant figures, no more, its trailing zeros
/// trimmed, so that an exposure of 20.000000000000004 ms is said as 20 ms.
pub(crate) fn shown(value: f64) -> String {
    if value == 0.0 || !value.is_finite() {
        return format!("{value}");
    }
    let magnitude = value.abs().log10().floor() as i32;
    let decimals = (3 - magnitude).clamp(0, 9) as usize;
    let said = format!("{value:.decimals$}");
    if said.contains('.') {
        said.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        said
    }
}

#[cfg(test)]
mod tests {
    use super::shown;

    #[test]
    fn a_number_is_said_to_four_figures_its_trailing_zeros_trimmed() {
        let said = [
            20.000000000000004,
            12.345678,
            0.012_345_6,
            16.0,
            2.300_000_000_000_000_3,
        ];
        let said = said.map(shown);
        assert_eq!(said, ["20", "12.35", "0.01235", "16", "2.3"]);
        assert_eq!(
            [1_234.6, 10_000.0, 0.0, -0.5].map(shown),
            ["1235", "10000", "0", "-0.5"]
        );
    }
}
