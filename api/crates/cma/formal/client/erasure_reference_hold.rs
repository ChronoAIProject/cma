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

}
