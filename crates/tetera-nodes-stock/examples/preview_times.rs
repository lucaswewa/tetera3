//! Times the default preview recipe live on the simulated camera's full frame, 1,600 × 1,200
//! sites of 12 bits: on the CUDA device, when this machine has one, then on the CPU. Each
//! node's median and 95th percentile, copies included, and the whole run's. It asserts
//! nothing: its times are for P1.14's notes.
//!
//! ```text
//! cargo run -p tetera-nodes-stock --release --example preview_times
//! ```

use std::collections::BTreeMap;
use std::sync::{Arc, mpsc};
use std::time::Duration;
use tetera_compute::Compute;
use tetera_ext_api::core::{Cancel, Clock, Result, SystemClock};
use tetera_ext_api::hal::camera::Camera;
use tetera_ext_api::hal::fake::stage::{FakeStage, Pace};
use tetera_ext_api::{Registrar, extension};
use tetera_node_api::{Value, Version};
use tetera_nodes_stock::preview::{self, INPUT};
use tetera_pipeline::{Engine, Live, Options, Report};
use tetera_sim_camera::{Rig, SimCameraSettings, VirtualCamera};

/// Runs before the timed ones, while kernels compile and buffers are made.
const WARM: usize = 10;

/// Timed runs.
const RUNS: usize = 200;

fn main() -> Result<()> {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let stage = Arc::new(FakeStage::new(clock.clone(), Pace::Instant));
    let settings = SimCameraSettings::default();
    let camera = VirtualCamera::new(clock.clone(), Rig::stage(stage), &settings)?;
    let frame = camera.snap(Duration::from_secs(10), &Cancel::new())?;
    let layout = *frame.layout();
    let frame = Value::from_frame(&frame)?;
    println!(
        "frame: {} × {}, {:?}",
        layout.width, layout.height, layout.format
    );

    let cache = std::env::temp_dir()
        .join("tetera-nodes-stock")
        .join("kernels");
    let compute = Arc::new(Compute::detect(&cache)?);
    println!("compute: {}", compute.why());
    let mut registrar = Registrar::new();
    let about = extension::About::new("tetera.nodes-stock", "Stock nodes", Version::new(0, 1, 0));
    registrar.install(&extension::from_fn(about, tetera_nodes_stock::register))?;
    let engine = Engine::new(registrar.nodes().clone(), compute.clone());
    let recipe = preview::default_recipe();

    let mut backends = vec![("CPU", Options::live(clock.clone()).on_cpu())];
    if let Some(cuda) = compute.cuda() {
        println!("GPU: {}", cuda.name());
        backends.insert(0, ("GPU", Options::live(clock.clone())));
    }
    for (name, options) in backends {
        let plan = engine.plan(&recipe, options).map_err(|problems| {
            tetera_ext_api::core::Error::invalid_argument(problems.to_string())
        })?;
        let placement: Vec<String> = (plan.placement().iter())
            .map(|(id, on)| format!("{id} {on:?}"))
            .collect();
        let (send, delivered) = mpsc::channel();
        let live = Live::start(plan, INPUT, move |delivery| {
            let _ = send.send(delivery);
        })?;
        let mut reports = Vec::with_capacity(RUNS);
        for n in 0..WARM + RUNS {
            live.offer(frame.clone())?;
            let delivery = (delivered.recv())
                .map_err(|_| tetera_ext_api::core::Error::internal("the live run ended"))?;
            let run = delivery.result?;
            if n >= WARM {
                reports.push(run.report);
            }
        }
        let (_, stats) = live.stop()?;
        println!();
        println!(
            "{name}: {} runs timed of {} ({} failed), {}",
            reports.len(),
            stats.ran,
            stats.failed,
            placement.join(", ")
        );
        print(&reports);
    }
    Ok(())
}

/// The median and the 95th percentile of `times`, in milliseconds.
fn spread(mut times: Vec<Duration>) -> (f64, f64) {
    times.sort();
    let at = |q: f64| times[((times.len() - 1) as f64 * q).round() as usize].as_secs_f64() * 1e3;
    (at(0.5), at(0.95))
}

/// Each node's times, and the run's, as a table in Markdown.
fn print(reports: &[Report]) {
    let mut by_node: BTreeMap<usize, (String, String, Vec<Duration>, Vec<Duration>)> =
        BTreeMap::new();
    for report in reports {
        for (i, node) in report.ran.iter().enumerate() {
            let entry = by_node.entry(i).or_insert_with(|| {
                (
                    node.id.clone(),
                    format!("{:?}", node.on),
                    Vec::new(),
                    Vec::new(),
                )
            });
            entry.2.push(node.copying);
            entry.3.push(node.running);
        }
    }
    println!("| Node | On | Copying, median | Running, median | Running, 95th |");
    println!("|---|---|---:|---:|---:|");
    for (id, on, copying, running) in by_node.into_values() {
        let (copy, _) = spread(copying);
        let (median, p95) = spread(running);
        println!("| `{id}` | {on} | {copy:.2} ms | {median:.2} ms | {p95:.2} ms |");
    }
    let (outputs, _) = spread(reports.iter().map(|r| r.outputs).collect());
    let (median, p95) = spread(reports.iter().map(|r| r.total).collect());
    println!("| outputs to the host | | | {outputs:.2} ms | |");
    println!("| **the run** | | | **{median:.2} ms** | {p95:.2} ms |");
    println!(
        "\n{:.0} frames a second at the median",
        1e3 / median.max(f64::MIN_POSITIVE)
    );
}
