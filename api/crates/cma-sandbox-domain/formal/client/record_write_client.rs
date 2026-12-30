use cma_sandbox_domain::store::{check_record_creation, check_record_save, SandboxStoreError};
use vstd::prelude::*;

verus! {

pub fn check_record_creation_order(revision: u64, occupied: bool) {
    let invalid = check_record_creation(2, true);
    assert(invalid == Err(SandboxStoreError::Conflict)); // checks create_record_rule with check_record_creation_order in store_cases::record_writes_preserve_refusal_priority
    let duplicate = check_record_creation(1, true);
    assert(duplicate == Err(SandboxStoreError::Duplicate));
    let first = check_record_creation(1, false);
    assert(first == Ok(()));
    let result = check_record_creation(revision, occupied);
    assert(result == Ok(()) <==> !occupied && revision == 1);
}

pub fn check_record_save_order(current: Option<u64>, expected: u64, submitted: u64) {
    let absent = check_record_save(None, u64::MAX, 0);
    assert(absent == Err(SandboxStoreError::NotFound)); // checks save_record_rule with check_record_save_order in store_cases::record_writes_preserve_refusal_priority
    let overflow = check_record_save(Some(u64::MAX), u64::MAX, 0);
    assert(overflow == Err(SandboxStoreError::Conflict));
    let stale = check_record_save(Some(4), 3, 4);
    assert(stale == Err(SandboxStoreError::Conflict));
    let skipped = check_record_save(Some(4), 4, 6);
    assert(skipped == Err(SandboxStoreError::Conflict));
    let saved = check_record_save(Some(4), 4, 5);
    assert(saved == Ok(()));
    let result = check_record_save(current, expected, submitted);
    assert(result == Ok(()) <==> current == Some(expected) && submitted as int == expected as int + 1);
}

}
