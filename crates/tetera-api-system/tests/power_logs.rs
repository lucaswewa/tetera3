//! The power actions' log, in a process of its own, as its subscriber is the process's: each
//! request, confirmation refused, dry run, command run and failure, at its level, with the
//! fields that find it. Every command goes to a fake of Windows' programs: nothing here powers
//! anything off. After Tetera's `power_logs.rs`.

use std::sync::Arc;
use tetera_api_system::ring::{LogLevel, LogRecord};
use tetera_api_system::{
    Ask, FakePrograms, Logs, Power, PowerAction, PowerSettings, Printed, Programs,
};
use tetera_core::{ManualClock, UtcTime};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// The records whose message starts with `text`.
fn said<'a>(records: &'a [LogRecord], text: &str) -> Vec<&'a LogRecord> {
    (records.iter())
        .filter(|r| r.message.starts_with(text))
        .collect()
}

#[test]
fn each_request_dry_run_command_and_failure_is_logged_at_its_level() {
    let logs = Logs::new(None);
    tracing_subscriber::registry().with(logs.layer()).init();
    let fake = Arc::new(FakePrograms::new());
    fake.service(Some(std::process::id()));
    fake.answer(
        "shutdown.exe /s",
        Printed::failed(1190, "A system shutdown has already been scheduled.(1190)"),
    );
    let clock = ManualClock::new(UtcTime::from_unix_nanos(1_000_000_000_000));
    let programs = Programs::new(fake.clone());
    let power = Power::new(&PowerSettings::default(), programs, Arc::new(clock));

    // Four dry runs: each action, and a reboot again.
    let dry = [
        PowerAction::RestartService,
        PowerAction::Reboot,
        PowerAction::Shutdown,
        PowerAction::Reboot,
    ];
    for action in dry {
        let request = power.request(&Ask::new(action).dry_run(), &[]).unwrap();
        power.confirm(&request.token, &[]).unwrap();
    }
    // Two run: a reboot, which ends well, and a shutdown, which fails.
    let reboot = power.request(&Ask::new(PowerAction::Reboot), &[]).unwrap();
    power.confirm(&reboot.token, &[]).unwrap();
    let shutdown = (power.request(&Ask::new(PowerAction::Shutdown), &[])).unwrap();
    let failed = power.confirm(&shutdown.token, &[]).unwrap_err();
    assert!(failed.message().contains("exit code 1190"), "{failed}");
    // A token given back twice.
    power.confirm(&reboot.token, &[]).unwrap_err();

    let records: Vec<LogRecord> = (logs.ring().snapshot().into_iter())
        .map(|entry| entry.record)
        .filter(|record| record.message.starts_with("power: "))
        .collect();
    let requested: Vec<&LogRecord> = (records.iter())
        .filter(|r| r.message.ends_with(" requested; confirm within 30 s"))
        .collect();
    assert_eq!(requested.len(), 6, "{records:#?}");
    assert!(requested.iter().all(|r| r.level == LogLevel::Info));
    let dry_runs: Vec<&str> = (requested.iter())
        .map(|r| r.fields["dry_run"].as_str())
        .collect();
    assert_eq!(dry_runs, ["true", "true", "true", "true", "false", "false"]);
    assert_eq!(requested[0].fields["action"], "restart_service");

    let nothing_run = said(&records, "power: a dry run, so nothing was run");
    assert_eq!(nothing_run.len(), 4, "one for each command: {records:#?}");
    assert!(nothing_run.iter().all(|r| r.level == LogLevel::Info));
    assert_eq!(nothing_run[1].fields["action"], "reboot");
    assert!(
        nothing_run[1].fields["command"]
            .ends_with(r#"\shutdown.exe /r /t 5 /d p:0:0 /c "Tetera: the PC restarts""#),
        "{:?}",
        nothing_run[1]
    );

    let running = said(&records, "power: running");
    assert_eq!(running.len(), 2, "{records:#?}");
    assert!(running.iter().all(|r| r.level == LogLevel::Warn));
    assert!(running[1].fields["command"].contains("shutdown.exe /s"));

    let failures = said(&records, "power: failed: ");
    assert_eq!(failures.len(), 1, "{records:#?}");
    assert_eq!(failures[0].level, LogLevel::Error);
    assert_eq!(failures[0].fields["action"], "shutdown");
    assert!(failures[0].message.contains("1190"), "{:?}", failures[0]);

    let refused = said(&records, "power: a confirmation refused");
    assert_eq!(refused.len(), 1, "{records:#?}");
    assert_eq!(refused[0].level, LogLevel::Info);
    assert!(
        fake.started().is_empty(),
        "the service's restart was a dry run"
    );
    assert_eq!(fake.with("shutdown.exe").len(), 2, "{:?}", fake.ran());
}
