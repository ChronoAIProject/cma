use cma_operation_runner::fenced_timeout::revive_rules::{revive_predecessor_custody_result, revive_publication_credential_result};
use cma_operation_runner::fenced_timeout::revive_rules::revive_credential_comparison_one_answer;
use cma_operation_runner::fenced_timeout::revive_rules::revive_predecessor_custody_one_answer;
use cma_operation_runner::fenced_timeout::{
    revive_rules::{
        forward_publication, revive_boot_allowed, revive_continues_image_update,
        revive_inspection_matches, revive_inspection_route, revive_rollback_publication, ReviveRollbackBinding,
        ReviveRollbackParent, ReviveRollbackPublication, ReviveRollbackSource,
        resume_needs_stopped_predecessor, revive_needs_dispatch_read, revive_original_stop, revive_renewal_matches, revive_replacement_step,
        revive_publication_credential_matches,
        revive_predecessor_custody, revive_predecessor_inspection, revive_stopped_predecessor_matches,
        revive_resume_fence, revive_resume_read, revive_resume_route, revive_rollback_claim,
        revive_rollback_lookup, ReviveBoot, ReviveInspection, ReviveInspectionRoute, ReviveOriginalStop,
        ReviveReplacementObservation, ReviveReplacementStep, ReviveResumeFence, ReviveResumeRead,
        ReviveResumeRoute, ReviveRollbackAction, ReviveRollbackClaim,
    },
    Confirmed, OperationResource,
};
use cma_sandbox_contract::runtime::RuntimeLifecycle;
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::SandboxStatus,
};
use vstd::prelude::*;

verus! {

pub fn revive_publication_keeps_the_original_image(image: &str) {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_active_source;

    let admitted = revive_active_source(SandboxStatus::Reviving, Some(("runtime", image)), "runtime", (8, 8), Some(1), false);
    let changed = revive_active_source(SandboxStatus::Reviving, Some(("runtime", image)), "runtime", (8, 9), Some(1), false);
    let pending = revive_active_source(SandboxStatus::Reviving, Some(("runtime", image)), "runtime", (8, 8), Some(1), true);
    let absent = revive_active_source(SandboxStatus::Reviving, None, "runtime", (8, 8), Some(1), false);
    assert(admitted == Some(image) && changed is None && pending is None && absent is None); // checks revive_active_source_rule with revive_client::revive_publication_keeps_the_original_image in fenced_timeout::retained_revive::revive_active_publication_refuses_every_changed_source
}

pub fn revive_start_prioritizes_custody_then_source_and_home(binding: u64, home: u64, lease: u64) {
    use cma_operation_runner::fenced_timeout::revive_rules::{revive_start_source, ReviveStartRefusal};
    use cma_sandbox_domain::lease::MajorOpKind;

    proof! { reveal_strlit("image"); reveal_strlit("other"); }
    let original = Some(("image", binding));
    let held = Some((MajorOpKind::ReviveSandbox, lease));
    let accepted = revive_start_source(SandboxStatus::Reviving, ("a", "a"), (8, 8, 8), false, "image", original, Some(home), held);
    let stale = revive_start_source(SandboxStatus::Reviving, ("a", "a"), (8, 8, 9), false, "other", original, None::<u64>, held);
    let wrong_image = revive_start_source(SandboxStatus::Reviving, ("a", "a"), (8, 8, 8), false, "other", original, None::<u64>, held);
    let missing_home = revive_start_source(SandboxStatus::Reviving, ("a", "a"), (8, 8, 8), false, "image", original, None::<u64>, None::<(MajorOpKind, u64)>);
    let ghost exact = accepted == Ok((binding, home, lease)) && stale == Err(ReviveStartRefusal::CustodyLost)
        && wrong_image == Err(ReviveStartRefusal::ChangedImage) && missing_home == Err(ReviveStartRefusal::MissingHome);
    assert(exact); // checks revive_start_source_rule with revive_client::revive_start_prioritizes_custody_then_source_and_home in fenced_timeout::retained_revive::revive_start_refuses_in_original_order
}

pub fn revive_start_preserves_home_error_before_generation(error: u64) {
    use cma_operation_runner::fenced_timeout::revive_rules::{qualify_revive_start_admission, ReviveStartAdmissionError};

    proof! { reveal_strlit("image"); }
    let foreign_home = qualify_revive_start_admission(Err(error), "image", 8, 8);
    let equal = qualify_revive_start_admission(Ok::<(), u64>(()), "image", 8, 8);
    let newer = qualify_revive_start_admission(Ok::<(), u64>(()), "image", 9, 8);
    assert(foreign_home == Err(ReviveStartAdmissionError::Home(error)) && equal == Err(ReviveStartAdmissionError::ChangedAdmission) && newer is Ok); // checks revive_start_admission_rule with revive_client::revive_start_preserves_home_error_before_generation in fenced_timeout::retained_revive::revive_start_refuses_in_original_order
}

pub fn revive_parent_requires_exact_lease_and_new_boot(
    lease: &cma_sandbox_domain::lease::ActiveOpLease,
    renewed: &cma_sandbox_domain::lease::ActiveOpLease,
    prior: &cma_sandbox_domain::runtime_binding::RuntimeBinding,
    binding: &cma_sandbox_domain::runtime_binding::RuntimeBinding,
    repeated_boot: &cma_sandbox_domain::runtime_binding::RuntimeBinding,
)
    requires
        cma_sandbox_domain::lease::lease_facts(lease).1 is ReviveSandbox,
        cma_sandbox_domain::lease::lease_facts(lease).7 is Executing,
        prior.provision_generation == Some(7),
        binding.provision_generation == Some(8),
        binding.runtime_id@ == prior.runtime_id@,
        binding.runtime_version@ == prior.runtime_version@,
        binding.boot_id is Some,
        cma_sandbox_domain::runtime_binding::runtime_boot_id_shape_rule(binding, true),
        cma_runtime_wire::provider_finality::provider_finality_identifier_rule(binding.runtime_id@),
        cma_runtime_wire::provider_finality::provider_finality_identifier_rule(binding.runtime_version@),
        cma_sandbox_domain::runtime_binding::exact_runtime_binding_fields(binding).0
            != cma_sandbox_domain::runtime_binding::exact_runtime_binding_fields(prior).0,
        cma_sandbox_domain::lease::lease_renews_rule(lease, renewed, true),
        cma_sandbox_domain::lease::lease_facts(renewed).5 > cma_sandbox_domain::lease::lease_facts(lease).5,
        repeated_boot.provision_generation == binding.provision_generation,
        repeated_boot.runtime_id@ == binding.runtime_id@,
        repeated_boot.runtime_version@ == binding.runtime_version@,
        cma_sandbox_domain::runtime_binding::exact_runtime_binding_fields(repeated_boot).0
            == cma_sandbox_domain::runtime_binding::exact_runtime_binding_fields(prior).0,
{
    use cma_operation_runner::fenced_timeout::revive_rules::{revive_active_parent_matches, ReviveActiveParent};

    let parent = ReviveActiveParent::<u64> {
        status: SandboxStatus::Reviving, lease: Some(lease), home_resume_pause: Some(None),
        suspended: Some(prior), generation: 8, scope_floor: Some(10), last_grant_floor: Some(12), credential_generation: Some(11),
    };
    let accepted = revive_active_parent_matches(ReviveActiveParent { ..parent }, lease, binding, (Some(7), Some(7)));
    let stale_lease = revive_active_parent_matches(ReviveActiveParent { lease: None, ..parent }, lease, binding, (Some(7), Some(7)));
    let early_time = revive_active_parent_matches(ReviveActiveParent { ..parent }, lease, binding, (Some(6), Some(7)));
    let floor_equal = revive_active_parent_matches(ReviveActiveParent { credential_generation: Some(10), ..parent }, lease, binding, (Some(7), Some(7)));
    let grant_floor = revive_active_parent_matches(ReviveActiveParent { scope_floor: None, ..parent }, lease, binding, (Some(7), Some(7)));
    let zero_floor = revive_active_parent_matches(ReviveActiveParent { scope_floor: Some(0), credential_generation: None, ..parent }, lease, binding, (Some(7), Some(7)));
    let later_request = revive_active_parent_matches(ReviveActiveParent { ..parent }, renewed, binding, (Some(7), Some(7)));
    let later_stored = revive_active_parent_matches(ReviveActiveParent { lease: Some(renewed), ..parent }, lease, binding, (Some(7), Some(7)));
    let reused = revive_active_parent_matches(ReviveActiveParent { ..parent }, lease, repeated_boot, (Some(7), Some(7)));
    let ghost exact = accepted && !stale_lease && !early_time && !floor_equal
        && !grant_floor && zero_floor && !later_request && !later_stored && !reused;
    assert(exact); // checks revive_active_parent_rule with revive_client::revive_parent_requires_exact_lease_and_new_boot in fenced_timeout::retained_revive::revive_active_parent_binds_the_lease_and_successor
}

pub fn service_scope_keeps_its_explicit_zero_floor(grant: u64) {
    use cma_operation_runner::fenced_timeout::revive_rules::service_access_floor;

    let overridden = service_access_floor(Some(0), Some(grant));
    let inherited = service_access_floor(None, Some(grant));
    let absent = service_access_floor(None, None);
    assert(overridden == 0 && inherited == grant && absent == 0); // checks service_access_floor_rule with revive_client::service_scope_keeps_its_explicit_zero_floor in fenced_timeout::retained_revive::revive_active_parent_binds_the_lease_and_successor
}

pub fn revive_publication_observes_only_the_reached_callbacks() {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_guarded_publication;

    let conflict = revive_guarded_publication(
        false, 1u64,
        || -> (answer: Result<u64, u64>) ensures answer == Ok(11) { Ok(11) },
        |verified: u64| -> (answer: Result<u64, u64>) ensures answer == Ok(verified) { Ok(verified) },
    );
    let refused = revive_guarded_publication(
        true, 1u64,
        || -> (answer: Result<u64, u64>) ensures answer == Err(2) { Err(2) },
        |verified: u64| -> (answer: Result<u64, u64>) ensures answer == Ok(verified) { Ok(verified) },
    );
    let prepared = revive_guarded_publication(
        true, 1u64,
        || -> (answer: Result<u64, u64>) ensures answer == Ok(11) { Ok(11) },
        |verified: u64| -> (answer: Result<u64, u64>) ensures answer == Ok(verified) { Ok(verified) },
    );
    assert(conflict == Err(1) && refused == Err(2) && prepared == Ok(11)); // checks revive_guarded_publication_rule with revive_client::revive_publication_observes_only_the_reached_callbacks in fenced_timeout::retained_revive::revive_publication_prepares_only_the_original_verified_receipt
}

pub fn revive_rollback_allocation_compares_the_actual_fence(
    recorded: &cma_operation_runner::fenced_timeout::OperationContext,
    foreign: &cma_operation_runner::fenced_timeout::OperationContext,
    changed_claim: &cma_operation_runner::fenced_timeout::OperationContext,
    changed_controller: &cma_operation_runner::fenced_timeout::OperationContext,
)
    requires
        recorded.quiescence_target is Allocation,
        cma_sandbox_domain::lease::lease_facts(&recorded.lease).2
            != cma_sandbox_domain::lease::lease_facts(&foreign.lease).2,
        recorded.sandbox_id.0@ == changed_claim.sandbox_id.0@,
        recorded.sandbox_id.0@ == changed_controller.sandbox_id.0@,
        cma_sandbox_domain::lease::lease_facts(&recorded.lease) == cma_sandbox_domain::lease::lease_facts(&changed_claim.lease),
        cma_sandbox_domain::lease::lease_facts(&recorded.lease) == cma_sandbox_domain::lease::lease_facts(&changed_controller.lease),
        revive_one_provider_retagged(recorded, changed_claim, true),
        revive_one_provider_retagged(recorded, changed_controller, false),
{
    use cma_operation_runner::fenced_timeout::revive_rules::revive_rollback_allocation_matches;

    let matched = revive_rollback_allocation_matches(recorded, recorded);
    let changed = revive_rollback_allocation_matches(recorded, foreign);
    let claim_retagged = revive_rollback_allocation_matches(recorded, changed_claim);
    let controller_retagged = revive_rollback_allocation_matches(recorded, changed_controller);
    assert(matched && !changed && !claim_retagged && !controller_retagged); // checks revive_rollback_allocation_rule with revive_client::revive_rollback_allocation_compares_the_actual_fence in fenced_timeout::retained_revive::revive_rollback_allocation_keeps_both_provider_versions
}

pub fn revive_rollback_failure_prefers_missing_proof(proof: u64, timeout: u64, unavailable: u64) {
    use cma_operation_runner::fenced_timeout::{revive_rules::revive_rollback_failure, RollbackCause};

    let stale = revive_rollback_failure(None::<u64>, RollbackCause::CreateCredentialExpiry, (timeout, unavailable), 3u8);
    let refused = revive_rollback_failure(Some(proof), RollbackCause::CreateCredentialExpiry, (timeout, unavailable), 3u8);
    let deadline = revive_rollback_failure(Some(proof), RollbackCause::Deadline, (timeout, unavailable), 3u8);
    let effect = revive_rollback_failure(Some(proof), RollbackCause::EffectRefused, (timeout, unavailable), 3u8);
    assert(stale == Ok(None) && refused == Err(3u8) && deadline == Ok(Some((proof, timeout))) && effect == Ok(Some((proof, unavailable)))); // checks revive_rollback_failure_rule with revive_client::revive_rollback_failure_prefers_missing_proof in fenced_timeout::retained_revive::revive_rollback_failure_selects_the_exact_code_after_proof
}

pub fn retained_receipt_uses_current_fence_and_the_admitted_deadline(
    lease: &cma_sandbox_domain::lease::ActiveOpLease,
    different_fence: &cma_sandbox_domain::lease::ActiveOpLease,
)
    requires
        cma_sandbox_domain::lease::lease_facts(lease).5 > 100,
        cma_sandbox_domain::lease::lease_facts(lease).6 > 100,
        cma_sandbox_domain::lease::lease_facts(lease).2 != cma_sandbox_domain::lease::lease_facts(different_fence).2,
{
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_reopen_custody, RetainedReopenAttempt, RetainedReopenClaim, RetainedReopenRefusal,
        ReviveReceiverIdentity,
    };

    let receiver = ReviveReceiverIdentity { sandbox: "s", generation: 8, home: "home", boot: "boot" };
    let old = RetainedReopenAttempt::UpdateRollback(100);
    let admitted = RetainedReopenClaim { lease, owner_epoch: 3, attempt: old };
    let observed = RetainedReopenClaim { lease, owner_epoch: 3, attempt: old };
    let displaced = RetainedReopenClaim { lease: different_fence, owner_epoch: 9, attempt: RetainedReopenAttempt::Revive };
    let accepted = retained_reopen_custody(admitted, observed, 99, ((2, receiver), Some((2, receiver))));
    let expired = retained_reopen_custody(admitted, observed, 100, ((2, receiver), Some((2, receiver))));
    let stale = retained_reopen_custody(admitted, displaced, 100, ((2, receiver), None));
    let absent = retained_reopen_custody(admitted, observed, 99, ((2, receiver), None));
    let ghost actual_fence = cma_sandbox_domain::lease::lease_facts(different_fence).2;
    let ghost exact = accepted is Ok && expired == Err(RetainedReopenRefusal::LostAuthority)
        && stale == Err(RetainedReopenRefusal::StaleFence(actual_fence)) && absent == Err(RetainedReopenRefusal::LostAuthority);
    assert(exact); // checks retained_reopen_custody_rule with revive_client::retained_receipt_uses_current_fence_and_the_admitted_deadline in fenced_timeout::retained_revive::retained_reopen_custody_preserves_refusal_priority_and_time
}

