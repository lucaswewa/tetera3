//! The settings: their defaults, as the server's configuration says them, and the pause
//! before a worker that failed is started again.

use crate::Settings;
use std::path::PathBuf;
use std::time::Duration;

#[test]
fn the_defaults_give_uv_and_the_workers_their_time_and_use_the_network() {
    let settings = Settings::default();
    assert_eq!(settings.uv, None);
    assert!(!settings.offline);
    assert_eq!(settings.environment, Duration::from_secs(600));
    assert_eq!(settings.start, Duration::from_secs(120));
    assert_eq!(settings.run, Duration::from_secs(120));
    assert_eq!(settings.restart, Duration::from_secs(1));
    assert_eq!(settings.restart_most, Duration::from_secs(60));
    assert_eq!(settings.grace, Duration::from_secs(10));
    assert_eq!(toml::from_str::<Settings>("").unwrap(), settings);
}

#[test]
fn each_setting_is_read_from_the_servers_configuration() {
    let text = r#"
        uv = 'C:\Tools\uv.exe'
        offline = true
        environment_s = 900
        start_s = 30.5
        run_s = 0.25
        restart_s = 2
        restart_most_s = 300
        grace_s = 2.5
    "#;
    let settings: Settings = toml::from_str(text).unwrap();
    assert_eq!(
        settings,
        Settings {
            uv: Some(PathBuf::from(r"C:\Tools\uv.exe")),
            offline: true,
            environment: Duration::from_secs(900),
            start: Duration::from_millis(30_500),
            run: Duration::from_millis(250),
            restart: Duration::from_secs(2),
            restart_most: Duration::from_secs(300),
            grace: Duration::from_millis(2_500),
        }
    );
}

#[test]
fn a_time_that_isnt_above_0_and_a_setting_there_is_none_of_are_refused() {
    for (text, why) in [
        ("run_s = 0", "a time in seconds above 0, not 0"),
        ("start_s = -1", "a time in seconds above 0, not -1"),
        ("environment_s = nan", "a time in seconds above 0, not NaN"),
        ("restart_s = inf", "a time in seconds above 0, not inf"),
        (
            "restart_most_s = 1e300",
            "a time in seconds above 0, not 100000000",
        ),
        ("grace_s = 0", "a time in seconds above 0, not 0"),
        ("run = 5", "unknown field `run`"),
        ("offline = 'yes'", "invalid type"),
    ] {
        let e = toml::from_str::<Settings>(text).unwrap_err().to_string();
        assert!(e.contains(why), "{text}: {e}");
    }
}

#[test]
fn the_pause_doubles_with_each_failure_in_a_row_up_to_its_most() {
    let settings = Settings::default();
    let pauses: Vec<u64> = (1..=9).map(|n| settings.pause(n).as_secs()).collect();
    assert_eq!(pauses, [1, 2, 4, 8, 16, 32, 60, 60, 60]);
    assert_eq!(settings.pause(0), Duration::from_secs(1));
    assert_eq!(settings.pause(u32::MAX), Duration::from_secs(60));
    // A most below the first pause is the first pause.
    let short = Settings {
        restart: Duration::from_secs(5),
        restart_most: Duration::from_secs(2),
        ..Settings::default()
    };
    assert_eq!(short.pause(1), Duration::from_secs(5));
    assert_eq!(short.pause(30), Duration::from_secs(5));
}
