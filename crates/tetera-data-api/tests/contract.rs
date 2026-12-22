//! The in-memory store keeps the store's contract.

use std::sync::Arc;
use tetera_core::UtcTime;
use tetera_data_api::{MemoryStore, contract};

#[test]
fn the_memory_store_keeps_the_contract() {
    contract::all(|clock| MemoryStore::new(Arc::new(clock)));
}

#[test]
fn the_suite_starts_its_clocks_on_the_day_it_says() {
    assert_eq!(contract::ORIGIN.to_string(), "2026-12-22T00:00:00Z");
    assert_eq!(
        "2026-12-22T00:00:00Z".parse::<UtcTime>().unwrap(),
        contract::ORIGIN
    );
}

#[test]
fn every_check_is_listed_once() {
    let mut names: Vec<&str> = contract::CHECKS.iter().map(|(name, _)| *name).collect();
    let listed = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), listed);
}