pub open spec fn revive_one_provider_retagged(
    original: &cma_operation_runner::fenced_timeout::OperationContext,
    observed: &cma_operation_runner::fenced_timeout::OperationContext,
    change_claim: bool,
) -> bool {
    use cma_operation_runner::fenced_timeout::QuiescenceTarget::Allocation;

    original.quiescence_target matches Allocation { allocation_id: old, claim: Some(claim), controller: Some(controller) }
        && observed.quiescence_target matches Allocation { allocation_id: new, claim: Some(new_claim), controller: Some(new_controller) }
        && old@ == new@ && claim.uid@ == new_claim.uid@ && controller.uid@ == new_controller.uid@
        && ((claim.resource_version@ != new_claim.resource_version@) == change_claim)
        && ((controller.resource_version@ != new_controller.resource_version@) == !change_claim)
}

proof fn revive_guarded_publication_has_one_complete_answer<V, M, E, F, G>(
    guarded: bool, conflict: E, verify: F, prepare: G, first: Result<M, E>, second: Result<M, E>,
)
    where F: FnOnce() -> Result<V, E>, G: FnOnce(V) -> Result<M, E>,
    requires
        cma_operation_runner::fenced_timeout::revive_rules::revive_guarded_publication_one_answer(guarded, verify, prepare),
        cma_operation_runner::fenced_timeout::revive_rules::revive_guarded_publication_rule(guarded, conflict, verify, prepare, first),
        cma_operation_runner::fenced_timeout::revive_rules::revive_guarded_publication_rule(guarded, conflict, verify, prepare, second),
    ensures first == second,
{
    if guarded {
        let first_observed = choose|observed: Result<V, E>| verify.ensures((), observed)
            && match observed {
                Ok(verified) => prepare.ensures((verified,), first),
                Err(error) => first == Err(error),
            };
        let second_observed = choose|observed: Result<V, E>| verify.ensures((), observed)
            && match observed {
                Ok(verified) => prepare.ensures((verified,), second),
                Err(error) => second == Err(error),
            };
        assert(first_observed == second_observed);
        if let Ok(verified) = first_observed {
            assert(prepare.ensures((verified,), first));
            assert(prepare.ensures((verified,), second));
        }
    }
}

pub fn revive_publication_installs_exact_renewed_authority(authority: u64) {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_credential_publication, ReviveCredentialPublication,
    };

    proof! { reveal_strlit("a"); reveal_strlit("b"); }
    let kept = revive_credential_publication::<u64>(Some("a"), None, &["a"]);
    let same = revive_credential_publication(Some("a"), Some(("a", authority)), &[]);
    let changed = revive_credential_publication(Some("a"), Some(("b", authority)), &[]);
    let queued = revive_credential_publication(Some("a"), Some(("b", authority)), &["b", "a"]);
    let empty = revive_credential_publication(None, Some(("b", authority)), &[]);
    let ghost exact = kept is Keep && same is Refuse
        && changed == (ReviveCredentialPublication::Install { authority, revoke: Some("a") })
        && queued == (ReviveCredentialPublication::Install { authority, revoke: None })
        && empty == (ReviveCredentialPublication::Install { authority, revoke: None });
    assert(exact); // checks revive_credential_publication_rule with revive_client::revive_publication_installs_exact_renewed_authority in fenced_timeout::retained_revive::revive_active_publication_preserves_credential_revoke_evidence
}

pub fn revive_publication_preserves_exact_event_order(first: &u64, second: &u64, generation: u64) {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_publication_event_prefix, revive_publication_events, RevivePublicationEvent,
    };
    use cma_sandbox_domain::status::AgentStatus;

    let events = revive_publication_events(
        Some(generation),
        &[(second, AgentStatus::Failed), (first, AgentStatus::Ready)],
    );
    let without_renewal = revive_publication_events(None, &[(first, AgentStatus::Ready)]);
    let empty = revive_publication_events::<u64>(None, &[]);
    reveal_with_fuel(revive_publication_event_prefix, 3);
    let ghost exact = events@ =~= seq![
        RevivePublicationEvent::BecameActive,
        RevivePublicationEvent::Revived,
        RevivePublicationEvent::CredentialChanged(generation),
        RevivePublicationEvent::AgentStatusChanged(second, AgentStatus::Failed),
        RevivePublicationEvent::AgentStatusChanged(first, AgentStatus::Ready),
    ] && without_renewal@ =~= seq![
        RevivePublicationEvent::BecameActive,
        RevivePublicationEvent::Revived,
        RevivePublicationEvent::AgentStatusChanged(first, AgentStatus::Ready),
    ] && empty@ =~= seq![RevivePublicationEvent::BecameActive, RevivePublicationEvent::Revived];
    assert(exact); // checks revive_publication_events_rule with revive_client::revive_publication_preserves_exact_event_order in fenced_timeout::retained_revive::revive_publication_orders_events_with_and_without_renewal
}

pub fn revive_publication_keeps_the_distinct_agent_overflows(opened: u64, fault: u64) {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_agent_publication, ReviveAgentPublication, ReviveAgentPublicationState,
    };
    use cma_sandbox_domain::status::AgentStatus;

    let parked = ReviveAgentPublicationState {
        status: AgentStatus::Paused, active_turn: None, has_turn_timeout: false,
        generation: Some(9), revision: 4, sequence: u64::MAX - 1,
    };
    let reopened = revive_agent_publication(parked, 7, Ok::<u64, u64>(opened));
    let failed = revive_agent_publication(parked, 7, Err::<u64, u64>(fault));
    let bad_revision = revive_agent_publication(
        ReviveAgentPublicationState { revision: u64::MAX, ..parked },
        7, Err::<u64, u64>(fault),
    );
    let live = revive_agent_publication(
        ReviveAgentPublicationState { active_turn: Some(1), ..parked },
        7, Ok::<u64, u64>(opened),
    );
    let ghost exact = reopened == (ReviveAgentPublication::Opened { receipt: opened, generation: 10, sequence: None })
        && failed == (ReviveAgentPublication::Fault { receipt: fault, revision: 5, sequence: Some(u64::MAX) })
        && bad_revision is Conflict && live is Conflict;
    assert(exact); // checks revive_agent_publication_rule with revive_client::revive_publication_keeps_the_distinct_agent_overflows in fenced_timeout::retained_revive::revive_agent_publication_preserves_receipt_generation_and_log_tail
}

pub fn revive_publication_checks_the_exact_participant_cursor(sequence: u64, current: u64) {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_participant_matches, ReviveParticipant,
    };

    let planned = ReviveParticipant {
        id: "agent", owner: "owner", workspace: "workspace", worktree: "worktree",
        revision: 2, conversation: Some("conversation"), sequence, generation: Some(8),
    };
    let actual = revive_participant_matches(
        "sandbox", planned, Some(("sandbox", ReviveParticipant { sequence: current, ..planned })),
    );
    proof! { reveal_strlit("sandbox"); reveal_strlit("foreign"); }
    let wrong_parent = revive_participant_matches("sandbox", planned, Some(("foreign", planned)));
    assert((actual <==> sequence == current) && !wrong_parent); // checks revive_participant_matches_rule with revive_client::revive_publication_checks_the_exact_participant_cursor in fenced_timeout::retained_revive::revive_publication_validates_every_participant_position
}

pub fn retained_position_rejects_a_repeated_id_and_changed_conversation() {
    use cma_operation_runner::fenced_timeout::revive_rules::{retained_reopen_position_matches, ReviveParticipant};
    use cma_sandbox_domain::status::AgentStatus;

    proof! { reveal_strlit("agent"); reveal_strlit("recorded"); reveal_strlit("other"); }
    let position = ReviveParticipant {
        id: "agent", owner: "owner", workspace: "workspace", worktree: "worktree",
        revision: 9, conversation: Some("recorded"), sequence: 10, generation: Some(8),
    };
    let accepted = retained_reopen_position_matches(("sandbox", "sandbox"), AgentStatus::Paused, position, ("agent", "recorded"), None);
    let repeated = retained_reopen_position_matches(("sandbox", "sandbox"), AgentStatus::Paused, position, ("agent", "recorded"), Some("agent"));
    let changed = retained_reopen_position_matches(("sandbox", "sandbox"), AgentStatus::Paused, position, ("agent", "other"), None);
    assert(accepted && !repeated && !changed); // checks retained_reopen_position_rule with revive_client::retained_position_rejects_a_repeated_id_and_changed_conversation in fenced_timeout::retained_revive::retained_reopen_position_rejects_duplicate_and_foreign_coordinates
}

pub fn revive_publication_selects_the_first_actual_agent(first: &u64, second: &u64) {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        same_revive_participant_position, select_revive_publication_agent, ReviveParticipant,
    };

    proof! { reveal_strlit("one"); reveal_strlit("other"); }
    let planned = ReviveParticipant {
        id: "one", owner: "owner", workspace: "workspace", worktree: "worktree",
        revision: 2, conversation: Some("conversation"), sequence: 3, generation: Some(8),
    };
    let stale = ReviveParticipant { sequence: 2, ..planned };
    let foreign = ReviveParticipant { id: "other", ..planned };
    let same = same_revive_participant_position(planned, planned);
    let changed = same_revive_participant_position(planned, stale);
    assert(same && !changed); // checks revive_participant_position_rule with revive_client::revive_publication_selects_the_first_actual_agent in fenced_timeout::retained_revive::revive_publication_checks_first_matching_agent_without_fallthrough

    let refused = select_revive_publication_agent(planned, &[(stale, first), (planned, second)]);
    let accepted = select_revive_publication_agent(planned, &[(foreign, first), (planned, second)]);
    let duplicate = select_revive_publication_agent(planned, &[(planned, first), (planned, second)]);
    assert(refused is None && accepted == Some(second) && duplicate == Some(first)); // checks revive_publication_agent_rule with revive_client::revive_publication_selects_the_first_actual_agent in fenced_timeout::retained_revive::revive_publication_checks_first_matching_agent_without_fallthrough
}

