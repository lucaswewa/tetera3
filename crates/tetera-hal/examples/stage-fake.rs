//! The fake stage driven through the `Stage` trait, in real time: its capabilities, a move
//! as fast as it goes, a move by, a jog stopped partway, a compensated move, a target
//! beyond its travel refused, a stall into alarm and homing out of it, a disconnection, and
//! its events.
//!
//! Run it with `cargo run -p tetera-hal --example stage-fake`.

use std::sync::Arc;
use std::time::Duration;
use tetera_core::{Cancel, Clock, Result, StagePos, SystemClock, Um};
use tetera_hal::fake::stage::{FakeStage, Pace, StageFault};
use tetera_hal::stage::{Axis, Backlash, Stage, Velocity};

fn at(pos: &StagePos) -> String {
    format!(
        "({:.0}, {:.0}, {:.0}) µm",
        pos.x.um(),
        pos.y.um(),
        pos.z.um()
    )
}

fn main() -> Result<()> {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let seconds = |since: Duration| (clock.now().as_duration() - since).as_secs_f64();
    let stage = FakeStage::new(clock.clone(), Pace::Timed);
    let events = stage.subscribe();
    let caps = stage.capabilities();
    let home = caps.home.unwrap_or_default();
    println!("{}, homing to {}:", caps.model, at(&home));
    for a in &caps.axes {
        println!(
            "  {:?}: {} to {} µm, up to {} µm/s",
            a.axis, a.travel.min, a.travel.max, a.max_speed
        );
    }
    let wait = Duration::from_secs(5);
    // Nothing here cancels a wait.
    let never = Cancel::new();

    let start = clock.now().as_duration();
    stage.move_to(StagePos::new(Um(2_000.0), Um(1_000.0), Um(300.0)), None)?;
    let during = stage.reading()?;
    let end = stage.wait(wait, &never)?;
    println!(
        "\nMoved to {} in {:.2} s, as fast as it goes; {:?} at {} as it set off",
        at(&end.position),
        seconds(start),
        during.state,
        at(&during.position)
    );
    let start = clock.now().as_duration();
    stage.move_by(StagePos::new(Um(-1_000.0), Um(0.0), Um(0.0)), Some(5_000.0))?;
    let end = stage.wait(wait, &never)?;
    println!(
        "Moved by -1 mm in x at 5 mm/s: at {} in {:.2} s",
        at(&end.position),
        seconds(start)
    );

    stage.jog(Velocity::along(Axis::X, 1_000.0))?;
    let _ = clock.wait_for(Duration::from_millis(250), &Cancel::new());
    stage.stop_jog()?;
    println!(
        "Jogged in x at 1 mm/s for a quarter of a second: at {}",
        at(&stage.wait(wait, &never)?.position)
    );

    stage.set_backlash(Backlash {
        z: Um(20.0),
        ..Backlash::NONE
    })?;
    stage.move_to(StagePos::new(Um(1_000.0), Um(1_000.0), Um(100.0)), None)?;
    let end = stage.wait(wait, &never)?;
    println!(
        "With 20 µm of backlash in z, down to {}: by way of 20 µm below, so it arrives from below",
        at(&end.position)
    );

    println!(
        "Sent beyond its travel: refused, \"{}\"",
        stage
            .move_to(StagePos::new(Um(200_000.0), Um(0.0), Um(0.0)), None)
            .unwrap_err()
    );
    stage.inject(StageFault::Stall);
    stage.move_to(home, None)?;
    let stalled = stage.wait(wait, &never).unwrap_err();
    let reading = stage.reading()?;
    println!(
        "Stalled on the way back: \"{stalled}\", {:?} at {}",
        reading.state,
        at(&reading.position)
    );
    stage.home()?;
    let homed = stage.wait(wait, &never)?;
    println!("Homed: {:?} at {}", homed.state, at(&homed.position));
    stage.inject(StageFault::Disconnect);
    println!(
        "Disconnected: a reading is \"{}\"",
        stage.reading().unwrap_err()
    );
    stage.inject(StageFault::Reconnect);
    println!("Back: {:?}, so homed again", stage.reading()?.state);
    stage.home()?;
    stage.wait(wait, &never)?;

    println!("\nIts events:");
    for event in events.try_iter() {
        println!("  {}", serde_json::to_string(&event).expect("JSON"));
    }
    Ok(())
}
