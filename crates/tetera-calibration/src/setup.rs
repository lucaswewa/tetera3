//! What a record was measured with.

use serde::{Deserialize, Serialize};
use tetera_core::frame::{Binning, PixelFormat};
use tetera_core::{Rect, Result};
use tetera_hal::Camera;

/// What a calibration was measured with: the camera, as it was set, and the objective in
/// place. A record measured with one setup is stale with another: [`Setup::is_stale`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setup {
    /// The camera's maker and model, as its capabilities give them.
    pub camera: String,
    /// Its serial number, where it gives one.
    pub serial: Option<String>,
    /// Its mode, by its number.
    pub mode: u32,
    /// Its pixel format.
    pub format: PixelFormat,
    /// Its binning on top of the mode.
    pub binning: Binning,
    /// The region it read, in the mode's pixels before binning: the whole mode when `None`.
    pub roi: Option<Rect>,
    /// Its frames' width, in pixels, as they came.
    pub width: u32,
    /// Its frames' height, in pixels, as they came.
    pub height: u32,
    /// The objective in place, by its name, where the instrument says which.
    pub objective: Option<String>,
}

impl Setup {
    /// `camera` as it is set now, with `objective` in place: what a calibration run now is
    /// measured with. The camera's settings refused by its own capabilities are the error.
    pub fn of(camera: &dyn Camera, objective: Option<&str>) -> Result<Setup> {
        let capabilities = camera.capabilities();
        let config = camera.config();
        let layout = capabilities.layout(&config)?;
        Ok(Setup {
            camera: capabilities.model,
            serial: capabilities.serial,
            mode: config.mode,
            format: config.format,
            binning: config.binning,
            roi: config.roi,
            width: layout.width,
            height: layout.height,
            objective: objective.map(str::to_owned),
        })
    }

    /// Whether a record measured with this setup is stale with the instrument set up as
    /// `now`: unless they are the same in every part. A record that can follow a change, as
    /// the mapping scales to the binning and region now (P3.02), says so in its own module.
    pub fn is_stale(&self, now: &Setup) -> bool {
        self != now
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;
    use tetera_core::ManualClock;
    use tetera_hal::fake::FakeCamera;

    fn camera() -> FakeCamera {
        FakeCamera::new(Arc::new(ManualClock::default()), 30.0)
    }

    #[test]
    fn a_setup_is_the_camera_as_it_is_set_and_the_objective() {
        let camera = camera();
        let setup = Setup::of(&camera, Some("10x")).unwrap();
        let capabilities = camera.capabilities();
        let config = camera.config();
        let layout = capabilities.layout(&config).unwrap();
        assert_eq!(setup.camera, capabilities.model);
        assert_eq!(setup.serial, capabilities.serial);
        assert_eq!((setup.mode, setup.format), (config.mode, config.format));
        assert_eq!((setup.binning, setup.roi), (config.binning, config.roi));
        assert_eq!((setup.width, setup.height), (layout.width, layout.height));
        assert_eq!(setup.objective.as_deref(), Some("10x"));
    }

    #[test]
    fn a_setup_differing_in_any_part_is_stale() {
        let setup = Setup::of(&camera(), None).unwrap();
        assert!(!setup.is_stale(&setup.clone()));
        let changes: [fn(&mut Setup); 5] = [
            |s| s.serial = Some("other".into()),
            |s| s.mode += 1,
            |s| s.binning = Binning::new(2, 2).unwrap(),
            |s| s.width /= 2,
            |s| s.objective = Some("20x".into()),
        ];
        for change in changes {
            let mut now = setup.clone();
            change(&mut now);
            assert!(setup.is_stale(&now), "{now:?}");
        }
    }

    #[test]
    fn a_setup_reads_back_from_its_json() {
        let setup = Setup::of(&camera(), Some("4x")).unwrap();
        let value = serde_json::to_value(&setup).unwrap();
        assert_eq!(value["objective"], json!("4x"));
        assert_eq!(serde_json::from_value::<Setup>(value).unwrap(), setup);
    }
}
