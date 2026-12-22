//! The job API's suite, `contract::all`, the lock's checks and the jobs', on the service as
//! the server opens it: on the defaults, on the system's clock, each check in a folder of its
//! own, and again in folders past 260 characters.

mod common;

use common::OnDisk;
use tetera_job_api::contract;

#[test]
fn the_service_keeps_the_job_apis_contract() {
    contract::all(&|| Box::new(OnDisk::new("contract")), contract::WAIT);
}

#[test]
fn and_keeps_it_in_a_folder_past_260_characters() {
    contract::all(&|| Box::new(OnDisk::long("contract", 300)), contract::WAIT);
}
