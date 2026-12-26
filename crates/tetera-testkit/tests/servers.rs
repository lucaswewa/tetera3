//! The kit's servers: the workspace's own, side by side, each ready before it is used; and a
//! stand-in's, the kit's `tetera-testkit-fake-server`, for each way a start can fail.
//!
//! The workspace's server must have been built: `cargo test --workspace` builds it, as the
//! gates run it.

use serde_json::{Value, json};
use std::time::Duration;
use tetera_core::ErrorKind;
use tetera_testkit::wait::{self, NET};
use tetera_testkit::{Builder, Server, is_on};

/// The stand-in for the server, which the kit's own build makes.
const FAKE: &str = env!("CARGO_BIN_EXE_tetera-testkit-fake-server");

/// A server of the stand-in.
fn fake() -> Builder {
    Server::builder().named("fake").binary(FAKE)
}

/// Whether the test asks for the GPU, so that the kit lets the server take it.
fn cuda() -> bool {
    is_on(std::env::var("TETERA_CUDA").ok().as_deref())
}

/// Whether `position` is at `x` along x, within half a µm.
fn at_x(position: &Value, x: f64) -> bool {
    (position["x"].as_f64()).is_some_and(|at| (at - x).abs() < 0.5)
}

#[tokio::test(flavor = "multi_thread")]
async fn two_servers_run_side_by_side_each_ready_before_it_is_used() {
    let (a, b) = tokio::join!(
        Server::builder().named("a").simulated().start_async(),
        Server::builder().named("b").simulated().start_async(),
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_ne!(a.port(), b.port());
    assert_ne!(a.data_root(), b.data_root());
    // Ready: the first call made of each is answered.
    let stage_a = a.client().thing("stage").await.unwrap();
    let stage_b = b.client().thing("stage").await.unwrap();
    let mut seen_a = stage_a.observe::<Value>("position").await.unwrap();
    stage_a
        .run::<Value>("move_absolute", json!({"x": 50.0}))
        .await
        .unwrap();
    let arrived = wait::within("A's stage at x = 50", NET, seen_a.until(|p| at_x(p, 50.0))).await;
    assert!(at_x(&arrived.unwrap().unwrap(), 50.0));
    let at_b: Value = stage_b.read("position").await.unwrap();
    assert!(at_x(&at_b, 0.0), "B's stage didn't move: {at_b}");
    // Each logs to its own data root.
    for server in [&a, &b] {
        let root = server.data_root();
        assert!(root.path().starts_with(server.folder()));
        let serving = || async move { root.log().contains("serving").then_some(()) };
        wait::until("its log saying it serves", NET, serving)
            .await
            .unwrap();
    }
}

#[test]
fn a_server_takes_the_cpu_unless_cuda_is_asked_for() {
    let server = Server::builder().start().unwrap();
    if cuda() {
        // The server chooses for itself, as TETERA_CUDA asks.
        return;
    }
    let chose = server.wait_said("the compute backend", NET).unwrap();
    assert!(chose.contains("TETERA_FORCE_CPU asks"), "{chose}");
}

#[tokio::test]
async fn a_server_leaves_the_host_unread_and_makes_every_power_action_a_dry_run() {
    let server = Server::builder().start_async().await.unwrap();
    let client = server.client();
    let status = client.thing("status").await.unwrap();
    let said: Value = status.read("status").await.unwrap();
    assert!(said.get("host").is_none(), "no reading of the host: {said}");
    let unread = said["host_unread"].as_str().unwrap_or_default();
    assert!(unread.contains("TETERA_HOST_HEALTH"), "it says why: {said}");
    // And its log says so as it starts, so that it is never quietly healthy.
    let logged = server
        .wait_said("the status doesn't read the host", NET)
        .unwrap();
    assert!(
        logged.contains("TETERA_HOST_HEALTH"),
        "the log says why: {logged}"
    );
    let power = client.thing("power").await.unwrap();
    let actions: Value = power.read("actions").await.unwrap();
    assert_eq!(actions["dry_run"], true, "{actions}");
}

#[test]
fn a_configuration_the_server_refuses_ends_the_start_with_what_it_said() {
    let refused = Server::builder()
        .named("refused")
        .stage("No Such Kind")
        .start()
        .unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::InvalidArgument, "{refused}");
    assert!(
        refused.message().contains("isn't a device's kind"),
        "{refused}"
    );
}

#[test]
fn a_restart_keeps_the_data_root_and_the_server_answers_again() {
    let mut server = Server::simulated().unwrap();
    let root = server.data_root().clone();
    root.write(r"datasets\kept.txt", "kept").unwrap();
    assert!(server.is_running());
    assert!(server.kill().is_some());
    assert!(!server.is_running());
    assert_eq!(server.kill(), None, "killed once");
    server.restart().unwrap();
    assert!(server.is_running());
    assert_eq!(server.data_root(), &root);
    assert!(root.datasets().join("kept.txt").is_file());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let stage = runtime.block_on(server.client().thing("stage")).unwrap();
    let position: Value = runtime.block_on(stage.read("position")).unwrap();
    assert!(position["x"].is_number(), "{position}");
}

