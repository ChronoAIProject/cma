use cma_sandbox_domain::rotation_records::{check_rotation_accounting, next_rotation_count};
use cma_sandbox_domain::SandboxModelError;
use cma_types::clock::utc_text_result;
use vstd::prelude::*;

verus! {

pub fn check_stored_rotation_accounting(stamp: &str, malformed: &str)
    requires utc_text_result(stamp, Some(0)), utc_text_result(malformed, None),
{
    let empty = check_rotation_accounting(0, None);
    let recorded = check_rotation_accounting(1, Some(stamp));
    let unexpected = check_rotation_accounting(0, Some(stamp));
    let absent = check_rotation_accounting(1, None);
    let bad_stamp = check_rotation_accounting(1, Some(malformed));
    let ghost invalid = Err::<(), SandboxModelError>(SandboxModelError::InvalidValue { field: "sandbox.rotation.accounting" });
    assert(empty == Ok(()) && recorded == Ok(()) && unexpected == invalid && absent == invalid && bad_stamp == invalid); // checks stored_rotation_accounting_rule with rotation_accounting_client::check_stored_rotation_accounting in rotation_validation::rotation_accounting_keeps_exact_replays_and_refuses_without_mutation
}

pub fn check_next_rotation_count(earlier: &str, later: &str, malformed: &str)
    requires
        earlier@ != later@,
        utc_text_result(earlier, Some(0)),
        utc_text_result(later, Some(1)),
        utc_text_result(malformed, None),
{
    let first = next_rotation_count(0, None, earlier);
    let advance = next_rotation_count(1, Some(earlier), later);
    let replay = next_rotation_count(u32::MAX, Some(later), later);
    let older = next_rotation_count(1, Some(later), earlier);
    let exhausted = next_rotation_count(u32::MAX, Some(earlier), later);
    let bad_stamp = next_rotation_count(1, Some(earlier), malformed);
    let ghost invalid = Err::<Option<u32>, SandboxModelError>(SandboxModelError::InvalidValue { field: "sandbox.rotation.accounting" });
    assert(first == Ok(Some(1)) && advance == Ok(Some(2)) && replay == Ok(None) && older == invalid && exhausted == invalid && bad_stamp == invalid); // checks next_rotation_count_rule with rotation_accounting_client::check_next_rotation_count in rotation_validation::rotation_accounting_keeps_exact_replays_and_refuses_without_mutation
}

}
