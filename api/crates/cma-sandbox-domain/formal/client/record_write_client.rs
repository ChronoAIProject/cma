use cma_sandbox_domain::store::{
    check_guarded_save, check_record_creation, check_record_save, check_reserved_creation, SandboxStoreError,
};
use vstd::prelude::*;

verus! {

pub fn check_record_creation_order(revision: u64, occupied: bool) {
    let invalid = check_record_creation(2, true);
    assert(invalid == Err(SandboxStoreError::Conflict)); // checks create_record_rule with record_write_client::check_record_creation_order in store_cases::record_writes_preserve_refusal_priority
    let duplicate = check_record_creation(1, true);
    assert(duplicate == Err(SandboxStoreError::Duplicate));
    let first = check_record_creation(1, false);
    assert(first == Ok(()));
    let result = check_record_creation(revision, occupied);
    assert(result == Ok(()) <==> !occupied && revision == 1);
}

pub fn check_reserved_creation_order(reserved: bool, revision: u64, occupied: bool) {
    let taken = check_reserved_creation(true, 0, false);
    let invalid = check_reserved_creation(false, 0, true);
    let available = check_reserved_creation(false, 1, false);
    assert(taken == Err(SandboxStoreError::Duplicate) && invalid == Err(SandboxStoreError::Conflict) && available == Ok(())); // checks reserved_creation_rule with record_write_client::check_reserved_creation_order in store_cases::record_writes_preserve_refusal_priority
    let result = check_reserved_creation(reserved, revision, occupied);
    assert(result == Err(SandboxStoreError::Conflict) <==> !reserved && revision != 1);
    assert(result == Err(SandboxStoreError::Duplicate) <==> reserved || revision == 1 && occupied);
    assert(result == Ok(()) <==> !reserved && revision == 1 && !occupied);
}

pub fn check_guarded_save_order(
    guarded: Option<Result<u64, SandboxStoreError>>, expected: u64, submitted: u64,
) {
    let absent = check_guarded_save(None, u64::MAX, 0);
    let denied = check_guarded_save(Some(Err(SandboxStoreError::Conflict)), 4, 5);
    let saved = check_guarded_save(Some(Ok(4)), 4, 5);
    assert(absent == Err(SandboxStoreError::NotFound) && denied == Err(SandboxStoreError::Conflict) && saved == Ok(())); // checks guarded_save_rule with record_write_client::check_guarded_save_order in store_cases::record_writes_preserve_refusal_priority
    let stale = check_guarded_save(Some(Ok(4)), 3, 4);
    let overflow = check_guarded_save(Some(Ok(u64::MAX)), u64::MAX, 0);
    assert(stale == Err(SandboxStoreError::Conflict) && overflow == Err(SandboxStoreError::Conflict));
    let result = check_guarded_save(guarded, expected, submitted);
    assert(result == Err(SandboxStoreError::NotFound) <==> guarded is None);
    assert(result == Ok(()) <==> guarded == Some(Ok(expected)) && submitted as int - 1 == expected as int);
    assert(guarded is Some && guarded->0 is Err ==> result == Err(SandboxStoreError::Conflict));
}

pub fn check_record_save_order(current: Option<u64>, expected: u64, submitted: u64) {
    let absent = check_record_save(None, u64::MAX, 0);
    assert(absent == Err(SandboxStoreError::NotFound)); // checks save_record_rule with record_write_client::check_record_save_order in store_cases::record_writes_preserve_refusal_priority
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
