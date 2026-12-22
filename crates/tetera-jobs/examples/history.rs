//! The job service and its history (P1.06): a scan holds the instrument lock and makes a
//! dataset, a jog runs beside it, a capture waits its turn, and a move is cancelled while it
//! waits. Then the service stops, opens again on the same folder, as after a restart, and reads
//! its history back.
//!
//! Run it with `cargo run -p tetera-jobs --example history`.

use std::sync::Arc;
use std::time::Duration;
use tetera_core::{Cancel, Clock, Result, SystemClock, UtcTime};
use tetera_job_api::{CancelReason, Job, JobQuery, JobResult, JobSpec, LockUse, Progress};

fn main() -> Result<()> {
    let folder = std::env::temp_dir().join(format!("tetera-jobs-example-{}", std::process::id()));
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let step = Duration::from_millis(50);
    let spec = |kind: &str, title: &str, lock| JobSpec::new(kind, title, "example", lock);
    let ids = {
        let jobs = tetera_jobs::open(&folder, clock.clone())?;
        println!("The jobs' history is in {}.\n", folder.display());
        let scan = jobs.submit(
            spec("smart_scan", "Scan of slide 3", LockUse::Exclusive),
            Box::new(move |ctx| {
                for site in 1..=4 {
                    ctx.sleep(step)?;
                    let at = Progress::new(format!("site {site} of 4"));
                    ctx.progress(at.with_items(site, Some(4)));
                }
                ctx.dataset(uuid::Uuid::now_v7());
                Ok(JobResult::summary("Scanned 4 sites"))
            }),
        )?;
        let jog = jobs.submit(
            spec("stage.jog", "Jog +x", LockUse::OptOut),
            Box::new(move |ctx| {
                ctx.sleep(step)?;
                Ok(JobResult::summary("Jogged beside the scan"))
            }),
        )?;
        let capture = jobs.submit(
            spec("capture", "One frame", LockUse::Exclusive),
            Box::new(move |ctx| {
                ctx.sleep(step)?;
                Ok(JobResult::summary("Captured once the scan let go"))
            }),
        )?;
        let mover = jobs.submit(
            spec(
                "stage.move_absolute",
                "Move to the origin",
                LockUse::Exclusive,
            ),
            Box::new(|_| Ok(JobResult::summary("never"))),
        )?;
        jobs.cancel(mover.id, CancelReason::requested("example"))?;
        let ids = [scan.id, jog.id, capture.id, mover.id];
        for id in ids {
            jobs.wait(id, Duration::from_secs(10), &Cancel::new())?;
        }
        ids
    };
    // Dropped: the service stopped. Opened again, it reads its history back.
    let jobs = tetera_jobs::open(&folder, clock)?;
    let first = jobs.get(ids[0])?.submitted;
    println!("After a restart, the history holds, newest first (ms from the first submitted):");
    for job in jobs.list(&JobQuery::all())? {
        println!("  {}", line(&job, first));
    }
    drop(jobs);
    let _ = std::fs::remove_dir_all(&folder);
    Ok(())
}

/// What `job` did, its times in milliseconds from `first`.
fn line(job: &Job, first: UtcTime) -> String {
    let ms = |t: Option<UtcTime>| {
        t.map_or("-".to_string(), |t| {
            format!("{:.0}", t.nanos_since(first) as f64 / 1e6)
        })
    };
    let said = match (&job.result, &job.error) {
        (_, Some(error)) => error.message.clone(),
        (Some(result), None) => {
            let made = result.datasets.len();
            format!(
                "{} ({made} dataset{})",
                result.summary,
                if made == 1 { "" } else { "s" }
            )
        }
        (None, None) => String::new(),
    };
    format!(
        "{:20} {:9} started {:>4}, ended {:>4}: {said}",
        job.spec.kind,
        job.state.name(),
        ms(job.started),
        ms(job.ended)
    )
}