pub fn revive_publication_checks_the_final_participant_and_count() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_participant_roster_matches, ReviveParticipant,
    };

    let planned = ReviveParticipant {
        id: "agent", owner: "owner", workspace: "workspace", worktree: "worktree",
        revision: 2, conversation: Some("conversation"), sequence: 7, generation: Some(8),
    };
    let matched = (planned, Some(("sandbox", planned)));
    let found = revive_participant_roster_matches("sandbox", 2, &[matched, matched]);
    let wrong_count = revive_participant_roster_matches("sandbox", 1, &[matched, matched]);
    let missing_last = revive_participant_roster_matches("sandbox", 2, &[matched, (planned, None)]);
    assert(found && !wrong_count && !missing_last); // checks revive_participant_roster_rule with revive_client::revive_publication_checks_the_final_participant_and_count in fenced_timeout::retained_revive::revive_publication_validates_every_participant_position
}

pub fn revive_attachment_preserves_the_whole_agent_order(first: &u64, second: &u64) {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_reopened_roster, revive_reopened_roster_prefix,
    };

    proof! {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("c");
    }
    let attached = revive_reopened_roster(
        &["b", "c", "a", "b"],
        &[("a", Some(first)), ("c", None), ("c", Some(second)), ("b", Some(second))],
    );
    reveal_with_fuel(revive_reopened_roster_prefix, 5);
    assert(attached@ =~= seq![(0usize, second), (2usize, first), (3usize, second)]); // checks revive_reopened_roster_rule with revive_client::revive_attachment_preserves_the_whole_agent_order in fenced_timeout::retained_revive::revive_attachment_keeps_all_reopened_agents_in_the_original_order
}

pub fn revive_attachment_uses_the_first_receipt(first: &u64, second: &u64) {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_reopened_slot;

    proof! {
        reveal_strlit("a");
        reveal_strlit("b");
    }
    let lost = revive_reopened_slot(&[("a", None), ("a", Some(second))], "a");
    let exact = revive_reopened_slot(&[("a", Some(first)), ("a", Some(second))], "a");
    let later = revive_reopened_slot(&[("b", Some(first)), ("a", Some(second))], "a");
    let absent = revive_reopened_slot(&[("b", Some(first))], "a");
    assert(lost is None && exact == Some(first) && later == Some(second) && absent is None); // checks revive_reopened_slot_rule with revive_client::revive_attachment_uses_the_first_receipt in fenced_timeout::retained_revive::revive_attachment_refuses_a_fault_on_the_first_matching_agent
}

pub fn revive_rollback_selects_runtime_before_home(binding: u64, home: u64) {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        select_revive_rollback_source, ReviveRollbackSourceDecision,
    };

    let claim = ReviveRollbackClaim {
        resource: &OperationResource::Sandbox,
        claimed_sandbox: "sandbox", observed_sandbox: "sandbox",
        kind: MajorOpKind::ReviveSandbox, phase: OpExecPhase::FencingRollback,
        status: SandboxStatus::Reviving, generation: 8, high_water: 8,
        operation: "revive", restore: None,
    };
    let selected = select_revive_rollback_source(claim, Some(binding), Some(home));
    let missing = select_revive_rollback_source::<u64, u64>(claim, None, None);
    let no_home = select_revive_rollback_source::<u64, u64>(claim, Some(binding), None);
    let stale = select_revive_rollback_source::<u64, u64>(
        ReviveRollbackClaim { generation: 7, ..claim }, None, None,
    );
    assert(selected == (ReviveRollbackSourceDecision::Stop { binding, home }) // checks revive_rollback_source_result with revive_client::revive_rollback_selects_runtime_before_home in fenced_timeout::retained_revive::revive_rollback_source_preserves_refusal_order
        && missing is MissingRuntime && no_home is MissingHome && stale is Yield);
}

pub fn revive_successor_preserves_wire_refusal(
    error: u8, observed: ReviveBoot<'_>, previous_boot: &str,
)
    requires previous_boot@ != observed.id@,
{
    use cma_operation_runner::fenced_timeout::revive_rules::{
        qualify_revive_successor, ReviveSuccessorRefusal,
    };

    let refused = qualify_revive_successor(Err(error), Some(observed.id), None, observed);
    assert(refused == Err(ReviveSuccessorRefusal::Status(error))); // checks revive_successor_result with revive_client::revive_successor_preserves_wire_refusal in fenced_timeout::retained_revive::revive_status_refusal_precedes_the_successor_boot_check
    let accepted = qualify_revive_successor::<u8>(Ok(()), None, None, observed);
    assert((accepted is Ok) <==> (observed.installation_ready && !observed.restore_pending));
    let old_boot = qualify_revive_successor::<u8>(Ok(()), Some(observed.id), None, observed);
    assert(old_boot == Err(ReviveSuccessorRefusal::Boot));

    let ready = ReviveBoot { id: observed.id, installation_ready: true, restore_pending: false };
    let predecessor = Some(previous_boot);
    let dispatched = Some(ready.id);
    let fresh = qualify_revive_successor::<u8>(Ok(()), predecessor, dispatched, ready);
    let wrong_status = qualify_revive_successor(Err(error), predecessor, dispatched, ready);
    let changed_dispatch = qualify_revive_successor::<u8>(
        Ok(()), predecessor, Some(previous_boot), ready,
    );
    assert(fresh == Ok(()) && wrong_status == Err(ReviveSuccessorRefusal::Status(error))
        && changed_dispatch == Err(ReviveSuccessorRefusal::Boot));
}

pub fn revive_dispatch_requires_the_exact_payload_receiver<'a>(
    observed: cma_operation_runner::fenced_timeout::revive_rules::ReviveReceiverIdentity<'a>,
    planned: Option<cma_operation_runner::fenced_timeout::revive_rules::ReviveReceiverIdentity<'a>>,
) {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_payload_receiver_matches;

    let accepted = revive_payload_receiver_matches(observed, planned);
    let ghost exact = planned matches Some(receiver)
        && observed.sandbox@ == receiver.sandbox@
        && observed.generation == receiver.generation
        && observed.home@ == receiver.home@
        && observed.boot@ == receiver.boot@;
    assert(accepted == exact); // checks revive_payload_receiver_result with revive_client::revive_dispatch_requires_the_exact_payload_receiver in fenced_timeout::retained_revive::revive_dispatch_refuses_missing_or_changed_payload_receiver
}

pub fn revive_publication_checks_every_agent_parent(
    parent: (&str, &str), roster: &[(&str, &str)],
) {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_roster_parent_matches;
    proof! { reveal_strlit("sandbox"); reveal_strlit("owner"); reveal_strlit("foreign"); }
    let actual = revive_roster_parent_matches(parent, roster);
    let exact = ("sandbox", "owner");
    let all = revive_roster_parent_matches(exact, &[exact, exact]);
    let empty = revive_roster_parent_matches(exact, &[]);
    let owner_changed = revive_roster_parent_matches(exact, &[exact, ("sandbox", "foreign")]);
    let sandbox_changed = revive_roster_parent_matches(exact, &[exact, ("foreign", "owner")]);
    let ghost expected = forall|i: int| 0 <= i < roster@.len() ==>
        (#[trigger] roster@[i]).0@ == parent.0@ && roster@[i].1@ == parent.1@;
    assert(actual == expected && all && empty && !owner_changed && !sandbox_changed); // checks revive_roster_parent_rule with revive_client::revive_publication_checks_every_agent_parent in fenced_timeout::retained_revive::revive_publication_refuses_a_foreign_agent_after_a_matching_one
}

pub fn revive_notifies_every_ready_agent_in_publication_order(
    roster: &[cma_sandbox_domain::status::AgentStatus],
) {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_ready_notification_indices, revive_ready_notification_prefix,
    };
    use cma_sandbox_domain::status::AgentStatus;

    let actual = revive_ready_notification_indices(roster);
    let mixed = revive_ready_notification_indices(&[
        AgentStatus::Ready, AgentStatus::Failed, AgentStatus::Ready,
    ]);
    let empty = revive_ready_notification_indices(&[]);
    reveal_with_fuel(revive_ready_notification_prefix, 4);
    let ghost exact = actual@ == revive_ready_notification_prefix(roster@, roster@.len() as int);
    let ghost mixed_exact = mixed@ =~= seq![0usize, 2usize];
    let ghost empty_exact = empty@ =~= Seq::<usize>::empty();
    assert(exact && mixed_exact && empty_exact); // checks revive_ready_notification_rule with revive_client::revive_notifies_every_ready_agent_in_publication_order in fenced_timeout::retained_revive::revive_notification_keeps_ready_indices_in_order
}

pub fn revive_attachment_uses_the_exact_next_conversation_generation(
    previous: Option<u64>, runtime: u64,
) {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_attachment_generation;

    let actual = revive_attachment_generation(previous, runtime);
    let missing = revive_attachment_generation(None, 8);
    let zero = revive_attachment_generation(Some(0), 8);
    let overflow = revive_attachment_generation(Some(u64::MAX), 8);
    let previous_wins = revive_attachment_generation(Some(7), 6);
    let runtime_wins = revive_attachment_generation(Some(7), 9);
    let equal = revive_attachment_generation(Some(7), 8);
    let ghost exact = match previous {
        Some(previous) if previous > 0 && previous < u64::MAX =>
            actual matches Some(generation)
                && generation as int >= previous as int + 1
                && generation >= runtime
                && (generation as int == previous as int + 1 || generation == runtime),
        _ => actual is None,
    };
    assert(exact && missing is None && zero is None && overflow is None && previous_wins == Some(8) && runtime_wins == Some(9) && equal == Some(8)); // checks revive_attachment_generation_rule with revive_client::revive_attachment_uses_the_exact_next_conversation_generation in fenced_timeout::retained_revive::revive_attachment_keeps_the_later_generation
}

pub fn revive_attachment_preserves_the_complete_receiver_identity(
    target: cma_operation_runner::fenced_timeout::revive_rules::ReviveAttachmentTarget,
    observed: cma_operation_runner::fenced_timeout::revive_rules::ReviveAttachment,
) {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_attachment_matches;

    let accepted = revive_attachment_matches(target, observed);
    let ghost expected = target.status is Ready
        && target.agent_parent.0@ == target.sandbox_parent.0@
        && target.agent_parent.1@ == target.sandbox_parent.1@
        && observed.slot@ == target.agent@
        && observed.runtime@ == target.runtime@
        && (target.boot matches Some(boot) && boot@ == observed.boot@)
        && observed.fence > 0 && observed.operation@.len() > 0
        && (target.conversation matches Some(id) && id@ == observed.conversation@)
        && target.generation == Some(target.expected_generation);
    assert(accepted == expected); // checks revive_attachment_identity_rule with revive_client::revive_attachment_preserves_the_complete_receiver_identity in fenced_timeout::retained_revive::revive_attachment_refuses_each_changed_identity_field
}

