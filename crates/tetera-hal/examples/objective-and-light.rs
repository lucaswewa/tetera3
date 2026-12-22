//! The objective turret and the light, driven through their traits: the manual turret and
//! the manual light, as the instrument has them now, then the fakes, which turn and flash in
//! real time.
//!
//! Run it with `cargo run -p tetera-hal --example objective-and-light`.

use std::sync::Arc;
use std::time::Duration;
use tetera_core::{Cancel, Clock, Result, SystemClock};
use tetera_hal::fake::illumination::FakeIllumination;
use tetera_hal::fake::objective::FakeTurret;
use tetera_hal::illumination::{
    Illumination, IlluminationCapabilities, LightChannel, LightState, ManualIllumination,
};
use tetera_hal::objective::{ManualTurret, ObjectiveTurret, mitutoyo_plan_apo};
use tetera_hal::span::Span;

fn main() -> Result<()> {
    let turret = ManualTurret::new("the instrument's mount, by hand", mitutoyo_plan_apo())?;
    println!("{}:", turret.capabilities().model);
    for o in &turret.capabilities().positions {
        println!(
            "  {}: {}, NA {}, working distance {} mm, {} µm a pixel",
            o.name,
            o.model,
            o.numerical_aperture,
            o.working_distance_mm,
            o.pixel_size.um()
        );
    }
    turret.select("20x")?;
    println!(
        "The user fits the {}; a 40x is refused: \"{}\"",
        turret
            .reading()?
            .objective
            .map(|o| o.name)
            .unwrap_or_default(),
        turret.select("40x").unwrap_err()
    );

    let light = ManualIllumination::new(IlluminationCapabilities {
        model: "the instrument's lamp, set by hand".into(),
        channels: vec![LightChannel {
            name: "transmitted".into(),
            dimmable: true,
            colour_temperature_k: Some(Span {
                min: 2_700.0,
                max: 6_500.0,
            }),
            flash_ms: None,
        }],
    });
    light.set(
        "transmitted",
        LightState {
            on: true,
            level: 0.8,
            colour_temperature_k: Some(3_200.0),
        },
    )?;
    println!(
        "\nThe light, as the user says it is set: {}",
        serde_json::to_string(&light.state("transmitted")?).expect("JSON")
    );
    println!(
        "Set past full: refused, \"{}\"; a flash: refused, \"{}\"",
        light.set_level("transmitted", 1.5).unwrap_err(),
        light
            .flash("transmitted", 1.0, Duration::from_millis(10))
            .unwrap_err()
    );

    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let fake = FakeTurret::new(clock.clone());
    let start = clock.now();
    fake.select("50x")?;
    let reading = fake.wait(Duration::from_secs(5), &Cancel::new())?;
    println!(
        "\nThe fake turret turned to the {} in {:.2} s",
        reading.objective.map(|o| o.name).unwrap_or_default(),
        clock.now().saturating_since(start).as_secs_f64()
    );
    let fake = FakeIllumination::new(clock.clone());
    let events = fake.subscribe();
    fake.flash("transmitted", 1.0, Duration::from_millis(30))?;
    fake.wait(Duration::from_secs(5), &Cancel::new())?;
    println!("The fake light flashed for 30 ms. Its events:");
    for event in events.try_iter() {
        println!("  {}", serde_json::to_string(&event).expect("JSON"));
    }
    Ok(())
}
