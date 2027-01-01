use cma_core_store::agent_capacity_recovery::{
    current_result::ResultPosition,
    receipt_binding::{
        recovery_digest_kept, recovery_receipt_bound, recovery_receipt_lineage_matches,
        recovery_receipt_source_matches, RecoveryBinding,
    },
    result_rules::{RecoveryIdentity, RecoveryPublication},
};
use vstd::prelude::*;

verus! {
    fn exact_receipt_source() {
        proof { reveal_strlit("recovery"); reveal_strlit("recovery:step:2"); reveal_strlit("incarnation"); reveal_strlit("foreign"); }
        let exact = recovery_receipt_source_matches("incarnation", "recovery:step:2", "incarnation", "recovery:step:2");
        assert(exact);
        let foreign = recovery_receipt_source_matches("foreign", "recovery:step:2", "incarnation", "recovery:step:2");
        assert(!foreign);
        let initial = recovery_receipt_source_matches("incarnation", "recovery", "incarnation", "recovery:step:2");
        assert(!initial); // checks recovery_receipt_source_rule with receipt_binding_client::exact_receipt_source in recovery_receipt_binding::source_requires_the_original_incarnation_and_step
    }

    fn admission_receipt_records_no_events() {
        let admitted = RecoveryPublication {
            expected_revision: 11, result_revision: 12, expected_seq: 40, last_seq: 40,
            appended_at: "accepted",
        };
        let latest = RecoveryPublication {
            expected_revision: 12, result_revision: 13, expected_seq: 40, last_seq: 41,
            appended_at: "completed",
        };
        let retained = ResultPosition { revision: 13, sequence: 41 };
        let current = ResultPosition { revision: 13, sequence: 42 };
        let valid = recovery_receipt_lineage_matches(admitted, latest, 40, retained, current);
        assert(valid);
        let appended = RecoveryPublication { expected_seq: 39, ..admitted };
        let changed = recovery_receipt_lineage_matches(appended, latest, 40, retained, current);
        assert(!changed); // checks recovery_receipt_lineage_rule with receipt_binding_client::admission_receipt_records_no_events in recovery_receipt_binding::admission_and_latest_receipts_bind_the_recovery_position
    }

    fn a_receipt_needs_its_agent_its_step_and_its_position() {
        proof { reveal_strlit("agent"); reveal_strlit("other"); reveal_strlit("step"); }
        let admitted = RecoveryPublication { expected_revision: 11, result_revision: 12, expected_seq: 40, last_seq: 40, appended_at: "accepted" };
        let latest = RecoveryPublication { expected_revision: 12, result_revision: 13, expected_seq: 40, last_seq: 41, appended_at: "completed" };
        let named = RecoveryIdentity { agent: "agent", key: "key", fingerprint: "print" };
        let position = ResultPosition { revision: 13, sequence: 41 };
        let binding = RecoveryBinding { agent: named, request: named, incarnation: ("life", "life"), key: ("step", "step"), admitted, latest, failure_seq: 40, retained: position, current: position };
        let all = recovery_receipt_bound(&binding);
        let agent = recovery_receipt_bound(&RecoveryBinding { agent: RecoveryIdentity { agent: "other", ..named }, ..binding });
        let step = recovery_receipt_bound(&RecoveryBinding { key: ("other", "step"), ..binding });
        let moved = recovery_receipt_bound(&RecoveryBinding { failure_seq: 39, ..binding });
        assert("step"@.len() != "other"@.len());
        assert("agent"@[0] != "other"@[0]);
        assert(all && !agent && !step && !moved); // checks recovery_receipt_bound_rule with receipt_binding_client::a_receipt_needs_its_agent_its_step_and_its_position in recovery_receipt_binding::a_receipt_needs_its_agent_its_step_and_its_position
    }

    fn a_digest_is_asked_for_only_at_the_retained_position() {
        let same = recovery_digest_kept(true, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(true) { Ok(true) });
        let changed = recovery_digest_kept(true, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(false) { Ok(false) });
        let broken = recovery_digest_kept(true, || -> (r: Result<bool, u8>) ensures r == Err::<bool, u8>(3) { Err(3) });
        let later = recovery_digest_kept(false, || -> (r: Result<bool, u8>) ensures r == Ok::<bool, u8>(false) { Ok(false) });
        let unread = recovery_digest_kept(false, || -> (r: Result<bool, u8>) ensures r == Err::<bool, u8>(3) { Err(3) });
        assert(same == Ok::<bool, u8>(true) && changed == Ok::<bool, u8>(false) && broken == Err::<bool, u8>(3) && later == Ok::<bool, u8>(true) && unread == Ok::<bool, u8>(true)); // checks recovery_digest_kept_rule with receipt_binding_client::a_digest_is_asked_for_only_at_the_retained_position in recovery_receipt_binding::a_digest_is_asked_for_only_at_the_retained_position
    }

    fn a_vague_digest_is_no_answer() {
        use cma_core_store::agent_capacity_recovery::receipt_binding::single_digest_answer;
        let vague = || -> (r: Result<bool, u8>) ensures r is Ok || r is Err { Ok(true) };
        assert(vague.ensures((), Ok::<bool, u8>(true)) && vague.ensures((), Ok::<bool, u8>(false)));
        assert(!single_digest_answer(vague));
        let unread = recovery_digest_kept(false, vague);
        assert(unread == Ok::<bool, u8>(true));
    }

    /// The same position with the same digest has one answer, an error included.
    proof fn a_kept_digest_has_one_answer<E, F: FnOnce() -> Result<bool, E>>(
        retained: bool, digest: F, one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            retained ==> cma_core_store::agent_capacity_recovery::receipt_binding::single_digest_answer(digest),
            cma_core_store::agent_capacity_recovery::receipt_binding::recovery_digest_kept_rule(retained, digest, one),
            cma_core_store::agent_capacity_recovery::receipt_binding::recovery_digest_kept_rule(retained, digest, other),
        ensures
            one == other,
    {
    }
}
