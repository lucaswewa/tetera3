//! The acquisition's frames keep every rule of a workflow's frame source (ADR-0014): on a
//! fake camera streaming on the system's clock, as the contract suite asks.

mod common;

use std::sync::Arc;
use std::time::Duration;
use tetera_acquire::Acquisition;
use tetera_core::{Clock, SystemClock};
use tetera_hal::camera::Camera;
use tetera_hal::fake::camera::FakeCamera;
use tetera_workflow_api::contract::{self, Source};

/// The frames of an acquisition on a fake camera at up to 1,000 a second, each exposed for
/// 2 ms.
fn acquired() -> Source {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let camera = Arc::new(FakeCamera::new(clock.clone(), 1_000.0));
    let mut config = camera.config();
    config.exposure = Duration::from_millis(2);
    camera.configure(&config).unwrap();
    let acquisition = Acquisition::start(Some(camera), common::engine(None), clock.clone());
    let acquisition = acquisition.unwrap();
    Source {
        frames: acquisition.frames().expect("a camera's frames"),
        clock,
        feed: Box::new(acquisition),
    }
}

#[test]
fn the_acquisitions_frames_keep_every_rule_of_a_frame_source() {
    contract::all(&acquired, contract::WAIT);
}