pub fn revive_roster_finds_only_the_earliest_exact_agent(roster: &[&str], requested: &str) {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_roster_index;

    proof! { reveal_strlit("agent"); reveal_strlit("agent-x"); }
    let found = revive_roster_index(roster, requested);
    let first = revive_roster_index(&["agent"], "agent");
    let repeat = revive_roster_index(&["agent-x", "agent", "agent"], "agent");
    let missing = revive_roster_index(&["agent-x"], "agent");
    let empty = revive_roster_index(&[], "agent");
    let ghost exact = match found {
        Some(i) => i < roster@.len() && roster@[i as int]@ == requested@
            && (forall|j: int| 0 <= j < i ==> (#[trigger] roster@[j])@ != requested@),
        None => forall|j: int| 0 <= j < roster@.len() ==> (#[trigger] roster@[j])@ != requested@,
    };
    assert(exact && first == Some(0) && repeat == Some(1) && missing is None && empty is None); // checks revive_roster_index_rule with revive_client::revive_roster_finds_only_the_earliest_exact_agent in fenced_timeout::retained_revive::revive_roster_lookup_keeps_the_first_exact_agent
}

pub fn revive_publication_requires_attachment_for_exactly_ready_agents(
    status: cma_sandbox_domain::status::AgentStatus, present: bool,
) {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_attachment_presence_matches;
    use cma_sandbox_domain::status::AgentStatus::{Failed, Ready};

    let actual = revive_attachment_presence_matches(status, present);
    let ready_attached = revive_attachment_presence_matches(Ready, true);
    let ready_missing = revive_attachment_presence_matches(Ready, false);
    let failed_attached = revive_attachment_presence_matches(Failed, true);
    let failed_missing = revive_attachment_presence_matches(Failed, false);
    let ghost exact = actual <==> ((status is Ready) == present);
    assert(exact && ready_attached && !ready_missing && !failed_attached && failed_missing); // checks revive_attachment_presence_rule with revive_client::revive_publication_requires_attachment_for_exactly_ready_agents in fenced_timeout::retained_revive::revive_attachment_presence_follows_ready_status
}

pub fn check_revive_predecessor_inspection(
    expected: &str, observed: &str, state: &RuntimeLifecycle, previous: &str, boot: &str,
) {
    let accepted = revive_predecessor_inspection(expected, observed, state, previous, boot);
    let ghost exact = expected@ == observed@ && previous@ != boot@
        && cma_sandbox_contract::runtime::runtime_state_is_running(vstd::utf8::encode_utf8(state.state@));
    assert(accepted <==> exact); // checks revive_predecessor_inspection_result with revive_client::check_revive_predecessor_inspection in fenced_timeout::retained_revive::revive_suspends_only_a_running_replacement_boot
    let same = revive_predecessor_inspection(expected, expected, state, boot, boot);
    assert(!same);
}

pub fn check_revive_stopped_predecessor(
    uid: &str, observed_uid: &str, home: Option<&str>, observed_home: &str,
    generation: u64, observed_generation: u64, image: Option<&str>, observed_image: &str,
    version: &str,
) {
    let accepted = revive_stopped_predecessor_matches(
        (uid, observed_uid), (home, observed_home), (generation, observed_generation),
        (image, observed_image), version,
    );
    let ghost expected = uid@ == observed_uid@
        && (home matches Some(retained) && retained@ == observed_home@)
        && generation == observed_generation
        && (image matches Some(retained) && retained@ == observed_image@)
        && version@.len() > 0;
    assert(accepted <==> expected); // checks revive_stopped_predecessor_result with revive_client::check_revive_stopped_predecessor in fenced_timeout::retained_revive::stopped_predecessor_requires_its_exact_provider_observation
}

pub fn check_revive_predecessor_custody(admission: &u64, stored: &u64, live: bool) {
    let equal = |a: &u64, b: &u64| -> (same: bool) ensures same == (*a == *b) { *a == *b };
    let current = || -> (valid: bool) ensures valid == live { live };
    let allowed = revive_predecessor_custody(admission, Some(stored), equal, current);
    assert(allowed <==> (*admission == *stored && live)); // checks revive_predecessor_custody_result with revive_client::check_revive_predecessor_custody in fenced_timeout::retained_revive::revive_samples_custody_only_on_the_exact_reread
    let unavailable_equality = |_: &u64, _: &u64| -> bool requires false { false };
    let unavailable_custody = || -> bool requires false { false };
    let missing = revive_predecessor_custody(admission, None, unavailable_equality, unavailable_custody);
    assert(!missing);

    let different = |_: &u64, _: &u64| -> (same: bool) ensures !same { false };
    let stale = revive_predecessor_custody(admission, Some(stored), different, unavailable_custody);
    assert(!stale);
}

pub fn check_revive_boot(previous: &str, dispatched: Option<&str>, status: ReviveBoot) {
    let eligible = revive_boot_allowed(Some(previous), dispatched, status);
    assert(eligible ==> status.installation_ready && !status.restore_pending && status.id@ != previous@); // checks revive_boot_result with revive_client::check_revive_boot in fenced_timeout::retained_revive::revive_keeps_the_exact_successor_boot
    assert(eligible && dispatched is Some ==> dispatched->Some_0@ == status.id@);

    let ready = ReviveBoot { id: "new", installation_ready: true, restore_pending: false };
    let fresh = revive_boot_allowed(Some("old"), None, ready);
    let replay = revive_boot_allowed(Some("old"), Some("new"), ready);
    assert(fresh && replay);
    let predecessor = revive_boot_allowed(Some("new"), None, ready);
    let foreign = revive_boot_allowed(Some("old"), Some("other"), ready);
    let restoring = revive_boot_allowed(None, None, ReviveBoot { restore_pending: true, ..ready });
    let missing_installation = revive_boot_allowed(None, None, ReviveBoot { installation_ready: false, ..ready });
    assert(!predecessor && !foreign && !restoring && !missing_installation);
}

pub fn check_revive_dispatch_read(permit: bool, stopped: bool) {
    let read = revive_needs_dispatch_read(permit, stopped);
    assert(permit ==> read); // checks revive_resume_dispatch_read_result with revive_client::check_revive_dispatch_read in fenced_timeout::retained_revive::revive_replays_a_dispatched_boot_without_resuming_again
    assert(!read <==> !permit && stopped);
    let fresh = revive_needs_dispatch_read(false, true);
    let pinned = revive_needs_dispatch_read(true, true);
    let needs_proof = revive_needs_dispatch_read(false, false);
    assert(!fresh && pinned && needs_proof);
}

pub fn check_resume_needs_stopped_predecessor<P>(
    action: cma_sandbox_contract::runtime::RuntimeTransitionAction, saved: Option<&P>,
) {
    use cma_sandbox_contract::runtime::RuntimeTransitionAction::{Resume, Suspend};
    let read = resume_needs_stopped_predecessor(action, saved);
    assert(read <==> (action is Resume && saved is None)); // checks resume_needs_stopped_predecessor_rule with revive_client::check_resume_needs_stopped_predecessor in fenced_timeout::retained_revive::only_fresh_resume_reads_the_stopped_predecessor
    let fresh = resume_needs_stopped_predecessor::<u8>(Resume, None);
    let replay = resume_needs_stopped_predecessor(Resume, Some(&1u8));
    let suspend = resume_needs_stopped_predecessor::<u8>(Suspend, None);
    assert(fresh && !replay && !suspend);
}

pub fn check_revive_resume_read(permit: bool, predecessor: Option<bool>) {
    let replay = revive_resume_read(true, None);
    assert(replay is Dispatch); // checks revive_resume_read_result with revive_client::check_revive_resume_read in fenced_timeout::retained_revive::revive_replays_a_dispatched_boot_without_resuming_again
    let first = revive_resume_read(false, None);
    let stopped = revive_resume_read(false, Some(true));
    let unconfirmed = revive_resume_read(false, Some(false));
    let replay_with_stop = revive_resume_read(true, Some(true));
    assert(first is StoppedPredecessor && stopped is SkipDispatch && unconfirmed is Dispatch && replay_with_stop is Dispatch);

    let next = revive_resume_read(permit, predecessor);
    assert((next is StoppedPredecessor) <==> (!permit && predecessor is None));
    assert((next is Dispatch) <==> (permit || predecessor == Some(false)));
    assert((next is SkipDispatch) <==> (!permit && predecessor == Some(true)));
}

pub fn check_revive_resume_route<D>(dispatch: Option<D>) {
    let known = revive_resume_route(Some(7u64));
    assert(known matches ReviveResumeRoute::Inspect(7u64)); // checks revive_resume_route_result with revive_client::check_revive_resume_route in fenced_timeout::retained_revive::revive_replays_a_dispatched_boot_without_resuming_again
    let missing = revive_resume_route::<u64>(None);
    assert(missing is Resume);

    let ghost observed = dispatch;
    let route = revive_resume_route(dispatch);
    assert(match route {
        ReviveResumeRoute::Inspect(retained) => observed == Some(retained),
        ReviveResumeRoute::Resume => observed is None,
    });
}

pub fn check_revive_inspection_matches(
    retained: &str, dispatched: &str, sandbox: &str, generation: u64,
    inspected: ReviveInspection,
) {
    let admitted = revive_inspection_matches(retained, dispatched, sandbox, generation, inspected);
    assert(admitted ==> inspected.generation == generation); // checks revive_inspection_matches_result with revive_client::check_revive_inspection_matches in fenced_timeout::retained_revive::revive_replay_requires_exact_inspected_runtime
    assert(admitted ==> inspected.running && inspected.handle@ == retained@
        && inspected.handle@ == dispatched@ && inspected.sandbox@ == sandbox@);
    let exact = ReviveInspection {
        handle: "retained", sandbox: "sbx_revive", generation: 8, running: true,
    };
    let admitted = revive_inspection_matches("retained", "retained", "sbx_revive", 8, exact);
    let stale = ReviveInspection { generation: 7, ..exact };
    let refused = revive_inspection_matches("retained", "retained", "sbx_revive", 8, stale);
    assert(admitted && !refused);
}

pub fn check_revive_inspection_route(status: u64) {
    let exact = ReviveInspection {
        handle: "retained", sandbox: "sbx_revive", generation: 8, running: true,
    };
    let embedded = revive_inspection_route("retained", "retained", "sbx_revive", 8, Some((exact, Some(status))));
    assert(embedded == ReviveInspectionRoute::UseObserved(exact.handle, status)); // checks revive_inspection_route_result with revive_client::check_revive_inspection_route in fenced_timeout::retained_revive::revive_replay_selects_status_only_after_inspection_matches

    let missing = revive_inspection_route::<u64>("retained", "retained", "sbx_revive", 8, Some((exact, None)));
    let unobserved = revive_inspection_route::<u64>("retained", "retained", "sbx_revive", 8, None);
    assert(missing == ReviveInspectionRoute::ReadStatus(exact.handle) && unobserved is Unobserved);

    let stale = revive_inspection_route("retained", "retained", "sbx_revive", 9, Some((exact, Some(status))));
    let changed = revive_inspection_route::<u64>("retained", "other", "sbx_revive", 8, Some((exact, None)));
    assert(stale is Refuse && changed is Refuse);
}

pub fn check_revive_resume_fence(fenced: bool) {
    let refused = revive_resume_fence(false);
    assert(refused is Yield); // checks revive_resume_fence_result with revive_client::check_revive_resume_fence in fenced_timeout::retained_revive::revive_rollback_refuses_before_later_provider_effects
    let result = revive_resume_fence(fenced);
    assert((result is VerifyOriginal) <==> fenced);
}

pub fn check_revive_replacement_step(permit: u64) {
    let missing = revive_replacement_step::<u64, ()>(ReviveReplacementObservation::Reservation(None));
    assert(missing is Yield); // checks revive_replacement_step_result with revive_client::check_revive_replacement_step in fenced_timeout::retained_revive::revive_rollback_refuses_before_later_provider_effects
    let already = revive_replacement_step::<u64, ()>(ReviveReplacementObservation::InitialStop(Ok(())));
    let pending = revive_replacement_step::<u64, ()>(ReviveReplacementObservation::InitialStop(Err(())));
    let reserved = revive_replacement_step::<u64, ()>(ReviveReplacementObservation::Reservation(Some(permit)));
    let moved = revive_replacement_step::<u64, ()>(ReviveReplacementObservation::Placement { permit, current: false });
    let authorized = revive_replacement_step::<u64, ()>(ReviveReplacementObservation::Placement { permit, current: true });
    assert(already is AlreadyStopped && pending is ReserveSuspend && moved is Yield);
    assert(reserved == ReviveReplacementStep::CheckPlacement(permit));
    assert(authorized == ReviveReplacementStep::StopReplacement(permit));
}

pub fn check_revive_rollback_lookup<P>(permit: P) {
    let stale = revive_rollback_lookup::<u8>(Confirmed::StaleFence);
    assert(stale is Refused); // checks revive_rollback_lookup_result with revive_client::check_revive_rollback_lookup in fenced_timeout::retained_revive::revive_rollback_requires_physical_absence
    let superseded = revive_rollback_lookup::<u8>(Confirmed::Superseded);
    let verified_absent = revive_rollback_lookup::<u8>(Confirmed::Replayed(None));
    assert(superseded is Refused && verified_absent is VerifyOriginal);
    let ghost original = permit;
    let verified = revive_rollback_lookup(Confirmed::Applied(Some(permit)));
    assert(verified matches ReviveRollbackAction::FenceResume(retained) && retained == original);
}

pub fn check_revive_original_stop<E>(error: E) {
    let ghost received = error;
    let refused = revive_original_stop(false, Err(error));
    assert(refused matches ReviveOriginalStop::Refused(retained) && retained == received); // checks revive_original_stop_result with revive_client::check_revive_original_stop in fenced_timeout::retained_revive::revive_rollback_requires_physical_absence
    let confirmed = revive_original_stop::<u8>(false, Ok(()));
    let prior_resume = revive_original_stop(true, Err(7u8));
    assert(confirmed is Verified && prior_resume is VerifyReplacement);
}

pub fn check_revive_rollback_claim(claim: ReviveRollbackClaim) {
    let ghost generation = claim.generation;
    let ghost high_water = claim.high_water;
    let accepted = revive_rollback_claim(claim);
    assert(accepted ==> generation == high_water); // checks revive_rollback_claim_result with revive_client::check_revive_rollback_claim in fenced_timeout::retained_revive::revive_rollback_checks_the_actual_generation_and_restore
    let fixture = ReviveRollbackClaim {
        resource: &OperationResource::Sandbox,
        claimed_sandbox: "sbx_revive", observed_sandbox: "sbx_revive",
        kind: MajorOpKind::ReviveSandbox, phase: OpExecPhase::FencingRollback,
        status: SandboxStatus::Reviving, generation: 8, high_water: 8,
        operation: "revive-1", restore: None,
    };
    let pending = ReviveRollbackClaim { restore: Some(("other", false)), ..fixture };
    let permitted = revive_rollback_claim(pending);
    assert(!permitted);
    let own = ReviveRollbackClaim { restore: Some(("revive-1", true)), ..fixture };
    let permitted = revive_rollback_claim(own);
    assert(!permitted);
    let older_completed = ReviveRollbackClaim { restore: Some(("other", true)), ..fixture };
    let permitted = revive_rollback_claim(older_completed);
    assert(permitted);
    let foreign = ReviveRollbackClaim { high_water: 9, ..fixture };
    let permitted = revive_rollback_claim(foreign);
    assert(!permitted);
}


pub fn check_forward_publication(before: SandboxStatus, after: SandboxStatus) {
    let selected = forward_publication(before, after);
    let pause = forward_publication(SandboxStatus::Pausing, SandboxStatus::Paused);
    let revive = forward_publication(SandboxStatus::Reviving, SandboxStatus::Active);
    let pause_rollback = forward_publication(SandboxStatus::Pausing, SandboxStatus::Active);
    let revive_rollback = forward_publication(SandboxStatus::Reviving, SandboxStatus::Paused);
    let retry = forward_publication(SandboxStatus::Reviving, SandboxStatus::Reviving);
    assert(((selected matches Some(step) && step is Pause) == (before is Pausing && after is Paused)) && ((selected matches Some(step) && step is Revive) == (before is Reviving && after is Active)) && (pause matches Some(step) && step is Pause) && (revive matches Some(step) && step is Revive) && pause_rollback is None && revive_rollback is None && retry is None); // checks forward_publication_result with revive_client::check_forward_publication in fenced_timeout::retained_revive::only_pause_and_revive_completions_need_forward_write_custody
}


pub fn check_revive_rollback_publication(
    observed: ReviveRollbackParent, confirmed: ReviveRollbackSource, event: Option<u64>,
) {
    let selected = revive_rollback_publication(observed, confirmed, event);
    assert(match selected {
        Some(ReviveRollbackPublication::AdvanceSource(generation)) => {
            generation == confirmed.attempt_generation
                && generation == confirmed.stopped_generation
                && confirmed.binding.generation != Some(generation)
        },
        Some(ReviveRollbackPublication::KeepSource) =>
            confirmed.binding.generation == Some(confirmed.stopped_generation),
        None => true,
    });
    let binding = ReviveRollbackBinding {
        runtime_id: "retained-runtime",
        image: "image:retained",
        boot: Some("retained-boot"),
        generation: Some(7),
        bound_at: "2030-01-01T00:00:00Z",
    };
    let parent = ReviveRollbackParent {
        status: SandboxStatus::Reviving,
        runtime_bound: false,
        updated_at: Some(20),
        binding: Some(binding),
        home: Some("retained-home"),
    };
    let source = ReviveRollbackSource {
        binding,
        home: "retained-home",
        stopped_generation: 7,
        attempt_generation: 9,
    };
    let kept = revive_rollback_publication(parent, source, Some(20));
    let replaced = revive_rollback_publication(
        parent, ReviveRollbackSource { stopped_generation: 9, ..source }, Some(21),
    );
    let foreign = revive_rollback_publication(
        parent, ReviveRollbackSource { stopped_generation: 8, ..source }, Some(21),
    );
    let changed_binding = ReviveRollbackBinding { boot: Some("another-boot"), ..binding };
    let changed_parent = ReviveRollbackParent { binding: Some(changed_binding), ..parent };
    let changed = revive_rollback_publication(changed_parent, source, Some(20));
    let earlier = revive_rollback_publication(parent, source, Some(19));
    proof { reveal_strlit("retained-boot"); reveal_strlit("another-boot"); }
    assert((kept matches Some(ReviveRollbackPublication::KeepSource)) && (replaced matches Some(ReviveRollbackPublication::AdvanceSource(9))) && foreign is None && changed is None && earlier is None); // checks revive_rollback_publication_result with revive_client::check_revive_rollback_publication in fenced_timeout::retained_revive::rollback_publication_rechecks_the_exact_retained_parent
}


pub fn check_revive_publication_credential(
    stored: &u64, prepared: &u64, renewal: Option<u64>, dispatched: Option<u64>,
) {
    let allowed = revive_publication_credential_matches(
        stored, prepared, renewal, dispatched,
        |left: &u64, right: &u64| -> (same: bool) ensures same == (*left == *right) { *left == *right },
    );
    assert(allowed <==> (*stored == *prepared && renewal == dispatched)); // checks revive_publication_credential_result with revive_client::check_revive_publication_credential in fenced_timeout::retained_revive::revive_requires_both_the_original_credential_and_its_renewal
}

pub fn check_revive_renewal(generation: u64) {
    let exact = revive_renewal_matches(Some(generation), Some(generation));
    let absent = revive_renewal_matches(None, None);
    let missing = revive_renewal_matches(Some(generation), None);
    let extra = revive_renewal_matches(None, Some(generation));
    let replaced = revive_renewal_matches(Some(7), Some(8));
    assert(exact && absent && !missing && !extra && !replaced); // checks revive_renewal_result with revive_client::check_revive_renewal in fenced_timeout::retained_revive::revive_publication_requires_the_exact_credential_renewal
}

pub fn check_revive_image_update_followup(published: Confirmed<()>, pending_update: Option<bool>) {
    let follow = revive_continues_image_update(published, pending_update);
    assert(pending_update == Some(false) ==> !follow); // checks revive_image_update_followup_result with revive_client::check_revive_image_update_followup in fenced_timeout::retained_revive::revive_checks_followup_after_confirmed_publication
    assert(follow ==> published is Applied || published is Replayed);
    let fresh = revive_continues_image_update(Confirmed::Applied(()), Some(true));
    let skipped_build = revive_continues_image_update(Confirmed::Replayed(()), None);
    let no_update = revive_continues_image_update(Confirmed::Applied(()), Some(false));
    let lost = revive_continues_image_update(Confirmed::StaleFence, Some(true));
    let replaced = revive_continues_image_update(Confirmed::Superseded, None);
    assert(fresh && skipped_build && !no_update && !lost && !replaced);
}


/// The same inputs have one answer.
proof fn revive_predecessor_custody_has_one_answer<'a, T, E: Fn(&'a T, &'a T) -> bool, C: Fn() -> bool>(
    admission: &'a T, reread: Option<&'a T>, equal: E, current: C, one: bool, other: bool,
)
    requires
        revive_predecessor_custody_one_answer(admission, reread, equal, current),
        revive_predecessor_custody_result(admission, reread, equal, current, one),
        revive_predecessor_custody_result(admission, reread, equal, current, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn revive_publication_credential_matches_has_one_answer<'a, C, F: FnOnce(&'a C, &'a C) -> bool>(
    stored: &'a C, prepared: &'a C, renewal: Option<u64>, dispatched: Option<u64>, same: F, one: bool, other: bool,
)
    requires
        revive_credential_comparison_one_answer(stored, prepared, same),
        revive_publication_credential_result(stored, prepared, renewal, dispatched, same, one),
        revive_publication_credential_result(stored, prepared, renewal, dispatched, same, other),
    ensures
        one == other,
{
}

pub fn check_revive_predecessor_reservation_boot<'a>(
    kind: MajorOpKind, sandbox: &[u8], operation: &[u8], revision: u64,
    boot: Option<&'a str>, live: bool,
) {
    let current = || -> (valid: bool) ensures valid == live { live };
    let result = cma_operation_runner::fenced_timeout::revive_rules::revive_predecessor_reservation_boot(
        kind, sandbox, operation, revision, boot, current,
    );
    let ghost same_operation = cma_sandbox_domain::lease::runtime_loss::runtime_loss_revive_result(
        kind, sandbox@, operation@, revision, true,
    );
    assert(result == if same_operation && live { boot } else { None }); // checks revive_predecessor_reservation_boot_result with revive_client::check_revive_predecessor_reservation_boot in fenced_timeout::retained_revive::revive_samples_custody_before_reserving_the_predecessor_stop

    let unavailable = || -> bool requires false { false };
    let refused = cma_operation_runner::fenced_timeout::revive_rules::revive_predecessor_reservation_boot(
        MajorOpKind::PauseSandbox, sandbox, operation, revision, boot, unavailable,
    );
    assert(refused is None);
}

proof fn revive_predecessor_reservation_boot_has_one_answer<'a, C: Fn() -> bool>(
    kind: MajorOpKind, sandbox: Seq<u8>, operation: Seq<u8>, revision: u64,
    boot: Option<&'a str>, current: C, one: Option<&'a str>, other: Option<&'a str>,
)
    requires
        cma_operation_runner::fenced_timeout::revive_rules::revive_predecessor_reservation_one_answer(
            kind, sandbox, operation, revision, current),
        cma_operation_runner::fenced_timeout::revive_rules::revive_predecessor_reservation_boot_result(
            kind, sandbox, operation, revision, boot, current, one),
        cma_operation_runner::fenced_timeout::revive_rules::revive_predecessor_reservation_boot_result(
            kind, sandbox, operation, revision, boot, current, other),
    ensures one == other,
{
}


