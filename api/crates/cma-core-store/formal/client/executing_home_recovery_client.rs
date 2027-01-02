use cma_core_store::stored_value::rules::StoredValue;
use cma_core_store::sandbox_storage::executing_home_recovery::rules::{
    claim_guard_matches, initial_home_read, next_recovery_admission_generation,
    readable_home_record, recover_guarded_pool, recovery_agent_generations, select_home_record,
    ClaimGuardIdentity, HomeRecord, RecoveryAgentConflict, RecoveryOperation, RecoveryPhase,
};
use cma_core_store::sandbox_storage::executing_home_recovery::rules::{
    recovery_generation_published, recovery_required_generation, MissingRecoveryGeneration,
};
use cma_core_store::sandbox_storage::executing_home_recovery::rules::{
    recovery_legacy_event_published, LegacyPublication,
};
use cma_core_store::sandbox_storage::executing_home_recovery::rules::{captured_agent_answers, recovery_agent_generations_rule};
use vstd::prelude::*;

verus! {
    pub fn linked_recovery_legacy_publication(required: u64, recorded: u64) {
        let opened = recovery_legacy_event_published(Some(required), LegacyPublication::Opened(recorded));
        let retired = recovery_legacy_event_published(Some(required), LegacyPublication::Retired(recorded));
        let missing = recovery_legacy_event_published(None, LegacyPublication::Retired(8));
        let unrelated = recovery_legacy_event_published(Some(0), LegacyPublication::Other);
        let exact = recovery_legacy_event_published(Some(7), LegacyPublication::Opened(7));
        let earlier = recovery_legacy_event_published(Some(7), LegacyPublication::Retired(6));
        assert(opened == (recorded >= required) && retired == opened && !missing && !unrelated && exact && !earlier); // checks recovery_legacy_publication_rule with executing_home_recovery_client::linked_recovery_legacy_publication in executing_home_recovery::legacy_publication_requires_the_exact_event_kind_and_generation
    }

    pub fn linked_recovery_required_generation(required: bool, generation: Option<u64>) {
        let actual = recovery_required_generation(required, generation);
        let missing = recovery_required_generation(true, None);
        let retained = recovery_required_generation(false, None);
        let present = recovery_required_generation(true, Some(57));
        let ghost exact = (required && generation is None ==> actual == Err(MissingRecoveryGeneration))
            && ((!required || generation is Some) ==> actual == Ok(generation))
            && missing == Err(MissingRecoveryGeneration) && retained == Ok(None) && present == Ok(Some(57));
        assert(exact); // checks recovery_required_generation_rule with executing_home_recovery_client::linked_recovery_required_generation in executing_home_recovery::unpublished_recovery_checks_both_original_publication_marks
    }

    pub fn linked_recovery_generation_publication(required: bool, target: u64, opened: u64, retired: u64) {
        let actual = recovery_generation_published(required, Some(target), opened, retired);
        let older = recovery_generation_published(true, Some(7), 6, 5);
        let opened_exact = recovery_generation_published(true, Some(7), 7, 5);
        let retired_exact = recovery_generation_published(true, Some(7), 6, 7);
        let retained = recovery_generation_published(false, Some(7), 8, 9);
        let missing = recovery_generation_published(true, None, u64::MAX, u64::MAX);
        let ghost exact = actual == (required && (opened >= target || retired >= target))
            && !older && opened_exact && retired_exact && !retained && !missing;
        assert(exact); // checks recovery_generation_publication_rule with executing_home_recovery_client::linked_recovery_generation_publication in executing_home_recovery::unpublished_recovery_checks_both_original_publication_marks
    }

    pub fn linked_recovery_agent_generations(captured: u32, expected: u32, opened: u64, retired: u64) {
        let actual = recovery_agent_generations(Some((&captured, opened, retired)), &expected,
            |a: &u32, b: &u32| -> (equal: bool) ensures equal == (*a == *b), { *a == *b });
        let exact = recovery_agent_generations(Some((&7u32, 11, 12)), &7u32,
            |a: &u32, b: &u32| -> (equal: bool) ensures equal == (*a == *b), { *a == *b });
        let foreign = recovery_agent_generations(Some((&8u32, 11, 12)), &7u32,
            |a: &u32, b: &u32| -> (equal: bool) ensures equal == (*a == *b), { *a == *b });
        let missing = recovery_agent_generations(None, &7u32,
            |_: &u32, _: &u32| -> bool requires false, { false });
        let ghost result = (captured == expected ==> actual == Ok(Some((opened, retired))))
            && (captured != expected ==> actual == Err(RecoveryAgentConflict))
            && exact == Ok(Some((11, 12))) && foreign == Err(RecoveryAgentConflict) && missing == Ok(None);
        assert(result); // checks recovery_agent_generations_rule with executing_home_recovery_client::linked_recovery_agent_generations in executing_home_recovery::recovery_evidence_requires_the_exact_captured_agent
    }

    pub fn linked_recovery_admission_generation(high_water: u64) {
        let next = next_recovery_admission_generation(high_water);
        let first = next_recovery_admission_generation(0);
        let last = next_recovery_admission_generation(u64::MAX - 1);
        let overflow = next_recovery_admission_generation(u64::MAX);
        let ghost exact = (high_water < u64::MAX ==> (next matches Some(generation) && generation as int == high_water as int + 1))
            && (high_water == u64::MAX ==> next is None)
            && first == Some(1) && last == Some(u64::MAX) && overflow is None;
        assert(exact); // checks recovery_admission_generation_rule with executing_home_recovery_client::linked_recovery_admission_generation in executing_home_recovery::recovery_admission_requires_the_exact_generation_successor
    }

    pub fn linked_create_claim_guard(guard: ClaimGuardIdentity<'_>, operation: ClaimGuardIdentity<'_>) {
        let guard_id = guard.operation_id;
        let guard_origin = guard.origin_fence;
        let operation_id = operation.operation_id;
        let operation_origin = operation.origin_fence;
        let accepted = claim_guard_matches(guard, operation);
        let exact = claim_guard_matches(
            ClaimGuardIdentity { operation_id: "provision", origin_fence: 4, runtime_generation: 7, claim_key: "claim" },
            ClaimGuardIdentity { operation_id: "provision", origin_fence: 4, runtime_generation: 7, claim_key: "claim" },
        );
        let foreign = claim_guard_matches(
            ClaimGuardIdentity { operation_id: "provision", origin_fence: 3, runtime_generation: 7, claim_key: "claim" },
            ClaimGuardIdentity { operation_id: "provision", origin_fence: 4, runtime_generation: 7, claim_key: "claim" },
        );
        assert((accepted ==> guard_id@ == operation_id@ && guard_origin == operation_origin) && exact && !foreign); // checks claim_guard_identity_rule with executing_home_recovery_client::linked_create_claim_guard in executing_home_recovery::create_claim_guard_requires_original_identity
    }

    pub fn linked_initial_home_read(operation: RecoveryOperation, phase: RecoveryPhase) {
        let admitted = initial_home_read(operation, phase);
        let provision = initial_home_read(RecoveryOperation::Provision, RecoveryPhase::Executing);
        let parked = initial_home_read(RecoveryOperation::Provision, RecoveryPhase::Other);
        let other = initial_home_read(RecoveryOperation::Other, RecoveryPhase::Executing);
        assert((admitted ==> (operation is Provision) && (phase is Executing)) && provision && !parked && !other); // checks initial_home_read_rule with executing_home_recovery_client::linked_initial_home_read in executing_home_recovery::only_executing_provision_recovers_the_initial_home
    }

    pub fn linked_home_record(detached: Option<&u64>, guard: Option<&u64>) {
        let observed = select_home_record(detached, guard);
        let both = select_home_record(Some(&17u64), Some(&29u64));
        let guard_only = select_home_record(None, Some(&29u64));
        let empty = select_home_record::<u64>(None, None);
        let ghost literal =
            (&observed matches HomeRecord::Guard(row) ==> (detached is None) && guard == Some(*row))
            && (&both matches HomeRecord::Detached(row) && **row == 17)
            && (&guard_only matches HomeRecord::Guard(row) && **row == 29)
            && (empty is Missing);
        assert(literal); // checks home_record_rule with executing_home_recovery_client::linked_home_record in executing_home_recovery::retained_detached_record_wins_before_any_pool_decode
    }

    pub fn linked_readable_home_record() {
        let both = readable_home_record(StoredValue::Present(&17u64), StoredValue::Malformed);
        let guard = readable_home_record(StoredValue::Absent, StoredValue::Present(&29u64));
        let missing = readable_home_record::<u64>(StoredValue::Absent, StoredValue::Absent);
        let detached = readable_home_record(StoredValue::Malformed, StoredValue::Present(&29u64));
        let unread = readable_home_record::<u64>(StoredValue::Absent, StoredValue::Malformed);
        let ghost found = (&both matches Ok(HomeRecord::Detached(row)) && **row == 17) && (&guard matches Ok(HomeRecord::Guard(row)) && **row == 29);
        assert(found && (&missing matches Ok(HomeRecord::Missing)) && detached is Err && unread is Err); // checks readable_home_record_rule with executing_home_recovery_client::linked_readable_home_record in executing_home_recovery::a_home_record_that_cannot_be_read_is_corrupt
    }

    pub fn linked_guarded_pool(qualified: bool, pool: u64) {
        let candidate = recover_guarded_pool(qualified, pool);
        let exact = recover_guarded_pool(true, 29u64);
        let refused = recover_guarded_pool(false, 29u64);
        assert((candidate matches Some(value) ==> qualified && value == pool) && exact == Some(29) && (refused is None)); // checks guarded_pool_rule with executing_home_recovery_client::linked_guarded_pool in executing_home_recovery::pool_recovery_returns_the_exact_guarded_pool
    }

    /// The same captured Agent has one result.
    proof fn captured_generations_have_one_result<T, F: FnOnce(&T, &T) -> bool>(
        source: Option<(&T, u64, u64)>, agent: &T, same_agent: F, one: Result<Option<(u64, u64)>, RecoveryAgentConflict>, other: Result<Option<(u64, u64)>, RecoveryAgentConflict>,
    )
        requires
            captured_agent_answers(source, agent, same_agent),
            recovery_agent_generations_rule(source, agent, same_agent, one),
            recovery_agent_generations_rule(source, agent, same_agent, other),
        ensures
            one == other,
    {
    }
}
