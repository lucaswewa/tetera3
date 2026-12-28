//! The server with `configs/grblhal-simulated.toml`'s devices jogs grblHAL's simulator
//! through the test kit (P2.07's "done when"), with `TETERA_GRBL_SIM=1`: its stage is
//! `grbl`'s, at the simulator's port, as the settings store has it under `device.grbl`, and
//! the stage's position follows a jog. It is the only test in its binary, so the only one on
//! a simulator while it runs.

mod common;

use common::sim::{self, Sim};
use std::path::Path;
use tetera_ext_api::serde_json::{Value, json};
use tetera_testkit::Server;
use tetera_testkit::wait::{self, NET};

/// Whether `position`, as the API gives it, is within a µm of `x`, 0 and 0.
fn at_x(position: &Value, x: f64) -> bool {
    let near = |axis: &str, to: f64| {
        position[axis]
            .as_f64()
            .is_some_and(|v| (v - to).abs() < 1.0)
    };
    near("x", x) && near("y", 0.0) && near("z", 0.0)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_jogs_the_simulator_on_its_configurations_devices() {
    if !sim::wanted("the server on the simulator") {
        return;
    }
    let sim = Sim::new("server", 1);
    let file = sim::root().join("configs").join("grblhal-simulated.toml");
    let text = std::fs::read_to_string(&file).expect("the configuration");
    let config: toml::Table = toml::from_str(&text).expect("it parses");
    let devices = config["devices"].as_table().expect("its devices");
    assert_eq!(devices["stage"].as_str(), Some(tetera_grbl::KIND));
    let camera = devices["camera"].as_str().expect("a camera");
    let settings = json!({
        "version": tetera_grbl::VERSION,
        "values": {"host": "127.0.0.1", "port": sim.port},
    });
    let server = Server::builder()
        .named("grbl-simulated")
        .stage(tetera_grbl::KIND)
        .camera(camera)
        .seed(move |root| {
            let path = Path::new("settings").join("device.grbl.json");
            root.write(path, settings.to_string())?;
            Ok(())
        })
        .start_async()
        .await
        .unwrap();
    let client = server.client();
    let status = client.thing("status").await.unwrap();
    let made = wait::until("the stage is made", NET, || async {
        let status: Value = status.read("status").await.ok()?;
        let devices = status["devices"].as_array()?.clone();
        let stage = devices.into_iter().find(|d| d["role"] == "stage")?;
        (stage["level"] == "healthy").then_some(stage)
    })
    .await
    .unwrap_or_else(|e| panic!("{e}: {}", server.said()));
    assert_eq!(made["kind"], tetera_grbl::KIND, "{made}");
    let stage = client.thing("stage").await.unwrap();
    let from: Value = stage.read("position").await.unwrap();
    assert!(at_x(&from, 0.0), "{from}");
    let _: Value = stage.run("jog", json!({"x": -1000.0})).await.unwrap();
    wait::until("the stage jogged", NET, || async {
        let position: Value = stage.read("position").await.ok()?;
        at_x(&position, -1000.0).then_some(())
    })
    .await
    .unwrap_or_else(|e| panic!("{e}: {}", server.said()));
    let state: Value = stage.read("state").await.unwrap();
    assert_eq!(state, "idle", "{state}");
}