pub fn check_revive_predecessor_controller(permit: &str, retained: &str) {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_predecessor_controller_matches;
    let exact = revive_predecessor_controller_matches("controller", "controller");
    let other = revive_predecessor_controller_matches("controller", "controller-2");
    let agrees = revive_predecessor_controller_matches(permit, retained);
    assert(exact && !other && (agrees <==> permit@ == retained@)); // checks revive_predecessor_controller_result with revive_client::check_revive_predecessor_controller in fenced_timeout::retained_revive::revive_predecessor_permit_must_name_the_retained_controller
}

pub fn revive_credential_input_keeps_the_selected_authority(manager: u64, authority: u64) {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_credential_input, ReviveCredentialInput,
    };

    let issue = revive_credential_input(Some(u64::MAX), Some(manager), Some(authority), true);
    let no_issuer = revive_credential_input(Some(8), None::<u64>, Some(authority), false);
    let reuse = revive_credential_input(None, Some(manager), Some(authority), false);
    let pending = revive_credential_input(None, Some(manager), Some(authority), true);
    let missing = revive_credential_input(None, Some(manager), None::<u64>, false);
    let ghost exact = issue == (ReviveCredentialInput::Issue { manager, generation: u64::MAX })
        && no_issuer is Refuse && reuse == ReviveCredentialInput::Reuse(authority)
        && pending is Refuse && missing is Refuse;
    assert(exact); // checks revive_credential_input_rule with revive_client::revive_credential_input_keeps_the_selected_authority in fenced_timeout::retained_revive::revive_credential_selection_preserves_issue_and_reuse
}

