use cma_kit_mongo::guarded_mutation_rules::*;
use cma_kit_mongo::guarded_write_rules::LifecycleFenceRead;
use vstd::prelude::*;

verus! {

fn update_operator_prefers_the_bson_envelope(plain: &[u8], dollar: &[u8])
    requires
        plain@ == seq![b's', b'e', b't'],
        dollar@ == seq![b'$', b's', b'e', b't'],
{
    let malformed = lifecycle_update_operator(plain, false);
    let replacement = lifecycle_update_operator(plain, true);
    let update = lifecycle_update_operator(dollar, true);
    assert(malformed is InvalidDocument && replacement is InvalidOperator && update is ReadFields); // checks lifecycle_update_operator_result with guarded_mutation_client::update_operator_prefers_the_bson_envelope in guarded_mutation::checks_bson_shape_before_update_operator
}

fn protected_paths_use_dot_boundaries(parent: &[u8], nested: &[u8], similar: &[u8])
    requires
        parent@ == seq![b'a'],
        nested@ == seq![b'a', b'.', b'b'],
        similar@ == seq![b'a', b'_', b'b'],
{
    let same = lifecycle_path_contains(parent, parent);
    let nested_hit = lifecycle_path_contains(parent, nested);
    let similar_hit = lifecycle_path_contains(parent, similar);
    let reversed = lifecycle_path_contains(nested, parent);
    assert(same && nested_hit && !similar_hit && !reversed); // checks lifecycle_path_contains_result with guarded_mutation_client::protected_paths_use_dot_boundaries in guarded_mutation::matches_exact_and_nested_paths_at_a_dot
}

fn protects_sources_and_actual_rename_destinations(
    parent: &[u8], unrelated_path: &[u8], similar_path: &[u8], protected: &[&[u8]],
)
    requires
        parent@ == seq![b'a'],
        unrelated_path@ == seq![b'b'],
        similar_path@ == seq![b'a', b'_', b'c'],
        protected@.len() == 1,
        protected@[0]@ == seq![b'a', b'.', b'c'],
{
    proof {
        reveal_strlit("$rename");
        reveal_strlit("$set");
        assert("$rename"@ != "$set"@);
        assert(lifecycle_path_contains_spec(parent@, protected@[0]@));
        assert(!lifecycle_path_contains_spec(unrelated_path@, protected@[0]@));
        assert(!lifecycle_path_contains_spec(similar_path@, protected@[0]@));
        assert(!lifecycle_path_contains_spec(protected@[0]@, similar_path@));
    }
    let ancestor = lifecycle_mutation_touches("$set", parent, None, protected);
    let rename = lifecycle_mutation_touches("$rename", unrelated_path, Some(parent), protected);
    let string_value = lifecycle_mutation_touches("$set", unrelated_path, Some(parent), protected);
    let unrelated = lifecycle_mutation_touches("$rename", unrelated_path, Some(similar_path), protected);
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
