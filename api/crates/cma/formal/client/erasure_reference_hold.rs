use cma::store::account_erasure::reference_hold_rules::*;
use vstd::prelude::*;

verus! {

fn the_first_attributed_subject_owns_the_hold() {
    let rows: &[AttributedSubject<'_>] = &[
        AttributedSubject { subject: "foreign", in_cohort: false },
        AttributedSubject { subject: "first", in_cohort: true },
        AttributedSubject { subject: "later", in_cohort: true },
    ];
    let first = first_attributed_subject(rows);
    let missing = first_attributed_subject(&[]);
    proof! {
        assert(rows@[0].in_cohort == false);
        assert(rows@[1].in_cohort);
        assert(rows@[2].in_cohort);
    }
    assert((first matches Some(subject) && subject@ == "first"@) && missing.is_none()); // checks account_reference_first_subject_rule with the_first_attributed_subject_owns_the_hold in store::account_erasure::identity_refs::tests::retained_identity_holds_the_first_exact_cohort_subject
}

fn the_last_scoped_slot_can_still_hold_the_gate() {
    let slots: &[GateSlot] = &[
        GateSlot { scoped: true, expires_at: 5 },
        GateSlot { scoped: false, expires_at: 30 },
        GateSlot { scoped: true, expires_at: 9 },
    ];
    let pending = gate_slots(slots, 8);
    let released = gate_slots(slots, 9);
    proof! {
        reveal_with_fuel(scoped_expiry_prefix, 4);
        assert(scoped_expiry_prefix(slots@, slots@.len()) =~= seq![5i64, 9i64]);
    }
    assert(pending is Wait && (released matches GateSlots::Remove(expired) && expired@ =~= seq![5i64, 9i64])); // checks account_reference_gate_slots_rule with the_last_scoped_slot_can_still_hold_the_gate in store::account_erasure::references::gates::tests::every_scoped_slot_must_expire_before_the_gate_can_change
}

fn gate_rollout_needs_one_remaining_authority() {
    let empty = gate_rollout_enabled(true, 0, 0, true);
    let owners = gate_rollout_enabled(true, 1, 0, true);
    let agents = gate_rollout_enabled(true, 0, 1, true);
    let rollout = gate_rollout_enabled(true, 0, 0, false);
    let disabled = gate_rollout_enabled(false, 1, 1, false);
    assert(!empty && owners && agents && rollout && !disabled); // checks account_reference_gate_rollout_rule with gate_rollout_needs_one_remaining_authority in store::account_erasure::references::gates::tests::every_scoped_slot_must_expire_before_the_gate_can_change
}

fn all_retained_identity_paths_have_the_original_order() {
    let paths = identity_reference_paths("command_authorization_audits");
    let unknown = identity_reference_paths("command_authorization_audits_extra");
    let ghost expected = seq![
        "record.actor.subject",
        "record.resources.actor.subject",
        "record.resources.observations.basis.subject",
    ];
    assert(paths@ =~= expected && unknown@.len() == 0); // checks account_identity_reference_paths_rule with all_retained_identity_paths_have_the_original_order in store::account_erasure::identity_refs::tests::retained_identity_holds_the_first_exact_cohort_subject
}

fn a_match_needs_the_entire_agent_prefix_in_any_position() {
    let prefixes: &[Vec<u8>] = &[vec![b'1', b':', b'a', b':'], vec![b'1', b':', b'b', b':']];
    let holder: &[u8] = &[b'1', b':', b'b', b':', b'x'];
    let similar: &[u8] = &[b'1', b':', b'b', b'X', b'x'];
    let short: &[u8] = &[b'1', b':', b'b'];
    let selected = slot_matches(holder, prefixes);
    let foreign = slot_matches(similar, prefixes);
    let incomplete = slot_matches(short, prefixes);
    proof! {
        assert(prefixes@[0]@ =~= seq![b'1', b':', b'a', b':']);
        assert(prefixes@[1]@ =~= seq![b'1', b':', b'b', b':']);
        assert(holder@ =~= seq![b'1', b':', b'b', b':', b'x']);
        assert(similar@ =~= seq![b'1', b':', b'b', b'X', b'x']);
        assert(exact_slot_prefix(holder@, prefixes@[1]@));
        assert(!exact_slot_prefix(similar@, prefixes@[0]@)) by {
            assert(similar@[2] != prefixes@[0]@[2]);
        }
        assert(!exact_slot_prefix(similar@, prefixes@[1]@)) by {
            assert(similar@[3] != prefixes@[1]@[3]);
        }
        assert(!exact_slot_prefix(short@, prefixes@[0]@));
        assert(!exact_slot_prefix(short@, prefixes@[1]@));
    }
    assert(selected && !foreign && !incomplete); // checks account_slot_scope_rule with a_match_needs_the_entire_agent_prefix_in_any_position in store::account_erasure::references::gates::tests::the_slot_holder_starts_with_an_entire_cohort_agent
}

}
