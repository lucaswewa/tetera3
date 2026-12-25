//! The server's configuration's `[extensions]` table.

use crate::Settings;

#[test]
fn its_table_is_empty_and_refuses_what_it_doesnt_know() {
    let settings: Settings = toml::from_str("").unwrap();
    assert_eq!(settings, Settings::default());
    assert!(toml::from_str::<Settings>("folder = 'x'\n").is_err());
}