pub fn retained_reopen_live_claim_refuses_each_deadline(
    lease: &cma_sandbox_domain::lease::ActiveOpLease,
    forward: &cma_sandbox_domain::lease::ActiveOpLease,
    target: &cma_sandbox_domain::lease::ActiveOpLease,
    receiver: cma_operation_runner::fenced_timeout::revive_rules::ReviveReceiverIdentity<'_>,
    malformed_boot: &str,
)
    requires
        cma_sandbox_domain::lease::lease_facts(lease).1 is UpdateSandboxImage,
        cma_sandbox_domain::lease::lease_facts(lease).7 is FencingRollback,
        cma_sandbox_domain::lease::lease_facts(lease).5 == 20,
        cma_sandbox_domain::lease::lease_facts(lease).6 == 10,
        cma_sandbox_domain::lease::lease_facts(forward).1 is ReviveSandbox,
        cma_sandbox_domain::lease::lease_facts(forward).7 is Executing,
        cma_sandbox_domain::lease::lease_facts(forward).5 > 10,
        cma_sandbox_domain::lease::lease_facts(forward).6 == 10,
        cma_sandbox_domain::lease::lease_facts(target).1 is UpdateSandboxImage,
        cma_sandbox_domain::lease::lease_facts(target).7 is Executing,
        cma_sandbox_domain::lease::lease_facts(target).5 > 10,
        cma_sandbox_domain::lease::lease_facts(target).6 == 10,
        vstd::utf8::encode_utf8(malformed_boot@).len() != 32,
        receiver.sandbox@.len() > 0,
        receiver.generation != 0,
        cma_runtime_wire::runtime_ledger_maintenance::ledger_hex_rule(
            vstd::utf8::encode_utf8(receiver.boot@), 32),
        cma_runtime_wire::runtime_status::home_identity_rule(
            vstd::utf8::encode_utf8(receiver.home@)),
{
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_reopen_live_claim, RetainedReopenAttempt, RetainedReopenClaim, ReviveReceiverIdentity,
    };

    let rollback = RetainedReopenClaim { lease, owner_epoch: 3, attempt: RetainedReopenAttempt::UpdateRollback(15) };
    let longer = RetainedReopenClaim { attempt: RetainedReopenAttempt::UpdateRollback(21), ..rollback };
    let wrong_phase = RetainedReopenClaim { attempt: RetainedReopenAttempt::UpdateTarget, ..rollback };
    let accepted = retained_reopen_live_claim(rollback, receiver, 14);
    let expired_attempt = retained_reopen_live_claim(rollback, receiver, 15);
    let expired_lease = retained_reopen_live_claim(longer, receiver, 20);
    let missing_owner = retained_reopen_live_claim(RetainedReopenClaim { owner_epoch: 0, ..rollback }, receiver, 14);
    let refused_phase = retained_reopen_live_claim(wrong_phase, receiver, 14);
    let malformed = retained_reopen_live_claim(rollback, ReviveReceiverIdentity { boot: malformed_boot, ..receiver }, 14);
    let revive = RetainedReopenClaim { lease: forward, owner_epoch: 3, attempt: RetainedReopenAttempt::Revive };
    let update = RetainedReopenClaim { lease: target, owner_epoch: 3, attempt: RetainedReopenAttempt::UpdateTarget };
    let revive_live = retained_reopen_live_claim(revive, receiver, 9);
    let revive_late = retained_reopen_live_claim(revive, receiver, 10);
    let update_live = retained_reopen_live_claim(update, receiver, 9);
    let update_late = retained_reopen_live_claim(update, receiver, 10);
    let ghost exact = accepted && !expired_attempt && !expired_lease && !missing_owner && !refused_phase
        && !malformed && revive_live && !revive_late && update_live && !update_late;
    assert(exact); // checks retained_reopen_live_claim_rule with revive_client::retained_reopen_live_claim_refuses_each_deadline in fenced_timeout::retained_revive::retained_reopen_initial_claim_requires_live_attempt_and_receiver
}

pub fn retained_reopen_dispatch_requires_both_fields(
    runtime: &str, changed_runtime: &str, digest: &str, changed_digest: &str,
)
    requires runtime@ != changed_runtime@, digest@ != changed_digest@,
{
    use cma_operation_runner::fenced_timeout::revive_rules::retained_reopen_dispatch_matches;

    let admitted = (runtime, digest);
    let equal = retained_reopen_dispatch_matches(admitted, admitted);
    let wrong_runtime = retained_reopen_dispatch_matches((changed_runtime, digest), admitted);
    let wrong_payload = retained_reopen_dispatch_matches((runtime, changed_digest), admitted);
    assert(equal && !wrong_runtime && !wrong_payload); // checks retained_reopen_dispatch_rule with revive_client::retained_reopen_dispatch_requires_both_fields in fenced_timeout::retained_revive::retained_reopen_dispatch_requires_both_fields
}

pub fn retained_reopen_publication_boot_requires_a_ready_exact_boot(
    dispatched: &str, replaced: &str, status_error: u8,
)
    requires dispatched@ != replaced@,
{
    use cma_operation_runner::fenced_timeout::revive_rules::{
        qualify_retained_reopen_publication_boot, ReviveSuccessorRefusal,
    };

    let ready = ReviveBoot { id: dispatched, installation_ready: true, restore_pending: false };
    let wrong_boot = ReviveBoot { id: replaced, ..ready };
    let installing = ReviveBoot { installation_ready: false, ..ready };
    let restoring = ReviveBoot { restore_pending: true, ..ready };
    let status_first = qualify_retained_reopen_publication_boot(
        Err(status_error), dispatched, wrong_boot, false,
    );
    let accepted = qualify_retained_reopen_publication_boot::<u8>(Ok(()), dispatched, ready, true);
    let replaced = qualify_retained_reopen_publication_boot::<u8>(Ok(()), dispatched, wrong_boot, true);
    let no_install = qualify_retained_reopen_publication_boot::<u8>(Ok(()), dispatched, installing, true);
    let no_credential = qualify_retained_reopen_publication_boot::<u8>(Ok(()), dispatched, ready, false);
    let pending = qualify_retained_reopen_publication_boot::<u8>(Ok(()), dispatched, restoring, true);
    let ghost exact = status_first == Err(ReviveSuccessorRefusal::Status(status_error))
        && accepted == Ok(()) && replaced == Err(ReviveSuccessorRefusal::Boot)
        && no_install == Err(ReviveSuccessorRefusal::Boot)
        && no_credential == Err(ReviveSuccessorRefusal::Boot)
        && pending == Err(ReviveSuccessorRefusal::Boot);
    assert(exact); // checks retained_reopen_publication_boot_rule with revive_client::retained_reopen_publication_boot_requires_a_ready_exact_boot in fenced_timeout::retained_revive::retained_reopen_publication_boot_requires_a_ready_exact_boot
}


pub fn check_retained_reopen_construction(
    claim: cma_operation_runner::fenced_timeout::revive_rules::RetainedReopenClaim<'_>,
    receiver: cma_operation_runner::fenced_timeout::revive_rules::ReviveReceiverIdentity<'_>,
    now: i64,
)
    requires cma_operation_runner::fenced_timeout::revive_rules::retained_reopen_live_claim_rule(claim, receiver, now, true),
{
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_reopen_construction, ReopenConstruction, ReopenConstructionStep,
    };
    proof! { reveal_strlit("origin"); reveal_strlit("other"); }
    let issued = retained_reopen_construction::<u64, u8>(ReopenConstruction::Claim(claim, receiver, now));
    let expired = retained_reopen_construction::<u64, u8>(ReopenConstruction::Claim(claim, receiver, i64::MAX));
    let exact = retained_reopen_construction::<u64, u8>(ReopenConstruction::Key(1, Some("origin"), "origin", 7));
    let zero = retained_reopen_construction::<u64, u8>(ReopenConstruction::Key(0, Some("origin"), "origin", 7));
    let absent = retained_reopen_construction::<u64, u8>(ReopenConstruction::Key(1, None, "origin", 7));
    let changed = retained_reopen_construction::<u64, u8>(ReopenConstruction::Key(1, Some("other"), "origin", 7));
    let built = retained_reopen_construction::<u64, u8>(ReopenConstruction::Tombstones(Ok(42)));
    let bad = retained_reopen_construction::<u64, u8>(ReopenConstruction::Tombstones(Err(5)));
    let ghost key = exact == (ReopenConstructionStep::ReadRoster { key: "origin", write_fence: 7, originating_fence: 1 })
        && zero is ChangedOrigin && absent is ChangedOrigin && changed is ChangedOrigin;
    let ghost material = built == ReopenConstructionStep::Build(42u64) && bad == ReopenConstructionStep::InvalidTombstones(5u8);
    assert(issued is DeriveKey && expired is InvalidClaim && key && material); // checks retained_reopen_construction_rule with revive_client::check_retained_reopen_construction in fenced_timeout::retained_revive::reopen_construction_keeps_original_key_and_current_fence
}

pub fn check_retained_reopen_roster() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_reopen_roster, ReopenRosterRow, ReviveParticipant,
    };
    use cma_sandbox_domain::status::AgentStatus;
    proof! { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit("conversation"); reveal_strlit("sandbox"); }
    let first = ReviveParticipant {
        id: "a", owner: "owner", workspace: "workspace", worktree: "tree",
        revision: 4, conversation: Some("conversation"), sequence: 2, generation: Some(1),
    };
    let a = ReopenRosterRow {
        parent: "sandbox", status: AgentStatus::Paused, position: first,
        planned: ("a", "conversation"), agent: 2u64, plan: 3u64,
    };
    let mut rows = Vec::new();
    rows.push(("a", a));
    let mut repeated = Vec::new();
    repeated.push(("a", ReopenRosterRow {
        parent: "sandbox", status: AgentStatus::Paused, position: first,
        planned: ("a", "conversation"), agent: 2u64, plan: 3u64,
    }));
    repeated.push(("a", ReopenRosterRow {
        parent: "sandbox", status: AgentStatus::Paused, position: first,
        planned: ("a", "conversation"), agent: 5u64, plan: 6u64,
    }));
    let mut wrong = Vec::new();
    wrong.push(("a", ReopenRosterRow {
        parent: "sandbox", status: AgentStatus::Paused, position: first,
        planned: ("b", "conversation"), agent: 2u64, plan: 3u64,
    }));
    let ghost incoming = rows@;
    let ghost duplicate_input = repeated@;
    let ghost wrong_input = wrong@;
    let exact = retained_reopen_roster("sandbox", &mut rows);
    let duplicate = retained_reopen_roster("sandbox", &mut repeated);
    let changed = retained_reopen_roster("sandbox", &mut wrong);
    proof! {
        assert("a"@[0] != "b"@[0]);
        assert(rows@.len() == 1 && wrong@.len() == 1 && repeated@.len() == 2);
        assert(incoming.len() == 1 && wrong_input.len() == 1 && duplicate_input.len() == 2);
        assert(rows@.contains(rows@[0]));
        vstd::seq_lib::to_multiset_contains(rows@, rows@[0]);
        vstd::seq_lib::to_multiset_contains(incoming, rows@[0]);
        let original = choose |i: int| 0 <= i < incoming.len() && incoming[i] == rows@[0];
        assert(original == 0);
        assert(rows@[0] == incoming[0]);
        assert forall |i: int| 0 <= i < repeated@.len() implies (#[trigger] repeated@[i]).0@ == "a"@ by {
            let entry = repeated@[i];
            assert(repeated@.contains(entry));
            vstd::seq_lib::to_multiset_contains(repeated@, entry);
            vstd::seq_lib::to_multiset_contains(duplicate_input, entry);
            let prior = choose |j: int| 0 <= j < duplicate_input.len() && duplicate_input[j] == entry;
            assert(prior == 0 || prior == 1);
        }
        assert(repeated@[0].0@ == repeated@[1].0@);
        assert(wrong@.contains(wrong@[0]));
        vstd::seq_lib::to_multiset_contains(wrong@, wrong@[0]);
        vstd::seq_lib::to_multiset_contains(wrong_input, wrong@[0]);
        let rejected = choose |i: int| 0 <= i < wrong_input.len() && wrong_input[i] == wrong@[0];
        assert(rejected == 0);
        assert(wrong@[0] == wrong_input[0]);
        assert(wrong@[0].1.planned.0@ != wrong@[0].1.position.id@);
        assert(rows@[0].1.agent == 2 && rows@[0].1.plan == 3);
        assert(rows@[0].1.position.conversation == Some("conversation"));
        assert(rows@[0].1.planned.1@.len() > 0);
        assert(cma_operation_runner::fenced_timeout::revive_rules::retained_reopen_roster_row(
            "sandbox", rows@, 0,
        ));
        assert forall |i: int| 0 <= i < rows@.len() implies
            #[trigger] cma_operation_runner::fenced_timeout::revive_rules::retained_reopen_roster_row(
                "sandbox", rows@, i,
            ) by {
            assert(i == 0);
        }
        assert(!cma_operation_runner::fenced_timeout::revive_rules::retained_reopen_roster_row(
            "sandbox", repeated@, 1,
        ));
        assert(!cma_operation_runner::fenced_timeout::revive_rules::retained_reopen_roster_row(
            "sandbox", wrong@, 0,
        ));
    }
    let ghost order = exact && rows@[0].1.agent == 2 && rows@[0].1.plan == 3 && !duplicate && !changed;
    assert(order); // checks retained_reopen_roster_rule with revive_client::check_retained_reopen_roster in fenced_timeout::retained_revive::reopen_roster_keeps_every_agent_and_plan_in_order
}

