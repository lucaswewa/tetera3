//! The device Things (plan §4.7, ADR-0021): `stage`, `camera`, `illumination` and
//! `objective`, each over the device the host has in its role, whatever device fills it,
//! through the HAL's traits.
//!
//! - **[`stage`](mod@stage):** its position, observed, and whether it moves; its axes, step,
//!   backlash and inversions; its moves, which take the instrument lock, and its jogs and
//!   halts, which don't; and `arrived`, once it is still.
//! - **[`camera`](mod@camera):** its exposure, gain and mode, and `manual_camera_settings`,
//!   the panel of those, its vendor features and its provider's settings.
//! - **[`illumination`](mod@illumination):** `led_on`, `set_led` and `flash`.
//! - **[`objective`](mod@objective):** its objectives, the one in place, and `select`.
//! - **[`frame`]:** the frame the stage counts in, shared by the `stage` Thing and the
//!   workflows: the server frames the stage it gives the instrument with it.
//!
//! Each serves its provider's panel as `settings_ui` (ADR-0021), with what isn't served
//! marked broken, and its provider's settings as properties, as the camera does its vendor
//! features ([`extra`]); a device's own settings are read when the server starts
//! (ADR-0015).

mod camera;
mod device;
mod extra;
pub mod frame;
mod illumination;
mod objective;
mod stage;

use extra::{Claimed, Made};
use teta_wot::prelude::FromConfig;
use tetera_api_core::{Host, ThingSet, names};
use tetera_core::Result;

/// The Things this crate serves for `host`: one for each device the host has, named for its
/// role, as [`names`] gives them. A device whose Thing can't be made is left out, and the
/// log says why.
pub fn things(host: &Host) -> ThingSet {
    let devices = host.devices();
    let mut set = ThingSet::new();
    if let Ok(stage) = devices.stage() {
        let made = stage::StageThing::new(host, stage.clone());
        set = with(set, names::STAGE, made);
    }
    if let Ok(camera) = devices.camera() {
        let made = Ok(camera::CameraThing::new(host, camera.clone()));
        set = with(set, names::CAMERA, made);
    }
    if let Ok(light) = devices.illumination() {
        let made = illumination::IlluminationThing::new(host, light.clone());
        set = with(set, names::ILLUMINATION, made);
    }
    if let Ok(turret) = devices.objective() {
        let made = Ok(objective::ObjectiveThing::new(host, turret.clone()));
        set = with(set, names::OBJECTIVE, made);
    }
    set
}

/// `set`, with `made` as the Thing named `name` if it was made.
fn with<T: FromConfig<Config = Claimed<T>>>(
    set: ThingSet,
    name: &str,
    made: Result<Made<T>>,
) -> ThingSet {
    match made {
        Ok(made) => made.add_to(set, name),
        Err(e) => {
            tracing::error!("the {name} Thing isn't served: {e}");
            set
        }
    }
}
