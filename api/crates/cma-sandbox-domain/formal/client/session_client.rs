use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::store::{
    check_session_dimensions, check_session_lease, check_session_observation, check_session_open, check_session_stored,
    session_blocks_maintenance, session_survives_observation, SandboxStoreError,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_maintenance_session(sandbox: &str, stored: &str, expiry: Option<u64>, observed: u64) {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let active = session_blocks_maintenance("a", "a", Some(6), 5);
    let foreign = session_blocks_maintenance("a", "b", Some(6), 5);
    let expired = session_blocks_maintenance("a", "a", Some(5), 5);
    assert(active && !foreign && !expired); // checks session_maintenance_rule with session_client::check_maintenance_session in store_cases::maintenance_observation_is_read_only_and_sandbox_scoped
    let missing = session_blocks_maintenance("a", "a", None, 0);
    assert(!missing);
    let result = session_blocks_maintenance(sandbox, stored, expiry, observed);
    assert(result <==> sandbox@ == stored@ && expiry is Some && observed < expiry->0);
}

pub fn check_session_ids(sandbox: &str, session: &str) {
    proof {
        reveal_strlit("a");
        reveal_strlit(" ");
        vstd::string::is_ascii_spec_bytes("a");
    }
    let absent = check_session_dimensions("a", " ");
    assert(match absent { Err(SandboxStoreError::InvalidTransaction(message)) => message@ == "sandbox session request is invalid"@, _ => false }); // checks session_dimensions_rule with session_client::check_session_ids in store_cases::session_dimensions_and_time_boundaries
    let valid = check_session_dimensions("a", "a");
    assert(valid == Ok(()));
    let result = check_session_dimensions(sandbox, session);
    assert(result is Ok ==> session.spec_bytes().len() <= 128);
}

pub fn check_session_input(expiry: Option<u64>) {
    let missing = check_session_lease(None);
    assert(match missing { Err(SandboxStoreError::InvalidTransaction(message)) => message@ == "sandbox session request is invalid"@, _ => false }); // checks session_lease_rule with session_client::check_session_input in store_cases::session_dimensions_and_time_boundaries
    let valid = check_session_lease(Some(0));
    assert(valid == Ok(()));
    let result = check_session_lease(expiry);
    assert(result is Ok <==> expiry is Some);
}

pub fn check_stored_session() {
    let known = check_session_stored(true);
    let missing = check_session_stored(false);
    let ghost exact = known == Ok(()) && missing == Err(SandboxStoreError::NotFound);
    assert(exact); // checks session_stored_rule with session_client::check_stored_session in store_cases::memory_session_admission_preserves_refusal_order_and_lease_expiry
}

pub fn check_session_status(status: Option<SandboxStatus>, occupied: bool) {
    let missing = check_session_open(None, true);
    assert(missing == Err(SandboxStoreError::NotFound)); // checks session_open_rule with session_client::check_session_status in store_cases::session_dimensions_and_time_boundaries
    let accepted = check_session_open(Some(SandboxStatus::Active), false);
    assert(accepted == Ok(()));
    let duplicate = check_session_open(Some(SandboxStatus::Active), true);
    assert(duplicate == Err(SandboxStoreError::Conflict));
    let paused = check_session_open(Some(SandboxStatus::Paused), false);
    assert(paused == Err(SandboxStoreError::Conflict));
    let result = check_session_open(status, occupied);
    assert(result is Ok <==> status == Some(SandboxStatus::Active) && !occupied);
    assert(result == Err(SandboxStoreError::NotFound) <==> status is None);
    assert(result == Err(SandboxStoreError::Conflict)
        <==> status is Some && (status->0 != SandboxStatus::Active || occupied));
}

pub fn check_session_time(observed: Option<u64>) {
    let missing = check_session_observation(None);
    assert(match missing { Err(SandboxStoreError::InvalidTransaction(message)) => message@ == "sandbox session observation is invalid"@, _ => false }); // checks session_observation_rule with session_client::check_session_time in store_cases::session_dimensions_and_time_boundaries
    let epoch = check_session_observation(Some(0));
    assert(epoch == Ok(0));
    let result = check_session_observation(observed);
    assert(result is Ok <==> observed is Some);
    assert(result is Ok ==> result->Ok_0 == observed->0);
}

pub fn check_session_expiry(expiry: Option<u64>, observed: u64) {
    let exact = session_survives_observation(Some(5), 5);
    assert(!exact); // checks session_expiry_rule with session_client::check_session_expiry in store_cases::session_dimensions_and_time_boundaries
    let future = session_survives_observation(Some(6), 5);
    assert(future);
    let missing = session_survives_observation(None, 0);
    assert(!missing);
    let result = session_survives_observation(expiry, observed);
    assert(result <==> expiry is Some && expiry->0 > observed);
}

}
