use cma_sandbox_ops::runtime_key_order::latest_key_run;
use cma_sandbox_ops::runtime_recovery_request_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_latest_key_run<T>(entries: &[(&str, (usize, T))], start: usize)
    requires start < entries@.len(),
{
    let (selected, next) = latest_key_run(entries, start);
    assert(start <= selected < next <= entries@.len() && (next < entries@.len() ==> entries@[next as int].0@ != entries@[start as int].0@) && (forall |i: int| start <= i < next ==> #[trigger] entries@[i].0@ == entries@[start as int].0@ && entries@[i].1.0 <= entries@[selected as int].1.0)); // checks latest_key_run_rule with runtime_recovery_request_client::check_latest_key_run in runtime_mapping::environment_uses_the_profile_credential_mode
}

pub fn check_reserved_request_read() {
    let valid = reserved_request_read::<_, u8, _>(Ok(Some(17u64)), RetainedRequestRefusal::Reservation);
    let missing = reserved_request_read::<_, u8, _>(Ok(None::<u64>), RetainedRequestRefusal::Reservation);
    let invalid = reserved_request_read::<Option<u64>, _, _>(Err(5u8), RetainedRequestRefusal::Reservation);
    assert(valid == Ok(Some(17u64)) && missing == Ok(None) && invalid == Err(RetainedRequestRefusal::Reservation)); // checks reserved_request_read_rule with runtime_recovery_request_client::check_reserved_request_read in retained_custody::runtime_recovery_preserves_original_request_and_refusals
}

pub fn check_recovery_request_source() {
    let same = recovery_request_source::<u64, u8>(None);
    let held = recovery_request_source::<u64, u8>(Some((37, Ok(()))));
    let invalid = recovery_request_source(Some((17u64, Err(41u8))));
    assert(same == Ok(None) && held == Ok(Some(37u64)) && invalid == Err(RetainedRequestRefusal::Allocation)); // checks recovery_request_source_rule with runtime_recovery_request_client::check_recovery_request_source in retained_custody::runtime_recovery_preserves_original_request_and_refusals
}

pub fn check_retained_request_error() {
    let generation = retained_request_diagnostic(RetainedRequestRefusal::Generation);
    let credential = retained_request_diagnostic(RetainedRequestRefusal::Credential);
    let foreign = retained_request_diagnostic(RetainedRequestRefusal::Foreign);
    let reserved = retained_request_diagnostic(RetainedRequestRefusal::Reservation);
    let allocation = retained_request_diagnostic(RetainedRequestRefusal::Allocation);
    let source = retained_request_diagnostic(RetainedRequestRefusal::Source);
    assert(generation@ == "retained runtime generation is absent"@ && credential@ == "suspended runtime credential scope is absent"@ && foreign@ == "retained runtime binding is not current or suspended"@ && reserved@ == "failed recovery reservation changed"@ && allocation@ == "admitted recovery allocation changed"@ && source@ == "recovery allocation has no exact retained source"@); // checks retained_request_diagnostic_rule with runtime_recovery_request_client::check_retained_request_error in retained_custody::runtime_recovery_preserves_original_request_and_refusals
}

}