pub fn check_retained_reopen_tombstones() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_reopen_tombstones, retained_directory_prefix,
    };
    proof! {
        reveal_strlit("/");
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("home");
        reveal_strlit("other");
        assert("a"@[0] != "b"@[0]);
        assert("home"@.len() != "other"@.len());
        assert(vstd::utf8::encode_utf8("/"@) == seq![47u8]);
    }
    let entries = [("/", "a", "home"), ("/", "a", "home"), ("/", "b", "home")];
    let kept = retained_reopen_tombstones("home", &entries);
    let foreign = retained_reopen_tombstones("home", &[("/", "a", "home"), ("/", "b", "other")]);
    let missing = retained_reopen_tombstones("home", &[("/", "", "home")]);
    let relative = retained_reopen_tombstones("home", &[("a", "a", "home")]);
    proof! { reveal_with_fuel(retained_directory_prefix, 5); reveal_strlit(""); }
    let ghost exact = match &kept {
        Some(positions) => positions@ == seq![0usize, 2usize],
        None => kept is Some,
    };
    assert(exact && foreign is None && missing is None && relative is None); // checks retained_reopen_tombstones_rule with revive_client::check_retained_reopen_tombstones in fenced_timeout::retained_revive::reopen_tombstones_keep_distinct_incarnations_of_one_directory
}


pub fn check_retained_reopen_verify(
    live: &cma_sandbox_domain::lease::ActiveOpLease,
    moved: &cma_sandbox_domain::lease::ActiveOpLease,
    receiver: cma_operation_runner::fenced_timeout::revive_rules::ReviveReceiverIdentity<'_>,
)
    requires
        cma_sandbox_domain::lease::lease_facts(live).2 != cma_sandbox_domain::lease::lease_facts(moved).2,
        cma_sandbox_domain::lease::lease_facts(moved).2 == 9,
        cma_sandbox_domain::lease::lease_facts(live).5 > 4,
        cma_sandbox_domain::lease::lease_facts(live).6 > 4,
{
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_reopen_custody_rule, retained_reopen_verify, revive_payload_receiver_result,
        ReopenVerification, ReopenVerificationStep, RetainedReopenAttempt, RetainedReopenClaim,
        RetainedReopenRefusal,
    };
    let attempt = RetainedReopenAttempt::Revive;
    let admitted = RetainedReopenClaim { lease: live, owner_epoch: 3, attempt };
    let current = RetainedReopenClaim { lease: live, owner_epoch: 3, attempt };
    let stale = RetainedReopenClaim { lease: moved, owner_epoch: 3, attempt };
    let foreign = RetainedReopenClaim { lease: live, owner_epoch: 4, attempt };
    let identity = ((8u64, receiver), Some((8u64, receiver)));
    proof! {
        assert(revive_payload_receiver_result(receiver, Some(receiver), true));
        assert(retained_reopen_custody_rule(admitted, current, 4, identity, Ok(())));
        assert(retained_reopen_custody_rule(
            admitted, stale, 4, identity, Err(RetainedReopenRefusal::StaleFence(9)),
        ));
        assert(retained_reopen_custody_rule(
            admitted, foreign, 4, identity, Err(RetainedReopenRefusal::LostAuthority),
        ));
    }
    let accepted = retained_reopen_verify::<u8>(ReopenVerification::Custody {
        admitted, observed: current, now_ms: 4, identity,
    });
    let refused = retained_reopen_verify::<u8>(ReopenVerification::Custody {
        admitted, observed: stale, now_ms: 4, identity,
    });
    let lost = retained_reopen_verify::<u8>(ReopenVerification::Custody {
        admitted, observed: foreign, now_ms: 4, identity,
    });
    let paired = retained_reopen_verify::<u8>(ReopenVerification::Receipt(Ok(())));
    let wire = retained_reopen_verify(ReopenVerification::Receipt(Err(5u8)));
    let ghost exact = accepted is CheckReceipt
        && refused == ReopenVerificationStep::Custody(RetainedReopenRefusal::StaleFence(9))
        && lost == ReopenVerificationStep::Custody(RetainedReopenRefusal::LostAuthority)
        && paired is Pair
        && wire == ReopenVerificationStep::Receipt(5u8);
    assert(exact); // checks retained_reopen_verify_rule with revive_client::check_retained_reopen_verify in fenced_timeout::retained_revive::reopen_verification_preserves_custody_and_wire_refusals
}

pub fn check_retained_reopen_pairs() {
    use cma_operation_runner::fenced_timeout::revive_rules::retained_reopen_pairs;
    let positions: [u64; 3] = [4, 5, 6];
    let outcomes: [u8; 2] = [7, 8];
    let longer: [u8; 4] = [7, 8, 9, 10];
    proof! {
        assert(positions@.len() == 3);
        assert(outcomes@.len() == 2);
        assert(longer@.len() == 4);
    }
    let short = retained_reopen_pairs(&positions, &outcomes);
    let wide = retained_reopen_pairs(&positions, &longer);
    let ghost exact = short@.len() == 2
        && short@[0] == (&positions@[0], &outcomes@[0])
        && short@[1] == (&positions@[1], &outcomes@[1])
        && wide@.len() == 3
        && wide@[0] == (&positions@[0], &longer@[0])
        && wide@[2] == (&positions@[2], &longer@[2]);
    assert(exact); // checks retained_reopen_pairs_rule with revive_client::check_retained_reopen_pairs in fenced_timeout::retained_revive::reopen_pairs_preserve_every_position_and_outcome
}

pub fn check_retained_reopen_paused() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_paused_prefix, retained_reopen_paused,
    };
    use cma_sandbox_domain::status::AgentStatus;
    let mixed = [AgentStatus::Ready, AgentStatus::Paused, AgentStatus::Failed, AgentStatus::Paused];
    let quiet = [AgentStatus::Ready, AgentStatus::Working];
    let paused = [AgentStatus::Paused, AgentStatus::Paused];
    proof! {
        reveal_with_fuel(retained_paused_prefix, 5);
        assert(retained_paused_prefix(mixed@, 4) == seq![1usize, 3usize]);
        assert(retained_paused_prefix(quiet@, 2) == Seq::<usize>::empty());
        assert(retained_paused_prefix(paused@, 2) == seq![0usize, 1usize]);
    }
    let selected = retained_reopen_paused(&mixed);
    let empty = retained_reopen_paused(&quiet);
    let both = retained_reopen_paused(&paused);
    let ghost exact = selected@ == seq![1usize, 3usize]
        && empty@ == Seq::<usize>::empty()
        && both@ == seq![0usize, 1usize];
    assert(exact); // checks retained_reopen_paused_rule with revive_client::check_retained_reopen_paused in fenced_timeout::retained_revive::reopen_paused_roster_keeps_only_paused_agents_in_order
}

pub fn check_retained_reopen_publication() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_reopen_publication, revive_participant_roster_rule, ReopenPublication,
        ReopenPublicationStep, ReviveParticipant,
    };
    proof! {
        reveal_strlit("sandbox");
        reveal_strlit("other");
        reveal_strlit("runtime");
        reveal_strlit("current");
        reveal_strlit("conversation");
        assert("sandbox"@ != "other"@);
        assert("runtime"@ != "current"@);
    }
    let planned = ReviveParticipant {
        id: "a",
        owner: "owner",
        workspace: "workspace",
        worktree: "tree",
        revision: 4,
        conversation: Some("conversation"),
        sequence: 2,
        generation: Some(1),
    };
    let positions = [(planned, Some(("sandbox", planned)))];
    let foreign = [(planned, Some(("other", planned)))];
    proof! {
        assert(revive_participant_roster_rule("sandbox", 1, positions@, true));
        assert(!revive_participant_roster_rule("sandbox", 1, foreign@, true));
        assert(!revive_participant_roster_rule("sandbox", 0, positions@, true));
    }
    let same = retained_reopen_publication::<u64, u8>(ReopenPublication::Handle("runtime", "runtime"));
    let changed = retained_reopen_publication::<u64, u8>(ReopenPublication::Handle("runtime", "current"));
    let verified = retained_reopen_publication::<u64, u8>(ReopenPublication::Verified(Ok(7u64)));
    let invalid = retained_reopen_publication::<u64, u8>(ReopenPublication::Verified(Err(5u8)));
    let published = retained_reopen_publication::<u64, u8>(ReopenPublication::Roster {
        sandbox: "sandbox",
        paused_count: 1,
        positions: &positions,
        material: 7u64,
    });
    let parent = retained_reopen_publication::<u64, u8>(ReopenPublication::Roster {
        sandbox: "sandbox",
        paused_count: 1,
        positions: &foreign,
        material: 7u64,
    });
    let short = retained_reopen_publication::<u64, u8>(ReopenPublication::Roster {
        sandbox: "sandbox",
        paused_count: 0,
        positions: &positions,
        material: 7u64,
    });
    let ghost exact = same is Verify
        && changed is ChangedHandle
        && verified == ReopenPublicationStep::CheckRoster(7u64)
        && invalid == ReopenPublicationStep::InvalidReceipt(5u8)
        && published == ReopenPublicationStep::Publish(7u64)
        && parent is ChangedRoster
        && short is ChangedRoster;
    assert(exact); // checks retained_reopen_publication_rule with revive_client::check_retained_reopen_publication in fenced_timeout::retained_revive::reopen_publication_checks_handle_receipt_and_entire_roster
}

pub fn check_retained_reopen_admission() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_reopen_admission, ReopenAdmission, ReopenAdmissionStep,
    };
    use cma_operation_runner::fenced_timeout::Confirmed;
    let encoded = retained_reopen_admission::<u8, u16, u32, u64>(ReopenAdmission::Receiver(Ok(1u8)));
    let receiver = retained_reopen_admission::<u8, u16, u32, u64>(ReopenAdmission::Receiver(Err(2u64)));
    let confirmed = retained_reopen_admission::<u8, u16, u32, u64>(ReopenAdmission::Payload(Ok(3u16)));
    let payload = retained_reopen_admission::<u8, u16, u32, u64>(ReopenAdmission::Payload(Err(4u64)));
    let applied = retained_reopen_admission::<u8, u16, u32, u64>(ReopenAdmission::Durable(Confirmed::Applied(())));
    let replayed = retained_reopen_admission::<u8, u16, u32, u64>(ReopenAdmission::Durable(Confirmed::Replayed(())));
    let stale = retained_reopen_admission::<u8, u16, u32, u64>(ReopenAdmission::Durable(Confirmed::StaleFence));
    let superseded = retained_reopen_admission::<u8, u16, u32, u64>(ReopenAdmission::Durable(Confirmed::Superseded));
    let stopped = retained_reopen_admission::<u8, u16, u32, u64>(ReopenAdmission::Stopped(Err(5u64)));
    let send = retained_reopen_admission::<u8, u16, u32, u64>(ReopenAdmission::Stopped(Ok(())));
    let lost = retained_reopen_admission::<u8, u16, u32, u64>(ReopenAdmission::Finished(None::<u32>));
    let complete = retained_reopen_admission::<u8, u16, u32, u64>(ReopenAdmission::Finished(Some(6u32)));
    assert(encoded == ReopenAdmissionStep::Encode(1u8) && receiver == ReopenAdmissionStep::Refused(2u64) && confirmed == ReopenAdmissionStep::Confirm(3u16) && payload == ReopenAdmissionStep::Refused(4u64) && applied is Stop && replayed is Stop && stale is Lost && superseded is Lost && stopped == ReopenAdmissionStep::Refused(5u64) && send is Send && lost is Lost && complete == ReopenAdmissionStep::Complete(6u32)); // checks retained_reopen_admission_rule with revive_client::check_retained_reopen_admission in fenced_timeout::retained_revive::reopen_admission_keeps_confirmation_stop_and_send_in_order
}

pub fn check_retained_reopen_delivery() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_reopen_delivery, ReopenDelivery, ReopenDeliveryStep,
    };
    let run = retained_reopen_delivery::<u8, u16, u32>(ReopenDelivery::Prepared(Ok(Some(1u8))));
    let direct = retained_reopen_delivery::<u8, u16, u32>(ReopenDelivery::Prepared(Ok(None)));
    let prepared = retained_reopen_delivery::<u8, u16, u32>(ReopenDelivery::Prepared(Err(2u32)));
    let lost = retained_reopen_delivery::<u8, u16, u32>(ReopenDelivery::Completed(None::<u16>));
    let complete = retained_reopen_delivery::<u8, u16, u32>(ReopenDelivery::Completed(Some(3u16)));
    let refused = retained_reopen_delivery::<u8, u16, u32>(ReopenDelivery::Confirmed(Err(4u32)));
    let missing = retained_reopen_delivery::<u8, u16, u32>(ReopenDelivery::Confirmed(Ok(None)));
    let inner = retained_reopen_delivery::<u8, u16, u32>(ReopenDelivery::Confirmed(Ok(Some(Err(5u32)))));
    let returned = retained_reopen_delivery::<u8, u16, u32>(ReopenDelivery::Confirmed(Ok(Some(Ok(6u16)))));
    assert(run == ReopenDeliveryStep::Run(1u8) && direct is Direct && prepared == ReopenDeliveryStep::Refused(2u32) && lost is Lost && complete == ReopenDeliveryStep::Complete(3u16) && refused == ReopenDeliveryStep::Refused(4u32) && missing is Lost && inner == ReopenDeliveryStep::Refused(5u32) && returned == ReopenDeliveryStep::Return(6u16)); // checks retained_reopen_delivery_rule with revive_client::check_retained_reopen_delivery in fenced_timeout::retained_revive::reopen_delivery_preserves_preparation_and_receiver_refusals
}

