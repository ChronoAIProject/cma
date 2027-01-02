use cma_core_store::delete_publication::retained_checkout_read::*;
use cma_core_store::rules::empty_effect_journal_evidence;
use cma_sandbox_domain::agent_transition::{agent_runtime_effects_rule, AgentRuntimeEffects};
use vstd::prelude::*;

verus! {

fn keyless_checkout_requires_the_original_empty_journal(markers: &[bool], arrays: &[Option<usize>])
    requires
        markers@.len() == 10,
        forall |i: int| 0 <= i < markers@.len() ==> !(#[trigger] markers@[i]),
        arrays@.len() == 2,
        arrays@[0] == Some(0usize),
        arrays@[1] == Some(0usize),
{
    let runtime = AgentRuntimeEffects {
        work_receipts: false, cleanup_debt: false, resolved_skills: false,
        warm_conversation_id: false, live_skills: false, conversation_id: false,
        runtime_generation: false, active_turn: false, operation: false,
        queued_messages: false, ready_at: false,
    };
    proof {
        assert(agent_runtime_effects_rule(true, runtime, true));
        assert(agent_runtime_effects_rule(false, runtime, false));
        assert(empty_effect_journal_evidence(markers@, arrays@, true));
    }
    let missing = [Some(0usize), None];
    let read = removed_checkout_no_open(true, runtime, None);
    let exact = removed_checkout_no_open(true, runtime, Some((markers, arrays)));
    let foreign = removed_checkout_no_open(false, runtime, None);
    let incomplete = removed_checkout_no_open(true, runtime, Some((markers, &missing)));
    proof {
        assert(exists |quiet: bool| #[trigger] agent_runtime_effects_rule(true, runtime, quiet) && quiet);
        assert(exists |empty: bool| #[trigger] empty_effect_journal_evidence(markers@, arrays@, empty) && empty);
        assert(removed_checkout_no_open_result(true, runtime, Some((markers, arrays)), exact));
    }
    assert(read is ReadJournal);
    assert(exact is Accept);
    assert(foreign is Refuse);
    assert(incomplete is Refuse); // checks removed_checkout_no_open_result with retained_checkout_read_client::keyless_checkout_requires_the_original_empty_journal in retained_checkout_read::keyless_checkout_reads_only_an_unopened_lifecycle_journal
}

fn kept_open_uses_the_exact_comparison() {
    let original = 7u8;
    let changed = 8u8;
    let equal = |left: &u8, right: &u8| -> (same: bool)
        ensures same == (*left == *right) { *left == *right };
    let absent = removed_checkout_kept_open(None, &original, equal);
    let exact = removed_checkout_kept_open(Some(&original), &original, equal);
    let foreign = removed_checkout_kept_open(Some(&changed), &original, equal);
    assert(absent is None && exact == Some(true) && foreign == Some(false)); // checks removed_checkout_kept_open_result with retained_checkout_read_client::kept_open_uses_the_exact_comparison in retained_checkout_read::kept_open_preserves_absence_and_the_exact_value
}

fn pending_digest_must_be_decoded_and_equal() {
    proof { reveal_strlit("original"); reveal_strlit("other"); }
    let exact = removed_checkout_pending_digest::<u8>("original", Ok("original"));
    let wrong = removed_checkout_pending_digest::<u8>("original", Ok("other"));
    let unreadable = removed_checkout_pending_digest("original", Err(9u8));
    assert(exact && !wrong && !unreadable); // checks removed_checkout_pending_digest_result with retained_checkout_read_client::pending_digest_must_be_decoded_and_equal in retained_checkout_read::pending_open_needs_the_exact_computed_digest
}

}
