//! A device as its own type, through its trait (ADR-0008, rule 9). Each fake offers it, so a
//! test reaches the fake's faults through the trait object a host holds, as a simulation
//! reaches a simulator's controls. A device that doesn't offer it gives `None`.

use std::sync::Arc;
use tetera_core::{Clock, ErrorKind, ManualClock};
use tetera_hal::fake::{
    CameraFault, FakeCamera, FakeIllumination, FakeStage, FakeTurret, IlluminationFault, Pace,
    StageFault, TurretFault,
};
use tetera_hal::{
    Camera, Illumination, LightState, ManualIllumination, ManualTurret, ObjectiveTurret, Stage,
};

fn clock() -> Arc<dyn Clock> {
    Arc::new(ManualClock::default())
}

#[test]
fn each_fake_is_reached_as_its_own_type_through_its_trait() {
    let stage: Arc<dyn Stage> = Arc::new(FakeStage::new(clock(), Pace::Instant));
    let fake = (stage.as_any())
        .and_then(|any| any.downcast_ref::<FakeStage>())
        .expect("the fake stage, as its own type");
    fake.inject(StageFault::Disconnect);
    assert_eq!(
        stage.reading().unwrap_err().kind(),
        ErrorKind::Hardware,
        "its fault is the stage's the trait stands for"
    );
    assert!(
        (stage.as_any())
            .and_then(|any| any.downcast_ref::<FakeCamera>())
            .is_none(),
        "its own type, and no other"
    );

    let camera: Arc<dyn Camera> = Arc::new(FakeCamera::new(clock(), 30.0));
    let fake = (camera.as_any())
        .and_then(|any| any.downcast_ref::<FakeCamera>())
        .expect("the fake camera, as its own type");
    fake.inject(CameraFault::Disconnect);
    let e = camera.configure(&camera.config()).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Hardware);

    let light: Arc<dyn Illumination> = Arc::new(FakeIllumination::new(clock()));
    let fake = (light.as_any())
        .and_then(|any| any.downcast_ref::<FakeIllumination>())
        .expect("the fake light, as its own type");
    fake.inject(IlluminationFault::RefuseSetting);
    let channel = light.capabilities().channels[0].name.clone();
    let e = light.set(&channel, LightState::OFF).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Hardware);

    let turret: Arc<dyn ObjectiveTurret> = Arc::new(FakeTurret::new(clock()));
    let fake = (turret.as_any())
        .and_then(|any| any.downcast_ref::<FakeTurret>())
        .expect("the fake turret, as its own type");
    fake.inject(TurretFault::RefuseSetting);
    let objective = turret.capabilities().positions[0].name.clone();
    let e = turret.select(&objective).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Hardware);
}

#[test]
fn a_device_that_doesnt_offer_its_type_gives_none() {
    let light: Arc<dyn Illumination> = Arc::new(ManualIllumination::new(
        FakeIllumination::new(clock()).capabilities(),
    ));
    assert!(
        light.as_any().is_none(),
        "the manual light keeps the default"
    );
    let positions = FakeTurret::new(clock()).capabilities().positions;
    let turret: Arc<dyn ObjectiveTurret> =
        Arc::new(ManualTurret::new("Manual turret", positions).unwrap());
    assert!(
        turret.as_any().is_none(),
        "the manual turret keeps the default"
    );
}
