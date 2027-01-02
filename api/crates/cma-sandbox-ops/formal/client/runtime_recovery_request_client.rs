use cma_sandbox_ops::{
    rules::RuntimeBindingEvidence, runtime_authority_rules::AuthorityField,
    runtime_key_order::{latest_key_run, latest_key_run_rule},
};
use cma_sandbox_ops::runtime_recovery_request_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_latest_key_run<T>(entries: &[(&str, (usize, T))], start: usize)
    requires start < entries@.len(),
{
    let answer = latest_key_run(entries, start);
    let (selected, next) = answer;
    reveal(latest_key_run_rule);
    assert(latest_key_run_rule(entries@, start, answer));
    let ghost exact = start <= selected < next <= entries@.len()
        && (next < entries@.len() ==> entries@[next as int].0@ != entries@[start as int].0@)
        && (forall |i: int| start <= i < next ==> {
            &&& #[trigger] entries@[i].0@ == entries@[start as int].0@
            &&& entries@[i].1.0 <= entries@[selected as int].1.0
            &&& (i < selected ==> entries@[i].1.0 < entries@[selected as int].1.0)
        });
    assert(exact); // checks latest_key_run_rule with runtime_recovery_request_client::check_latest_key_run in runtime_mapping::environment_uses_the_profile_credential_mode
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

pub fn check_reserved_request_route() {
    let reserved = reserved_request_route(Some(17), Some(true), 23);
    assert(reserved matches ReservedRequestRoute::ReadBinding(17)); // checks reserved_request_route_rule with runtime_recovery_request_client::check_reserved_request_route in retained_custody::runtime_recovery_preserves_original_request_and_refusals
    let read = reserved_request_route(None, None, 23);
    assert(read is ReadLegacy);
    let old = reserved_request_route(None, Some(true), 23);
    assert(old matches ReservedRequestRoute::ReadBinding(23));
    let missing = reserved_request_route(None, Some(false), 23);
    assert(missing is Absent);
}

pub fn check_reserved_request_binding() {
    let absent = reserved_request_binding(None::<u64>);
    assert(absent == Err(RetainedRequestRefusal::Reservation)); // checks reserved_request_binding_rule with runtime_recovery_request_client::check_reserved_request_binding in retained_custody::runtime_recovery_preserves_original_request_and_refusals
    let original = reserved_request_binding(Some(3u64));
    assert(original == Ok(3));
}

pub fn check_reserved_recovery_generation() {
    proof { reveal_strlit("other"); reveal_strlit("original"); }
    let original = "original";
    let missing_image = reserved_recovery_generation(&[], &[], Some("other"), original, 23);
    assert(missing_image == Err(RetainedRequestRefusal::Reservation)); // checks reserved_recovery_generation_rule with runtime_recovery_request_client::check_reserved_recovery_generation in retained_custody::runtime_recovery_preserves_original_request_and_refusals
    let accepted = reserved_recovery_generation(&[], &[], Some(original), original, 23);
    assert(accepted == Ok(23));
    let changed = reserved_recovery_generation(&[], &[AuthorityField::Number(1)], None, original, 23);
    assert(changed == Err(RetainedRequestRefusal::Reservation));
}

pub fn check_validated_recovery_generation() {
    let handle = "retained";
    let version = "image";
    let bound = "time";
    let original = RuntimeBindingEvidence {
        boot: None, handle, version, generation: Some(7), bound_at: bound,
    };
    let missing = validated_recovery_generation(11, original, None);
    assert(missing == Err(RetainedRequestRefusal::Source)); // checks validated_recovery_generation_rule with runtime_recovery_request_client::check_validated_recovery_generation in retained_custody::runtime_recovery_preserves_original_request_and_refusals
    let confirmed = validated_recovery_generation(11, original, Some(original));
    assert(confirmed == Ok(11));
    let changed = validated_recovery_generation(11, original, Some(RuntimeBindingEvidence {
        generation: Some(8), ..original
    }));
    assert(changed == Err(RetainedRequestRefusal::Source));
}

}
