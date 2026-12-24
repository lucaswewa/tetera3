//! What the crate registers: `capture` with its two card types, once the server has an
//! acquisition to give it.

mod common;

use common::{acquisition, installed};
use std::sync::Arc;
use tetera_ext_api::core::{Clock, ManualClock};
use tetera_ext_api::data::DatasetKind;
use tetera_ext_api::hal::fake::camera::FakeCamera;
use tetera_ext_api::ui::MemorySettings;
use tetera_ext_api::workflow::Category;
use tetera_wf_capture::cards::{BURST_CARD, CAPTURE_CARD};
use tetera_wf_capture::{CaptureSettings, EXTENSION, ID};

#[test]
fn register_with_registers_capture_and_its_card_types_and_no_node() {
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    let camera = Arc::new(FakeCamera::new(clock.clone(), 100.0));
    let registrar = installed(&acquisition(camera, clock));
    assert_eq!(registrar.workflows().ids(), [ID]);
    assert_eq!(registrar.workflows().get(ID).unwrap().by, EXTENSION);
    let mut cards = registrar.card_types().ids();
    cards.sort();
    assert_eq!(cards, [BURST_CARD, CAPTURE_CARD]);
    assert!(
        registrar.nodes().is_empty(),
        "the engine has taken the nodes by then"
    );
    assert!(registrar.devices().is_empty());
    assert!(registrar.panels().is_empty());

    // Each shows capture's own datasets of its kind.
    for (card, kind) in [
        (CAPTURE_CARD, DatasetKind::Capture),
        (BURST_CARD, DatasetKind::Burst),
    ] {
        let registered = registrar.card_types().get(card).unwrap();
        assert_eq!(registered.by, EXTENSION);
        assert_eq!(registered.item.workflow.as_deref(), Some(ID));
        assert_eq!(registered.item.kinds, [kind]);
    }
}

#[test]
fn capture_describes_its_settings_at_their_defaults_and_its_panel_binds_each() {
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::default());
    let camera = Arc::new(FakeCamera::new(clock.clone(), 100.0));
    let registrar = installed(&acquisition(camera, clock));
    let workflow = registrar.workflows().get(ID).unwrap().item.clone();
    let descriptor = workflow.descriptor();
    assert_eq!(
        (descriptor.id.as_str(), descriptor.name.as_str()),
        (ID, "Capture")
    );
    assert_eq!(descriptor.category, Category::Capture);
    assert!(!descriptor.blurb.is_empty());

    let owner = descriptor.owner().unwrap();
    let values = workflow
        .settings()
        .read(&MemorySettings::new(), &owner)
        .unwrap();
    let defaults = serde_json::to_value(CaptureSettings::default()).unwrap();
    assert_eq!(serde_json::Value::Object(values.clone()), defaults);
    workflow.check(&values).unwrap();

    let panel = serde_json::to_string(&descriptor.panel).unwrap();
    for name in [
        "frames",
        "name",
        "flash",
        "flash_channel",
        "flash_level",
        "run",
    ] {
        assert!(panel.contains(&format!("\"{name}\"")), "{name} in {panel}");
    }
}
