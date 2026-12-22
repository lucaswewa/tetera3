//! A frame's record, from the devices as they are: how a workflow turns the HAL's devices
//! and settings into `tetera-data-api`'s [`FrameRecord`] as it writes (P0.10).
//!
//! Each device is recorded by its role's name, as `camera` or `stage`, and each light by
//! its channel's. A device that can't be read fails the record, rather than leaving it
//! silent about where the frame was taken.

use crate::instrument::{Devices, Role};
use std::collections::BTreeMap;
use tetera_core::frame::Device;
use tetera_core::{Error, Frame, Id, Result, ResultExt};
use tetera_data_api::FrameRecord;
use tetera_data_api::Place;
use tetera_data_api::record::{DeviceRecord, LightRecord, ObjectiveRecord};
use tetera_hal::camera::Camera;
use tetera_hal::illumination::Illumination;
use tetera_hal::objective::{Objective, ObjectiveTurret};

/// The settings in a camera's configuration that its frames' metadata holds already.
const IN_THE_FRAME: [&str; 4] = ["exposure", "gain", "roi", "binning"];

/// What is recorded of `frame`, at `place`: the camera, the stage's position, the objective
/// in place and every light, as `devices` are now. A role with no device is left out.
pub fn of(devices: &Devices, frame: &Frame, place: Place) -> Result<FrameRecord> {
    let device = frame.meta().device;
    let camera = match devices.camera() {
        Ok(camera) => self::camera(&**camera, device)?,
        Err(_) => DeviceRecord {
            device,
            name: Role::Camera.name().to_owned(),
            ..DeviceRecord::default()
        },
    };
    let stage = match devices.stage() {
        Ok(stage) => Some(stage.reading().context("recording the stage")?.position),
        Err(_) => None,
    };
    let objective = match devices.objective() {
        Ok(turret) => self::objective(&**turret)?,
        Err(_) => None,
    };
    let illumination = match devices.illumination() {
        Ok(lights) => self::lights(&**lights)?,
        Err(_) => Vec::new(),
    };
    Ok(FrameRecord {
        camera,
        stage,
        objective,
        illumination,
        place,
        ..FrameRecord::default()
    })
}

/// The camera as it is: `device`, its model and serial number, and its configuration's
/// settings beyond those its frames' metadata holds, by their names as they serialise.
pub fn camera(camera: &dyn Camera, device: Option<Id<Device>>) -> Result<DeviceRecord> {
    let capabilities = camera.capabilities();
    let model = match capabilities.serial {
        Some(serial) => format!("{} ({serial})", capabilities.model),
        None => capabilities.model,
    };
    let config = serde_json::to_value(camera.config()).map_err(|e| {
        Error::internal(format!("the camera's configuration doesn't serialise: {e}"))
    })?;
    let settings: BTreeMap<String, serde_json::Value> = match config {
        serde_json::Value::Object(settings) => (settings.into_iter())
            .filter(|(name, _)| !IN_THE_FRAME.contains(&name.as_str()))
            .collect(),
        _ => BTreeMap::new(),
    };
    Ok(DeviceRecord {
        device,
        name: Role::Camera.name().to_owned(),
        model,
        settings,
    })
}

/// The objective in place, if one is: `None` while the turret turns, or if it is between
/// positions.
pub fn objective(turret: &dyn ObjectiveTurret) -> Result<Option<ObjectiveRecord>> {
    let reading = turret.reading().context("recording the objective")?;
    Ok(reading.objective.as_ref().map(objective_record))
}

/// `objective`, as a record has it.
pub fn objective_record(objective: &Objective) -> ObjectiveRecord {
    ObjectiveRecord {
        name: objective.name.clone(),
        magnification: objective.magnification,
        numerical_aperture: Some(objective.numerical_aperture),
        pixel_size: Some(objective.pixel_size),
    }
}

/// Every light of `lights`, as it is, by its channel's name: none of them flashed, which a
/// workflow that flashes one marks.
pub fn lights(lights: &dyn Illumination) -> Result<Vec<LightRecord>> {
    let channels = lights.capabilities().channels;
    let mut out = Vec::with_capacity(channels.len());
    for channel in channels {
        let state = (lights.state(&channel.name))
            .with_context(|| format!("recording the light {:?}", channel.name))?;
        out.push(LightRecord {
            device: None,
            name: channel.name,
            on: state.on,
            level: state.level,
            flash: false,
        });
    }
    Ok(out)
}