pub fn check_retained_reopen_send() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_reopen_dispatch_rule, retained_reopen_send, ReopenSend, ReopenSendStep,
    };
    let runtime = "runtime";
    let digest = "digest";
    let other = "other";
    proof! {
        reveal_strlit("runtime");
        reveal_strlit("digest");
        reveal_strlit("other");
        assert(runtime@ != other@);
        assert(digest@ != other@);
        assert(retained_reopen_dispatch_rule((runtime, digest), (runtime, digest), true));
        assert(!retained_reopen_dispatch_rule((other, digest), (runtime, digest), true));
        assert(!retained_reopen_dispatch_rule((runtime, other), (runtime, digest), true));
    }
    let encoded = retained_reopen_send::<u8, u16, u32, u64, i32>(ReopenSend::Encoded(Ok(1u8)));
    let encode_error = retained_reopen_send::<u8, u16, u32, u64, i32>(ReopenSend::Encoded(Err(2i32)));
    let same = retained_reopen_send::<u8, u16, u32, u64, i32>(ReopenSend::Dispatch((runtime, digest), (runtime, digest)));
    let runtime_changed = retained_reopen_send::<u8, u16, u32, u64, i32>(ReopenSend::Dispatch((other, digest), (runtime, digest)));
    let payload_changed = retained_reopen_send::<u8, u16, u32, u64, i32>(ReopenSend::Dispatch((runtime, other), (runtime, digest)));
    let missing = retained_reopen_send::<u8, u16, u32, u64, i32>(ReopenSend::Receiver(None::<u16>));
    let transmit = retained_reopen_send::<u8, u16, u32, u64, i32>(ReopenSend::Receiver(Some(3u16)));
    let transmit_error = retained_reopen_send::<u8, u16, u32, u64, i32>(ReopenSend::Transmitted(Err(4i32)));
    let transmitted = retained_reopen_send::<u8, u16, u32, u64, i32>(ReopenSend::Transmitted(Ok(11u64)));
    let receipt_error = retained_reopen_send::<u8, u16, u32, u64, i32>(ReopenSend::Receipt(Err(5i32)));
    let fetch = retained_reopen_send::<u8, u16, u32, u64, i32>(ReopenSend::Receipt(Ok(None)));
    let observed = retained_reopen_send::<u8, u16, u32, u64, i32>(ReopenSend::Receipt(Ok(Some(6u32))));
    let fetch_error = retained_reopen_send::<u8, u16, u32, u64, i32>(ReopenSend::Fetched(Err(7i32)));
    let fetched = retained_reopen_send::<u8, u16, u32, u64, i32>(ReopenSend::Fetched(Ok(8u32)));
    let invalid = retained_reopen_send::<u8, u16, u32, u64, i32>(ReopenSend::Validated(Err(9i32)));
    let complete = retained_reopen_send::<u8, u16, u32, u64, i32>(ReopenSend::Validated(Ok(10u64)));
    assert(encoded == ReopenSendStep::Compare(1u8) && encode_error == ReopenSendStep::Refused(2i32) && same is ReadReceiver && runtime_changed is ChangedDispatch && payload_changed is ChangedDispatch && missing is MissingReceiver && transmit == ReopenSendStep::Transmit(3u16) && transmit_error == ReopenSendStep::Refused(4i32) && transmitted == ReopenSendStep::CheckReceipt(11u64) && receipt_error == ReopenSendStep::Refused(5i32) && fetch is Fetch && observed == ReopenSendStep::Observe(6u32) && fetch_error == ReopenSendStep::Refused(7i32) && fetched == ReopenSendStep::UseFetched(8u32) && invalid == ReopenSendStep::Refused(9i32) && complete == ReopenSendStep::Complete(10u64)); // checks retained_reopen_send_rule with revive_client::check_retained_reopen_send in fenced_timeout::retained_revive::reopen_send_checks_dispatch_receipt_and_status_in_order
}

pub fn check_retained_reopen_agent_postimage() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_reopen_agent_postimage, revive_agent_publication_rule, revive_attachment_generation_rule,
        revive_log_reaches, ReopenAgentPostimage, ReopenAgentPostimageStep, ReviveAgentPublication,
        ReviveAgentPublicationState,
    };
    use cma_sandbox_domain::status::AgentStatus;
    let current = 1u8;
    let at = "time";
    let state = ReviveAgentPublicationState {
        status: AgentStatus::Paused,
        active_turn: None,
        has_turn_timeout: false,
        generation: Some(7),
        revision: 11,
        sequence: 13,
    };
    let exhausted = ReviveAgentPublicationState { revision: u64::MAX, ..state };
    proof! {
        assert(revive_attachment_generation_rule(Some(7u64), 9u64, Some(9u64)));
        assert(revive_log_reaches(13, 2, Some(15)));
        assert(revive_log_reaches(13, 1, Some(14)));
        assert(revive_agent_publication_rule::<u16, u32>(
            state, 9, Ok(2u16),
            ReviveAgentPublication::Opened { receipt: 2, generation: 9, sequence: Some(15) },
        ));
        assert(!revive_agent_publication_rule::<u16, u32>(state, 9, Ok(2u16), ReviveAgentPublication::Conflict));
        assert(revive_agent_publication_rule::<u16, u32>(
            state, 9, Err(3u32),
            ReviveAgentPublication::Fault { receipt: 3, revision: 12, sequence: Some(14) },
        ));
        assert(!revive_agent_publication_rule::<u16, u32>(state, 9, Err(3u32), ReviveAgentPublication::Conflict));
        assert(revive_agent_publication_rule::<u16, u32>(exhausted, 9, Err(3u32), ReviveAgentPublication::Conflict));
    }
    let missing = retained_reopen_agent_postimage::<u8, u16, u32, u64, i32>(ReopenAgentPostimage::Selected {
        current: None, generation: 9, outcome: Ok(2u16), at,
    });
    let opened = retained_reopen_agent_postimage::<u8, u16, u32, u64, i32>(ReopenAgentPostimage::Selected {
        current: Some((&current, state)), generation: 9, outcome: Ok(2u16), at,
    });
    let failed = retained_reopen_agent_postimage::<u8, u16, u32, u64, i32>(ReopenAgentPostimage::Selected {
        current: Some((&current, state)), generation: 9, outcome: Err(3u32), at,
    });
    let blocked = retained_reopen_agent_postimage::<u8, u16, u32, u64, i32>(ReopenAgentPostimage::Selected {
        current: Some((&current, exhausted)), generation: 9, outcome: Err(3u32), at,
    });
    let model = retained_reopen_agent_postimage::<u8, u16, u32, u64, i32>(ReopenAgentPostimage::Applied(Err(4i32), None));
    let unordered = retained_reopen_agent_postimage::<u8, u16, u32, u64, i32>(ReopenAgentPostimage::Applied(Ok(5u8), None));
    let sequenced = retained_reopen_agent_postimage::<u8, u16, u32, u64, i32>(ReopenAgentPostimage::Applied(Ok(5u8), Some(15)));
    let invalid = retained_reopen_agent_postimage::<u8, u16, u32, u64, i32>(ReopenAgentPostimage::Validated(Err(6i32), 7u64));
    let published = retained_reopen_agent_postimage::<u8, u16, u32, u64, i32>(ReopenAgentPostimage::Validated(Ok(()), 7u64));
    let ghost exact_open = opened == (ReopenAgentPostimageStep::Open {
        current: &current, expected_revision: 11, at, receipt: 2u16,
        generation: 9, sequence: Some(15), from: AgentStatus::Paused, to: AgentStatus::Ready,
    });
    let ghost exact_fail = failed == (ReopenAgentPostimageStep::Fail {
        current: &current, expected_revision: 11, at, receipt: 3u32,
        revision: 12, sequence: Some(14), from: AgentStatus::Paused, to: AgentStatus::Failed,
    });
    assert(missing is Conflict && blocked is Conflict && exact_open && exact_fail && model == ReopenAgentPostimageStep::Model(4i32) && unordered is SequenceConflict && sequenced == ReopenAgentPostimageStep::SetSequence(5u8, 15) && invalid == ReopenAgentPostimageStep::Model(6i32) && published == ReopenAgentPostimageStep::Publish(7u64)); // checks retained_reopen_agent_postimage_rule with revive_client::check_retained_reopen_agent_postimage in fenced_timeout::retained_revive::reopen_agent_postimage_preserves_transition_sequence_and_validation
}
pub fn check_retained_reopen_paused_lookup() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_paused_count, retained_paused_last, retained_paused_selection,
        retained_reopen_paused_lookup,
    };
    proof! {
        reveal_strlit("same");
        reveal_strlit("other");
        reveal_strlit("missing");
        assert("same"@ != "other"@);
        assert("same"@ != "missing"@);
        assert("other"@ != "missing"@);
    }
    let stored = ["same", "other", "same"];
    let asked = ["same", "missing", "same"];
    let rows: &[&str] = &stored;
    let requested: &[&str] = &asked;
    proof! {
        reveal_with_fuel(retained_paused_count, 4);
        assert(rows@.len() == 3 && requested@.len() == 3);
        assert(rows@[0]@ == "same"@ && rows@[2]@ == "same"@ && rows@[1]@ == "other"@);
        assert(requested@[0]@ == "same"@ && requested@[2]@ == "same"@ && requested@[1]@ == "missing"@);
        assert(rows@[0]@ == rows@[2]@ && rows@[0]@ != rows@[1]@ && rows@[2]@ != rows@[1]@);
        assert(requested@[1]@ != rows@[0]@ && requested@[1]@ != rows@[1]@ && requested@[1]@ != rows@[2]@);
        assert(retained_paused_last(rows@, 2) && retained_paused_last(rows@, 1) && !retained_paused_last(rows@, 0));
        assert(retained_paused_count(rows@, 0) == 0);
        assert(retained_paused_count(rows@, 1) == 0);
        assert(retained_paused_count(rows@, 2) == 1);
        assert(retained_paused_count(rows@, rows@.len() as int) == 2);
        assert(retained_paused_selection(rows@, requested@[0], Some(2usize)));
        assert(!retained_paused_selection(rows@, requested@[0], None));
        assert(!retained_paused_selection(rows@, requested@[0], Some(0usize)));
        assert(!retained_paused_selection(rows@, requested@[0], Some(1usize)));
        assert(retained_paused_selection(rows@, requested@[1], None));
        assert(!retained_paused_selection(rows@, requested@[1], Some(0usize)));
        assert(!retained_paused_selection(rows@, requested@[1], Some(1usize)));
        assert(!retained_paused_selection(rows@, requested@[1], Some(2usize)));
        assert(retained_paused_selection(rows@, requested@[2], Some(2usize)));
        assert forall |chosen: Option<usize>|
            #[trigger] retained_paused_selection(rows@, requested@[0], chosen) implies chosen == Some(2usize)
        by {
            match chosen {
                None => {
                    assert(rows@[2]@ == requested@[0]@);
                },
                Some(index) => {
                    assert(index < rows@.len());
                    assert(rows@[index as int]@ == requested@[0]@);
                    assert(retained_paused_last(rows@, index as int));
                    assert(index != 0 && index != 1);
                    assert(index == 2);
                },
            }
        };
        assert forall |chosen: Option<usize>|
            #[trigger] retained_paused_selection(rows@, requested@[1], chosen) implies chosen is None
        by {
            match chosen {
                None => {},
                Some(index) => {
                    assert(index < rows@.len());
                    assert(rows@[index as int]@ != requested@[1]@);
                },
            }
        };
        assert forall |chosen: Option<usize>|
            #[trigger] retained_paused_selection(rows@, requested@[2], chosen) implies chosen == Some(2usize)
        by {
            assert(requested@[2]@ == requested@[0]@);
            match chosen {
                None => {
                    assert(rows@[2]@ == requested@[2]@);
                },
                Some(index) => {
                    assert(index < rows@.len());
                    assert(rows@[index as int]@ == requested@[2]@);
                    assert(retained_paused_last(rows@, index as int));
                    assert(index == 2);
                },
            }
        };
    }
    let found = retained_reopen_paused_lookup(rows, requested);
    reveal_with_fuel(retained_paused_count, 4);
    assert(found.0 == 2 && found.1@ =~= seq![Some(2usize), None, Some(2usize)]); // checks retained_reopen_paused_lookup_rule with revive_client::check_retained_reopen_paused_lookup in fenced_timeout::retained_revive::reopen_paused_lookup_uses_last_entry_and_counts_each_id_once
}

}
