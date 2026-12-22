//! The store on disk passes `tetera-data-api`'s store suite, as the store in memory does: in a
//! folder of its own for each check, and in one whose path is past 260 characters.

mod common;

use common::{OnDisk, Scratch};
use tetera_data_api::contract;

#[test]
fn the_store_on_disk_keeps_the_stores_contract() {
    contract::all(OnDisk::new);
}

#[test]
fn it_keeps_it_past_260_characters_too() {
    contract::all(|clock| {
        let (scratch, root) = Scratch::long("contract", 300);
        assert!(root.as_os_str().len() > 300);
        OnDisk::at(scratch, root, clock)
    });
}
