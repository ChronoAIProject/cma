use cma_core_store::agent_log_segments::writer_gate::rules::{
    cohort_contains, cohort_digest_bucket, cohort_hash_fields, cohort_ids_valid, cohort_selection,
    cohort_threshold, gate_fence_plan, gate_integer_fields, gate_lookup, gate_record_valid,
    gate_replacement_plan, pending_gate_continues, pending_gate_order, policy_json_fits, policy_scope_valid, policy_valid,
    token_scalars_valid, CohortSelection, CurrentGate, FencePlan,
};
use cma_core_store::agent_log_storage::publication_admission::rules::GateName;
use vstd::prelude::*;
use vstd::utf8::encode_utf8;

verus! {

pub fn policy_bounds_and_scalars() {
    let limit = policy_json_fits(&[0u8; 49_152]);
    let long = policy_json_fits(&[0u8; 49_153]);
    assert(limit && !long); // checks rollout_policy_json_bound with rollout_gate_client::policy_bounds_and_scalars in agent_log_strand_c::rollout_policy_and_gate_boundaries
    proof {
        reveal_strlit("a");
        reveal_strlit("a\u{85}");
        assert("a"@ =~= seq!['a']);
        assert("a\u{85}"@ =~= seq!['a', '\u{85}']);
    }
    let clean = token_scalars_valid("a");
    let control = token_scalars_valid("a\u{85}");
    assert(clean && !control); // checks rollout_token_rule with rollout_gate_client::policy_bounds_and_scalars in agent_log_strand_c::rollout_policy_and_gate_boundaries
}

pub fn policy_lists_and_scope() {
    proof {
        reveal_strlit("a");
        reveal_strlit("");
        reveal_strlit("*");
        assert("a"@ =~= seq!['a']);
        assert("*"@ =~= seq!['*']);
        assert(""@ =~= Seq::<char>::empty());
        assert(encode_utf8(seq!['a']).len() == 1) by (compute);
        assert(encode_utf8(Seq::<char>::empty()).len() == 0) by (compute);
    }
    let single: &[String] = &["a".to_owned()];
    let duplicate: &[String] = &["a".to_owned(), "a".to_owned()];
    let valid = cohort_ids_valid(single);
    let repeated = cohort_ids_valid(duplicate);
    assert(valid && !repeated); // checks rollout_ids_rule with rollout_gate_client::policy_lists_and_scope in agent_log_strand_c::rollout_policy_and_gate_boundaries
    let allowed = policy_valid(true, single, single, "", 0);
    let no_target = policy_valid(true, &[], &[], "", 0);
    let no_seed = policy_valid(true, single, &[], "", 1);
    assert(allowed && !no_target && !no_seed); // checks rollout_policy_rule with rollout_gate_client::policy_lists_and_scope in agent_log_strand_c::rollout_policy_and_gate_boundaries
    let recovery = policy_scope_valid(GateName::CapacityRecovery, single, "", 0);
    let regular = policy_scope_valid(GateName::Segments, single, "", 0);
    assert(!recovery && regular); // checks rollout_policy_scope_rule with rollout_gate_client::policy_lists_and_scope in agent_log_strand_c::rollout_policy_and_gate_boundaries
}

pub fn gate_lookup_and_stored_fields() {
    let fields = gate_integer_fields();
    assert(fields@[0]@ == "format_version"@ && fields@[1]@ == "revision"@ && fields@[2]@ == "admission_fence"@); // checks rollout_gate_integer_fields with rollout_gate_client::gate_lookup_and_stored_fields in agent_log_strand_c::rollout_policy_and_gate_boundaries
    let plan = gate_lookup(GateName::CapacityRecovery);
    assert(plan.collection@ == "agent_log_gates"@ && plan.id_field@ == "_id"@ && plan.name is CapacityRecovery && !plan.snapshot); // checks rollout_gate_lookup_rule with rollout_gate_client::gate_lookup_and_stored_fields in agent_log_strand_c::rollout_policy_and_gate_boundaries
    let valid = gate_record_valid(GateName::Segments, GateName::Segments, 1, 7, 0);
    let wrong = gate_record_valid(GateName::Segments, GateName::CapacityRecovery, 1, 7, 0);
    let bad_fence = gate_record_valid(GateName::Segments, GateName::Segments, 1, 7, -1);
    assert(valid && !wrong && !bad_fence); // checks rollout_gate_record_rule with rollout_gate_client::gate_lookup_and_stored_fields in agent_log_strand_c::rollout_policy_and_gate_boundaries
}

pub fn exact_rollout_selection() {
    proof { reveal_strlit("agent"); reveal_strlit("owner"); }
    let agents: &[String] = &["agent".to_owned()];
    let named = cohort_contains(agents, "agent");
    let foreign = cohort_contains(agents, "owner");
    assert(named && !foreign); // checks cohort_membership_rule with rollout_gate_client::exact_rollout_selection in agent_log_strand_c::rollout_policy_and_gate_boundaries
    let disabled = cohort_selection(false, agents, &[], "seed", "agent", "owner", "creation", 2);
    let selected = cohort_selection(true, agents, &[], "seed", "agent", "owner", "creation", 2);
    let hashed = cohort_selection(true, &[], &[], "seed", "agent", "owner", "creation", 2);
    assert(disabled is Excluded && selected is Named && (hashed matches CohortSelection::Bucket { seed, agent, incarnation, basis_points } && (seed@, agent@, incarnation@, basis_points) == ("seed"@, "agent"@, "creation"@, 2u16))); // checks cohort_selection_rule with rollout_gate_client::exact_rollout_selection in agent_log_strand_c::rollout_policy_and_gate_boundaries
    let cutoff = cohort_threshold(5, 5);
    let inside = cohort_threshold(4, 5);
    assert(!cutoff && inside); // checks cohort_threshold_rule with rollout_gate_client::exact_rollout_selection in agent_log_strand_c::rollout_policy_and_gate_boundaries
}

pub fn exact_rollout_hash_inputs() {
    let fields = cohort_hash_fields("seed", "agent", "creation");
    proof { reveal_strlit("seed"); reveal_strlit("agent"); reveal_strlit("creation"); }
    assert(fields.0@ == "cma.agent-log.cohort.v1\0"@ && (fields.1@[0]@, fields.1@[1]@, fields.1@[2]@) == ("seed"@, "agent"@, "creation"@)); // checks cohort_hash_fields_rule with rollout_gate_client::exact_rollout_hash_inputs in agent_log_strand_c::rollout_policy_and_gate_boundaries
    let mut bytes = [0u8; 32];
    bytes[6] = 1;
    bytes[7] = 2;
    bytes[8] = 9;
    let bucket = cohort_digest_bucket(&bytes);
    proof { reveal_with_fuel(cma_core_store::agent_log_segments::writer_gate::rules::big_endian_prefix, 9); }
    assert(bucket == 258); // checks cohort_digest_bucket_rule with rollout_gate_client::exact_rollout_hash_inputs in agent_log_strand_c::rollout_policy_and_gate_boundaries
}

pub fn gate_writes_keep_the_incumbent() {
    let order = pending_gate_order();
    assert(order@[0] is CapacityRecovery && order@[1] is Segments); // checks pending_gate_order_rule with rollout_gate_client::gate_writes_keep_the_incumbent in agent_log_strand_c::rollout_policy_and_gate_boundaries
    let missing = pending_gate_continues(None);
    let denied = pending_gate_continues(Some(false));
    let eligible = pending_gate_continues(Some(true));
    assert(!missing && !denied && eligible); // checks pending_gate_continuation_rule with rollout_gate_client::gate_writes_keep_the_incumbent in agent_log_strand_c::rollout_policy_and_gate_boundaries
    let closed = gate_fence_plan(GateName::Segments, false, 7, i64::MAX);
    let exhausted = gate_fence_plan(GateName::Segments, true, 7, i64::MAX);
    let write = gate_fence_plan(GateName::CapacityRecovery, true, 7, 3);
    assert(closed is Closed && exhausted is Exhausted && (write matches FencePlan::Write { proof, admission_fence } && proof.name is CapacityRecovery && proof.revision == 7 && admission_fence == 3)); // checks gate_fence_rule with rollout_gate_client::gate_writes_keep_the_incumbent in agent_log_strand_c::rollout_policy_and_gate_boundaries
    proof { reveal_strlit("seed"); reveal_strlit("other"); reveal_strlit(""); }
    let stored: &[u8] = &[9u8, 4u8];
    let change = gate_replacement_plan(7, "other", Some(CurrentGate { revision: 7, seed: "seed", admission_fence: 3, slots: stored }));
    let retain = gate_replacement_plan(7, "seed", Some(CurrentGate { revision: 7, seed: "seed", admission_fence: 3, slots: stored }));
    let insert = gate_replacement_plan::<u8>(0, "seed", None);
    assert(change is None && (retain matches Some(next) && next.incumbent == Some((7i64, 3i64)) && next.admission_fence == 3 && next.slots@ == stored@) && (insert matches Some(new) && new.incumbent is None && new.admission_fence == 0 && new.slots@.len() == 0)); // checks gate_replacement_rule with rollout_gate_client::gate_writes_keep_the_incumbent in agent_log_strand_c::rollout_policy_and_gate_boundaries
}

}
