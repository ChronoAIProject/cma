#![feature(proc_macro_hygiene)]

extern crate self as cma_sandbox_domain;

#[path = "../../src/backup_retention.rs"]
pub mod backup_retention;

use vstd::prelude::*;

include!("../client/backup_retention_client.rs");

verus! {

pub fn check_backup_counter_successor(value: u64) {
    let successor = backup_counter_successor(value);
    if let Some(next) = successor {
        assert(next > value && next <= 9_223_372_036_854_775_807u64);
    }
    let last = backup_counter_successor(9_223_372_036_854_775_806u64);
    let exhausted = backup_counter_successor(9_223_372_036_854_775_807u64);
    assert(last == Some(9_223_372_036_854_775_807u64) && exhausted is None);
}

pub fn check_backup_claim_authority(eligible: bool, pins: u32, live: bool, expected: u64, actual: u64) {
    let allowed = backup_claim_authority(eligible, pins, live, expected, actual);
    assert(allowed ==> pins == 0 && !live && actual == expected);
    let accepted = backup_claim_authority(true, 0, false, 7, 7);
    let held = backup_claim_authority(true, 0, true, 7, 7);
    let pinned = backup_claim_authority(true, 1, false, 7, 7);
    let stale = backup_claim_authority(true, 0, false, 7, 6);
    assert(accepted && !held && !pinned && !stale);
}

} // verus!