#[test]
fn the_server_makes_its_folders_where_the_kit_says_and_goes_with_them() {
    let server = Server::builder().start().unwrap();
    let root = server.data_root();
    for folder in [root.logs(), root.jobs(), root.datasets()] {
        assert!(folder.is_dir(), "{} isn't there", folder.display());
    }
    assert!(root.log_file().is_file());
    assert!(server.config_file().is_file());
    let folder = server.folder().to_path_buf();
    drop(server);
    assert!(!folder.exists(), "its folder went with it");
}

#[test]
fn the_kit_gives_the_server_its_command_line_and_environment() {
    let mut server = fake().start().unwrap();
    let config = format!("fake: config={}", server.config_file().display());
    server.wait_said(&config, NET).unwrap();
    let written = std::fs::read_to_string(server.config_file()).unwrap();
    assert!(
        written.contains("\n[power]\ndry_run = true\n"),
        "every power action a dry run: {written}"
    );
    let cpu = server.wait_said("fake: TETERA_FORCE_CPU=", NET).unwrap();
    assert_eq!(
        cpu,
        if cuda() {
            "fake: TETERA_FORCE_CPU="
        } else {
            "fake: TETERA_FORCE_CPU=1"
        }
    );
    assert_eq!(
        server.wait_said("fake: TETERA_HOST_HEALTH=", NET).unwrap(),
        "fake: TETERA_HOST_HEALTH=0",
        "the host unread, in every run"
    );
    assert_eq!(
        server.wait_said("fake: RUST_LOG=", NET).unwrap(),
        "fake: RUST_LOG="
    );
    server
        .wait_said("GET /api/v1/things/ HTTP/1.1 answered 200 OK", NET)
        .unwrap();
    assert!(server.pid().is_some() && server.is_running());
    server.keep();
    let folder = server.folder().to_path_buf();
    drop(server);
    assert!(folder.is_dir(), "kept");
    std::fs::remove_dir_all(&folder).unwrap();

    // What the test sets is over what the kit does.
    let server = fake()
        .env("TETERA_FORCE_CPU", "0")
        .env("TETERA_HOST_HEALTH", "1")
        .env("RUST_LOG", "debug")
        .start()
        .unwrap();
    assert_eq!(
        server.wait_said("fake: TETERA_FORCE_CPU=", NET).unwrap(),
        "fake: TETERA_FORCE_CPU=0"
    );
    assert_eq!(
        server.wait_said("fake: TETERA_HOST_HEALTH=", NET).unwrap(),
        "fake: TETERA_HOST_HEALTH=1"
    );
    assert_eq!(
        server.wait_said("fake: RUST_LOG=", NET).unwrap(),
        "fake: RUST_LOG=debug"
    );
}

#[test]
fn a_server_is_ready_once_it_answers_not_once_it_listens() {
    let server = fake().arg("--refuse").arg("2").start().unwrap();
    server.wait_said("answered 200 OK", NET).unwrap();
    let said = server.said();
    assert_eq!(said.matches("answered 503").count(), 2, "{said}");
}

#[test]
fn a_server_that_stops_before_it_answers_says_why() {
    let refused = fake().arg("--exit").arg("2").start().unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::InvalidArgument, "{refused}");
    assert!(refused.message().contains("fake: exiting 2"), "{refused}");
    let failed = fake().arg("--exit").arg("3").start().unwrap_err();
    assert_eq!(failed.kind(), ErrorKind::Internal, "{failed}");
    assert!(failed.message().contains("exit code: 3"), "{failed}");
}

#[test]
fn a_server_that_never_says_where_it_listens_is_killed_at_the_net() {
    let net = Duration::from_millis(300);
    let late = fake().arg("--silent").net(net).start().unwrap_err();
    assert_eq!(late.kind(), ErrorKind::Timeout, "{late}");
    assert!(
        late.message().contains("didn't say where it listens"),
        "{late}"
    );
}

#[test]
fn a_missing_binary_says_where_it_was_looked_for() {
    let missing = Server::builder()
        .binary(r"Z:\nowhere\tetera-server.exe")
        .start()
        .unwrap_err();
    assert_eq!(missing.kind(), ErrorKind::NotFound, "{missing}");
    assert!(missing.message().contains(r"Z:\nowhere"), "{missing}");
}

#[test]
fn seeds_fill_the_data_root_before_the_server_starts() {
    let fixture =
        std::env::temp_dir().join(format!("tetera-testkit-fixture-{}", std::process::id()));
    std::fs::create_dir_all(fixture.join("settings")).unwrap();
    std::fs::write(fixture.join(r"settings\a.json"), "{}").unwrap();
    let server = fake()
        .seed(|root| {
            assert!(root.path().is_dir(), "made before the seeds");
            root.write(r"datasets\seeded.txt", "seeded")?;
            Ok(())
        })
        .seed_from(&fixture)
        .start()
        .unwrap();
    std::fs::remove_dir_all(&fixture).unwrap();
    let root = server.data_root();
    let seeded = std::fs::read_to_string(root.datasets().join("seeded.txt")).unwrap();
    assert_eq!(seeded, "seeded");
    assert!(root.settings().join("a.json").is_file());
    // A seed that fails fails the start, and nothing runs.
    let failed = fake()
        .seed(|_| Err("no such fixture".into()))
        .start()
        .unwrap_err();
    assert!(failed.message().contains("no such fixture"), "{failed}");
}
