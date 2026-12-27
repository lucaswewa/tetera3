//! Jobs and the instrument lock, on the fake service and the system's clock: a scan holds the
//! lock; a jog, which opts out, runs beside it; a move waits for the lock and is cancelled
//! while it waits; a second scan waits its turn. Every event is printed as it comes, with the
//! lock's holder.
//!
//! Run it with `cargo run -p tetera-job-api --example jobs`.

use std::sync::Arc;
use std::time::Duration;
use tetera_core::{Cancel, Clock, Result, SystemClock};
use tetera_job_api::{
    CancelReason, FakeJobService, JobEvent, JobQuery, JobResult, JobService, JobSpec, LockStatus,
    LockUse, Progress, Work, WorkId,
};

fn scan(sites: u64, step: Duration) -> Work {
    Box::new(move |ctx| {
        for site in 1..=sites {
            ctx.sleep(step)?;
            let progress = Progress::new(format!("site {site} of {sites}"))
                .in_phase("scanning")
                .with_items(site, Some(sites));
            ctx.progress(progress);
        }
        Ok(JobResult::summary(format!("Scanned {sites} sites")))
    })
}

/// Who holds the lock, and who waits, by their titles.
fn show(status: &LockStatus) -> String {
    let holder = status.holder.as_ref().map(|h| h.claim.title.as_str());
    let waiting: Vec<&str> = status.waiting.iter().map(|c| c.title.as_str()).collect();
    format!(
        "held by {}; waiting: {}",
        holder.unwrap_or("nobody"),
        if waiting.is_empty() {
            "nobody".to_string()
        } else {
            waiting.join(", ")
        }
    )
}

fn main() -> Result<()> {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let jobs = FakeJobService::new(clock.clone());
    let events = jobs.subscribe();
    let lock = jobs.lock();
    let step = Duration::from_millis(100);
    // Waits until `lock`'s status says so: each job's thread races for the lock.
    let until = |says: &dyn Fn(&LockStatus) -> bool| {
        while !says(&lock.status()) {
            let _ = clock.wait_for(Duration::from_millis(1), &Cancel::new());
        }
    };

    let first = jobs.submit(
        JobSpec::new("smart_scan", "Scan of slide 1", "app", LockUse::Exclusive),
        scan(4, step),
    )?;
    until(&|s| s.is_held_by(WorkId::Job { id: first.id }));
    let jog = jobs.submit(
        JobSpec::new("stage.jog", "Jog in x", "app", LockUse::OptOut),
        Box::new(move |ctx| {
            ctx.sleep(step)?;
            Ok(JobResult::summary("Jogged 100 µm"))
        }),
    )?;
    let moving = jobs.submit(
        JobSpec::new(
            "stage.move_absolute",
            "Move to the slide's corner",
            "app",
            LockUse::Exclusive,
        ),
        Box::new(|_| Ok(JobResult::summary("Moved"))),
    )?;
    until(&|s| s.is_waiting(WorkId::Job { id: moving.id }));
    let second = jobs.submit(
        JobSpec::new("smart_scan", "Scan of slide 2", "app", LockUse::Exclusive),
        scan(2, step),
    )?;
    until(&|s| s.waiting.len() == 2);
    println!("The lock: {}\n", show(&lock.status()));
    // The move waits behind the first scan: cancel it while it waits.
    jobs.cancel(moving.id, CancelReason::requested("the example"))?;

    for id in [first.id, jog.id, moving.id, second.id] {
        jobs.wait(id, Duration::from_secs(30), &Cancel::new())?;
    }
    for event in events.try_iter() {
        let title = |id| jobs.get(id).map(|j| j.spec.title).unwrap_or_default();
        let line = match &event {
            JobEvent::Queued { job } => format!("queued     {}", job.spec.title),
            JobEvent::Started { id, .. } => format!("started    {}", title(*id)),
            JobEvent::Progress { id, progress } => {
                format!("progress   {}: {}", title(*id), progress.message)
            }
            JobEvent::Output { id, output } => format!("output     {}: {output:?}", title(*id)),
            JobEvent::Cancelling { id, reason, .. } => {
                format!("cancelling {}: {reason}", title(*id))
            }
            JobEvent::Ended { job } => {
                let why = job.error.as_ref().map(|e| e.message.clone());
                let what = job.result.as_ref().map(|r| r.summary.clone());
                let said = why.or(what).unwrap_or_default();
                format!(
                    "ended      {}: {}, {said}",
                    job.spec.title,
                    job.state.name()
                )
            }
            other => format!("event      {other:?}"),
        };
        println!("{line}");
    }
    println!("\nThe history, newest first:");
    for job in jobs.list(&JobQuery::all())? {
        println!(
            "  {:<28} {:<10} {:?}",
            job.spec.title,
            job.state.name(),
            job.spec.lock
        );
    }
    println!("\nThe lock: {}", show(&lock.status()));
    Ok(())
}
