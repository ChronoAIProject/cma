use cma_runtime::desktop_custody::*;
use vstd::prelude::*;

verus! {

pub fn check_custody_revision(current: u64) {
    let next = desktop_next_revision(7);
    let last = desktop_next_revision(u64::MAX - 1);
    let exhausted = desktop_next_revision(u64::MAX);
    assert(next == Some(8) && last == Some(u64::MAX) && exhausted is None); // checks desktop_next_revision_rule as custody-revision with desktop_custody_client::check_custody_revision in desktop_custody::desktop_revision_contract
    let next = desktop_next_revision(current);
    assert(next matches Some(new) ==> new > current);
}

pub fn check_custody_retire(record: Option<u64>) {
    let retired = desktop_retire_floor(Some(7u64));
    let missing = desktop_retire_floor::<u64>(None);
    assert(retired == Some((7u64, true)) && missing is None); // checks desktop_retire_floor_rule as custody-retire with desktop_custody_client::check_custody_retire in desktop_custody::desktop_retire_contract
    let selected = desktop_retire_floor(record);
    assert(selected matches Some((original, retired)) ==> retired && record == Some(original));
}

pub fn check_custody_observe(poisoned: bool) {
    let clean = desktop_observe_custody(false);
    let compromised = desktop_observe_custody(true);
    assert(clean && !compromised); // checks desktop_observe_custody_rule as custody-observe with desktop_custody_client::check_custody_observe in desktop_custody::desktop_observe_contract
    let observe = desktop_observe_custody(poisoned);
    assert(observe ==> !poisoned);
}

}
