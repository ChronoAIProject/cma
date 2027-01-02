use cma_kit_mongo::guarded_mutation_rules::*;
use cma_kit_mongo::guarded_write_rules::LifecycleFenceRead;
use vstd::prelude::*;

verus! {

fn update_operator_prefers_the_bson_envelope() {
    let malformed = lifecycle_update_operator(b"set", false);
    let replacement = lifecycle_update_operator(b"set", true);
    let update = lifecycle_update_operator(b"$set", true);
    assert(malformed is InvalidDocument && replacement is InvalidOperator && update is ReadFields); // checks lifecycle_update_operator_result with guarded_mutation_client::update_operator_prefers_the_bson_envelope in guarded_mutation::checks_bson_shape_before_update_operator
}

fn protected_paths_use_dot_boundaries() {
    let same = lifecycle_path_contains(b"op_lease", b"op_lease");
    let nested = lifecycle_path_contains(b"op_lease", b"op_lease.op_fence");
    let similar = lifecycle_path_contains(b"op_lease", b"op_lease_other");
    let reversed = lifecycle_path_contains(b"op_lease.op_fence", b"op_lease");
    assert(same && nested && !similar && !reversed); // checks lifecycle_path_contains_result with guarded_mutation_client::protected_paths_use_dot_boundaries in guarded_mutation::matches_exact_and_nested_paths_at_a_dot
}

fn protects_sources_and_actual_rename_destinations() {
    proof { reveal_strlit("$rename"); reveal_strlit("$set"); }
    let protected: &[&[u8]] = &[b"sequence", b"op_lease.op_fence"];
    let ancestor = lifecycle_mutation_touches("$set", b"op_lease", None, protected);
    let rename = lifecycle_mutation_touches("$rename", b"other", Some(b"op_lease"), protected);
    let string_value = lifecycle_mutation_touches("$set", b"other", Some(b"op_lease"), protected);
    let unrelated = lifecycle_mutation_touches("$rename", b"unrelated", Some(b"op_lease_other"), protected);
    assert(ancestor && rename && !string_value && !unrelated); // checks lifecycle_mutation_touches_result with guarded_mutation_client::protects_sources_and_actual_rename_destinations in guarded_mutation::protects_paths_and_only_uses_rename_destinations
}

fn unmatched_write_reads_authority() {
    let matched = lifecycle_guarded_reply(LifecycleWriteObservation::Matched(1));
    let unmatched = lifecycle_guarded_reply(LifecycleWriteObservation::Matched(0));
    let stale = lifecycle_guarded_reply(LifecycleWriteObservation::Fence(LifecycleFenceRead::Stale));
    let current = lifecycle_guarded_reply(LifecycleWriteObservation::Fence(LifecycleFenceRead::Current));
    let missing = lifecycle_guarded_reply(LifecycleWriteObservation::Fence(LifecycleFenceRead::Superseded));
    assert(matched is Applied && unmatched is ReadFence && stale is Stale && current is Superseded && missing is Superseded); // checks lifecycle_guarded_reply_result with guarded_mutation_client::unmatched_write_reads_authority in guarded_mutation::reads_authority_only_after_an_unmatched_write
}

fn preemption_reads_only_present_nonterminal_rows() {
    proof { reveal_strlit("retired"); reveal_strlit("deleted"); reveal_strlit("removed"); reveal_strlit("removing"); }
    let terminal = ["retired", "deleted", "removed"];
    let absent = lifecycle_preemption_source(None, terminal);
    let untyped_status = lifecycle_preemption_source(Some(None), terminal);
    let deleted = lifecycle_preemption_source(Some(Some("deleted")), terminal);
    let removing = lifecycle_preemption_source(Some(Some("removing")), terminal);
    assert(!absent && untyped_status && !deleted && removing); // checks lifecycle_preemption_source_result with guarded_mutation_client::preemption_reads_only_present_nonterminal_rows in guarded_mutation::refuses_absent_and_terminal_preemption_sources
}

fn stored_fences_require_the_actual_integer() {
    use LifecycleLeaseObservation::*;
    let absent = lifecycle_stored_fence(Vacant);
    let envelope = lifecycle_stored_fence(InvalidEnvelope);
    let field = lifecycle_stored_fence(Document(None));
    let negative = lifecycle_stored_fence(Document(Some(-1)));
    let zero = lifecycle_stored_fence(Document(Some(0)));
    assert(absent == Ok(None) && envelope == Err(LifecycleFenceInvalid::Envelope)
        && field == Err(LifecycleFenceInvalid::Field) && negative == Err(LifecycleFenceInvalid::Negative));
    assert(zero == Ok(Some(0))); // checks lifecycle_stored_fence_result with guarded_mutation_client::stored_fences_require_the_actual_integer in guarded_mutation::distinguishes_vacant_malformed_and_negative_fences
}

}
