use cma_types::content_digest::order::ordered_permutation;

verus! {

pub open spec fn revive_rollback_allocation_rule(
    observed: &OperationContext, requested: &OperationContext, matched: bool,
) -> bool {
    let observed_lease = cma_sandbox_domain::lease::lease_facts(&observed.lease);
    let requested_lease = cma_sandbox_domain::lease::lease_facts(&requested.lease);
    let claim = (observed.sandbox_id.0@, observed_lease.0, observed_lease.2)
        == (requested.sandbox_id.0@, requested_lease.0, requested_lease.2);
    let held = super::context::target_frame(&requested.quiescence_target);
    matched <==> claim && held.0 == 0
        && super::context::target_frame(&observed.quiescence_target) == held
}

pub open spec fn revive_rollback_failure_rule<P, C, E>(
    proof: Option<P>, cause: RollbackCause, codes: (C, C), conflict: E,
    result: Result<Option<(P, C)>, E>,
) -> bool {
    match (proof, cause) {
        (None, _) => result == Ok(None),
        (Some(proof), RollbackCause::Deadline) => result == Ok(Some((proof, codes.0))),
        (Some(proof), RollbackCause::EffectRefused) => result == Ok(Some((proof, codes.1))),
        (Some(_), RollbackCause::CreateCredentialExpiry) => result == Err(conflict),
    }
}

pub open spec fn revive_predecessor_inspection_result(
    handle: &str, observed: &str, lifecycle: &RuntimeLifecycle, original_boot: &str, boot: &str,
    result: bool,
) -> bool {
    result <==> (handle@ == observed@ && original_boot@ != boot@
        && cma_sandbox_contract::runtime::runtime_state_is_running(
            vstd::utf8::encode_utf8(lifecycle.state@)))
}

#[verifier::prophetic]
pub open spec fn revive_predecessor_custody_one_answer<'a, T, E: Fn(&'a T, &'a T) -> bool, C: Fn() -> bool>(
    admission: &'a T, reread: Option<&'a T>, equal: E, current: C,
) -> bool {
    (reread matches Some(stored) && {
        let pair = (admission, stored);
        &&& equal.requires(pair)
        &&& !(equal.ensures(pair, true) && equal.ensures(pair, false))
        &&& (equal.ensures(pair, true) ==> (
            current.requires(()) && !(current.ensures((), true) && current.ensures((), false))
        ))
    }) || reread is None
}

#[verifier::prophetic]
pub open spec fn revive_predecessor_custody_result<'a, T, E: Fn(&'a T, &'a T) -> bool, C: Fn() -> bool>(
    admission: &'a T, reread: Option<&'a T>, equal: E, current: C, result: bool,
) -> bool {
    match reread {
        None => !result,
        Some(stored) => if result {
            equal.ensures((admission, stored), true) && current.ensures((), true)
        } else {
            equal.ensures((admission, stored), false) || current.ensures((), false)
        },
    }
}

pub open spec fn revive_boot_result(
    predecessor: Option<&str>, dispatched: Option<&str>, observed: ReviveBoot, allowed: bool,
) -> bool {
    allowed <==> (
        observed.installation_ready && !observed.restore_pending
        && !(predecessor matches Some(previous) && previous@ == observed.id@)
        && (dispatched is None || (dispatched matches Some(boot) && boot@ == observed.id@))
    )
}

pub open spec fn revive_successor_result<E>(
    status: Result<(), E>, predecessor: Option<&str>, dispatched: Option<&str>,
    observed: ReviveBoot, result: Result<(), ReviveSuccessorRefusal<E>>,
) -> bool {
    match status {
        Err(error) => result == Err(ReviveSuccessorRefusal::Status(error)),
        Ok(()) => {
            &&& revive_boot_result(predecessor, dispatched, observed, result is Ok)
            &&& (result is Ok ==> result == Ok(()))
            &&& (result is Err ==> result == Err(ReviveSuccessorRefusal::Boot))
        }
    }
}

pub open spec fn revive_payload_receiver_result(
    observed: ReviveReceiverIdentity, planned: Option<ReviveReceiverIdentity>, accepted: bool,
) -> bool {
    accepted <==> (planned matches Some(planned)
        && observed.sandbox@ == planned.sandbox@
        && observed.generation == planned.generation
        && observed.home@ == planned.home@
        && observed.boot@ == planned.boot@)
}

pub open spec fn retained_reopen_custody_rule(
    admitted: RetainedReopenClaim, observed: RetainedReopenClaim, now_ms: i64,
    identity: ((u64, ReviveReceiverIdentity), Option<(u64, ReviveReceiverIdentity)>),
    result: Result<(), RetainedReopenRefusal>,
) -> bool {
    let original = cma_sandbox_domain::lease::lease_facts(admitted.lease);
    let current = cma_sandbox_domain::lease::lease_facts(observed.lease);
    if current.2 != original.2 {
        result == Err(RetainedReopenRefusal::StaleFence(current.2))
    } else {
        let deadline = match admitted.attempt {
            RetainedReopenAttempt::UpdateRollback(limit) => limit,
            _ => current.6,
        };
        let same = (current.0, current.1, current.4, current.6, current.7, observed.owner_epoch, observed.attempt)
            == (original.0, original.1, original.4, original.6, original.7, admitted.owner_epoch, admitted.attempt);
        let receipt_matches = identity.1 matches Some((fence, receiver)) && fence == identity.0.0
            && revive_payload_receiver_result(identity.0.1, Some(receiver), true);
        if same && now_ms < current.5 && now_ms < deadline && receipt_matches {
            result is Ok
        } else { result == Err(RetainedReopenRefusal::LostAuthority) }
    }
}

pub open spec fn revive_resume_dispatch_read_result(
    replay_permit: bool, stopped_predecessor: bool, read: bool,
) -> bool {
    !read <==> (!replay_permit && stopped_predecessor)
}

pub open spec fn resume_needs_stopped_predecessor_rule<P>(
    action: RuntimeTransitionAction, saved: Option<&P>, read: bool,
) -> bool {
    read <==> (action is Resume && saved is None)
}

pub open spec fn revive_resume_read_result(
    replay_permit: bool, stopped_predecessor: Option<bool>, result: ReviveResumeRead,
) -> bool {
    match result {
        ReviveResumeRead::StoppedPredecessor => !replay_permit && stopped_predecessor is None,
        ReviveResumeRead::Dispatch => replay_permit || (stopped_predecessor matches Some(stopped) && !stopped),
        ReviveResumeRead::SkipDispatch => !replay_permit && (stopped_predecessor matches Some(stopped) && stopped),
    }
}

pub open spec fn revive_resume_route_result<D>(
    dispatch: Option<D>, result: ReviveResumeRoute<D>,
) -> bool {
    match result {
        ReviveResumeRoute::Inspect(retained) => dispatch == Some(retained),
        ReviveResumeRoute::Resume => dispatch is None,
    }
}

pub open spec fn revive_inspection_matches_result(
    retained: &str, dispatched: &str, sandbox: &str, generation: u64,
    inspected: ReviveInspection, accepted: bool,
) -> bool {
    accepted <==> (inspected.running
        && (inspected.handle@, inspected.sandbox@, inspected.generation) == (retained@, sandbox@, generation)
        && retained@ == dispatched@)
}

pub open spec fn revive_inspection_route_result<S>(
    retained: &str, dispatched: &str, sandbox: &str, generation: u64,
    inspected: Option<(ReviveInspection, Option<S>)>, result: ReviveInspectionRoute<S>,
) -> bool {
    match inspected {
        None => result is Unobserved,
        Some((inspection, status)) => {
            let accepted = result is UseObserved || result is ReadStatus;
            &&& !(result is Unobserved)
            &&& revive_inspection_matches_result(
                retained, dispatched, sandbox, generation, inspection, accepted,
            )
            &&& (match result {
                ReviveInspectionRoute::UseObserved(handle, observed) =>
                    handle == inspection.handle && status == Some(observed),
                ReviveInspectionRoute::ReadStatus(handle) =>
                    handle == inspection.handle && status is None,
                _ => result is Refuse,
            })
        },
    }
}

pub open spec fn revive_resume_fence_result(fenced: bool, result: ReviveResumeFence) -> bool {
    (result is VerifyOriginal) <==> fenced
}

pub open spec fn revive_replacement_step_result<P, E>(
    observed: ReviveReplacementObservation<P, E>, result: ReviveReplacementStep<P>,
) -> bool {
    match observed {
        ReviveReplacementObservation::InitialStop(Ok(())) => result is AlreadyStopped,
        ReviveReplacementObservation::InitialStop(Err(_)) => result is ReserveSuspend,
        ReviveReplacementObservation::Reservation(None) => result is Yield,
        ReviveReplacementObservation::Reservation(Some(expected)) =>
            result matches ReviveReplacementStep::CheckPlacement(permit) && permit == expected,
        ReviveReplacementObservation::Placement { current: false, .. } => result is Yield,
        ReviveReplacementObservation::Placement { permit: expected, current: true } =>
            result matches ReviveReplacementStep::StopReplacement(permit) && permit == expected,
    }
}

pub open spec fn revive_rollback_lookup_result<P>(
    lookup: Confirmed<Option<P>>, result: ReviveRollbackAction<P>,
) -> bool {
    match result {
        ReviveRollbackAction::Refused => lookup is StaleFence || lookup is Superseded,
        ReviveRollbackAction::VerifyOriginal => lookup == Confirmed::Applied(None)
            || lookup == Confirmed::Replayed(None),
        ReviveRollbackAction::FenceResume(permit) => lookup == Confirmed::Applied(Some(permit))
            || lookup == Confirmed::Replayed(Some(permit)),
    }
}

pub open spec fn revive_original_stop_result<E>(
    resume_fenced: bool, observed: Result<(), E>, result: ReviveOriginalStop<E>,
) -> bool {
    match observed {
        Ok(()) => result is Verified,
        Err(error) => (resume_fenced && result is VerifyReplacement)
            || (!resume_fenced && (result matches ReviveOriginalStop::Refused(failure) && failure == error)),
    }
}

pub open spec fn revive_rollback_claim_result(claim: ReviveRollbackClaim, result: bool) -> bool {
    let current = claim.resource is Sandbox && claim.claimed_sandbox@ == claim.observed_sandbox@
        && claim.kind is ReviveSandbox && claim.phase is FencingRollback && claim.status is Reviving
        && claim.generation == claim.high_water;
    let allowed_restore = claim.restore is None
        || (claim.restore matches Some((owner, confirmed)) && confirmed && owner@ != claim.operation@);
    result <==> (current && allowed_restore)
}

pub open spec fn revive_rollback_source_result<B, H>(
    claim: ReviveRollbackClaim, binding: Option<B>, home: Option<H>,
    result: ReviveRollbackSourceDecision<B, H>,
) -> bool {
    &&& revive_rollback_claim_result(claim, !(result is Yield))
    &&& (result is Yield || match (binding, home) {
            (None, _) => result is MissingRuntime,
            (Some(_), None) => result is MissingHome,
            (Some(binding), Some(home)) =>
                result == ReviveRollbackSourceDecision::Stop { binding, home },
        })
}

pub open spec fn forward_publication_result(
    before: SandboxStatus, after: SandboxStatus, plan: Option<ForwardPublication>,
) -> bool {
    ((plan matches Some(step) && step is Pause) <==> (before is Pausing && after is Paused))
        && ((plan matches Some(step) && step is Revive) <==> (before is Reviving && after is Active))
}


pub open spec fn revive_rollback_publication_result(
    parent: ReviveRollbackParent, source: ReviveRollbackSource, at: Option<u64>,
    plan: Option<ReviveRollbackPublication>,
) -> bool {
    let expected = source.binding;
    let parent_qualifies = (parent.binding, parent.home, parent.updated_at, at)
        matches (Some(binding), Some(home), Some(updated), Some(event)) && {
            let both_absent = binding.boot is None && expected.boot is None;
            let same_boot = (binding.boot, expected.boot) matches (Some(actual), Some(wanted))
                && actual@ == wanted@;
            parent.status is Reviving && !parent.runtime_bound && updated <= event
                && home@ == source.home@
                && (binding.runtime_id@, binding.image@, binding.generation, binding.bound_at@)
                    == (expected.runtime_id@, expected.image@, expected.generation, expected.bound_at@)
                && (both_absent || same_boot)
        };
    let stopped_source = expected.generation == Some(source.stopped_generation);
    let stopped_replacement = source.stopped_generation == source.attempt_generation;
    let keep = parent_qualifies && stopped_source;
    let advance = parent_qualifies && !stopped_source && stopped_replacement;
    &&& (plan == Some(ReviveRollbackPublication::KeepSource) <==> keep)
    &&& (plan == Some(ReviveRollbackPublication::AdvanceSource(source.stopped_generation)) <==> advance)
    &&& (plan is None <==> !(keep || advance))
}


#[verifier::prophetic]
pub open spec fn revive_credential_comparison_one_answer<'a, C, F: FnOnce(&'a C, &'a C) -> bool>(
    stored: &'a C, prepared: &'a C, same: F,
) -> bool {
    same.requires((stored, prepared))
        && !(same.ensures((stored, prepared), true) && same.ensures((stored, prepared), false))
}

#[verifier::prophetic]
pub open spec fn revive_publication_credential_result<'a, C, F: FnOnce(&'a C, &'a C) -> bool>(
    stored: &'a C, prepared: &'a C, renewal: Option<u64>, dispatched: Option<u64>, same: F, allowed: bool,
) -> bool {
    allowed <==> same.ensures((stored, prepared), true) && renewal == dispatched
}

#[verifier::prophetic]
pub open spec fn revive_guarded_publication_one_answer<V, M, E, F, G>(
    credential_matches: bool, verify: F, prepare: G,
) -> bool
    where F: FnOnce() -> Result<V, E>, G: FnOnce(V) -> Result<M, E>,
{
    credential_matches ==> {
        &&& verify.requires(())
        &&& (forall|a: Result<V, E>, b: Result<V, E>|
            verify.ensures((), a) && verify.ensures((), b) ==> a == b)
        &&& (forall|verified: V| verify.ensures((), Ok(verified)) ==> (
            prepare.requires((verified,))
                && (forall|a: Result<M, E>, b: Result<M, E>|
                    prepare.ensures((verified,), a) && prepare.ensures((verified,), b) ==> a == b)
        ))
    }
}

#[verifier::prophetic]
pub open spec fn revive_guarded_publication_rule<V, M, E, F, G>(
    credential_matches: bool, conflict: E, verify: F, prepare: G, result: Result<M, E>,
) -> bool
    where F: FnOnce() -> Result<V, E>, G: FnOnce(V) -> Result<M, E>,
{
    if credential_matches {
        exists|observed: Result<V, E>| verify.ensures((), observed)
            && match observed {
                Ok(verified) => prepare.ensures((verified,), result),
                Err(error) => result == Err(error),
            }
    } else {
        result == Err(conflict)
    }
}

pub open spec fn revive_renewal_result(
    stored: Option<u64>, dispatched: Option<u64>, accepted: bool,
) -> bool {
    accepted <==> stored == dispatched
}

pub open spec fn revive_image_update_followup_result(
    published: Confirmed<()>, pending_update: Option<bool>, follow: bool,
) -> bool {
    follow <==> (
        !(published is StaleFence || published is Superseded)
        && (pending_update is None || (pending_update matches Some(pending) && pending))
    )
}


#[verifier::prophetic]
pub open spec fn revive_predecessor_reservation_one_answer<C: Fn() -> bool>(
    kind: MajorOpKind, sandbox: Seq<u8>, operation: Seq<u8>, revision: u64, current: C,
) -> bool {
    cma_sandbox_domain::lease::runtime_loss::runtime_loss_revive_result(
        kind, sandbox, operation, revision, true,
    ) ==> (current.requires(()) && !(current.ensures((), true) && current.ensures((), false)))
}

#[verifier::prophetic]
pub open spec fn revive_predecessor_reservation_boot_result<'a, C: Fn() -> bool>(
    kind: MajorOpKind, sandbox: Seq<u8>, operation: Seq<u8>, revision: u64,
    boot: Option<&'a str>, current: C, result: Option<&'a str>,
) -> bool {
    if cma_sandbox_domain::lease::runtime_loss::runtime_loss_revive_result(
        kind, sandbox, operation, revision, true,
    ) && current.ensures((), true) {
        result == boot
    } else {
        result is None
    }
}


pub open spec fn revive_stopped_predecessor_result(
    controller: (&str, &str), home: (Option<&str>, &str), generation: (u64, u64),
    image: (Option<&str>, &str), version: &str, accepted: bool,
) -> bool {
    accepted <==> (controller.0@ == controller.1@
        && (home.0 matches Some(retained) && retained@ == home.1@)
        && generation.0 == generation.1
        && (image.0 matches Some(retained) && retained@ == image.1@)
        && version@.len() > 0)
}

pub open spec fn revive_predecessor_controller_result(permit: &str, retained: &str, matches: bool) -> bool {
    matches <==> (permit@ == retained@)
}


pub open spec fn revive_roster_parent_rule(
    parent: (&str, &str), roster: Seq<(&str, &str)>, accepted: bool,
) -> bool {
    accepted <==> forall|index: int| 0 <= index < roster.len() ==>
        (#[trigger] roster[index]).0@ == parent.0@ && roster[index].1@ == parent.1@
}

pub open spec fn revive_ready_notification_prefix(roster: Seq<AgentStatus>, end: int) -> Seq<usize>
    recommends 0 <= end <= roster.len()
    decreases end
{
    if end <= 0 {
        Seq::empty()
    } else {
        let index = end - 1;
        let previous = revive_ready_notification_prefix(roster, index);
        if roster[index] is Ready { previous.push(index as usize) } else { previous }
    }
}

pub open spec fn revive_ready_notification_rule(roster: Seq<AgentStatus>, selected: Seq<usize>) -> bool {
    selected == revive_ready_notification_prefix(roster, roster.len() as int)
}

pub open spec fn revive_attachment_generation_rule(
    previous: Option<u64>, runtime: u64, result: Option<u64>,
) -> bool {
    match previous {
        Some(previous) if 0 < previous < u64::MAX => {
            let next = previous as int + 1;
            let required = if next >= runtime as int { next } else { runtime as int };
            result matches Some(accepted) && accepted as int == required
        },
        _ => result is None,
    }
}

pub open spec fn revive_log_reaches(last: u64, added: int, sequence: Option<u64>) -> bool {
    let expected = last as int + added;
    if expected > u64::MAX { sequence is None }
    else { sequence matches Some(value) && value as int == expected }
}

pub open spec fn revive_agent_publication_rule<Opened, Fault>(
    agent: ReviveAgentPublicationState, runtime_generation: u64, outcome: Result<Opened, Fault>,
    plan: ReviveAgentPublication<Opened, Fault>,
) -> bool {
    let eligible = agent.status is Paused && agent.active_turn is None && !agent.has_turn_timeout
        && (agent.generation matches Some(previous) && 0 < previous < u64::MAX);
    if !eligible {
        plan is Conflict
    } else {
        match outcome {
            Ok(original) => plan matches ReviveAgentPublication::Opened { receipt, generation, sequence }
                && receipt == original
                && revive_attachment_generation_rule(agent.generation, runtime_generation, Some(generation))
                && revive_log_reaches(agent.sequence, 2, sequence),
            Err(original) => if agent.revision == u64::MAX {
                plan is Conflict
            } else {
                plan matches ReviveAgentPublication::Fault { receipt, revision, sequence }
                    && receipt == original && revision as int == agent.revision as int + 1
                    && revive_log_reaches(agent.sequence, 1, sequence)
            },
        }
    }
}

pub open spec fn revive_attachment_identity_rule(
    target: ReviveAttachmentTarget, observed: ReviveAttachment, accepted: bool,
) -> bool {
    let parent = (target.agent_parent.0@, target.agent_parent.1@)
        == (target.sandbox_parent.0@, target.sandbox_parent.1@);
    let receiver = (target.agent@, target.runtime@) == (observed.slot@, observed.runtime@)
        && (target.boot matches Some(boot) && boot@ == observed.boot@);
    let conversation = (target.conversation matches Some(id) && id@ == observed.conversation@)
        && target.generation == Some(target.expected_generation);
    accepted <==> target.status is Ready && parent && receiver
        && observed.fence != 0 && observed.operation@.len() > 0 && conversation
}

pub open spec fn revive_roster_index_rule(
    roster: Seq<&str>, requested: &str, index: Option<usize>,
) -> bool {
    match index {
        Some(index) => index < roster.len() && roster[index as int]@ == requested@
            && (forall|i: int| 0 <= i < index ==> (#[trigger] roster[i])@ != requested@),
        None => forall|i: int| 0 <= i < roster.len() ==> (#[trigger] roster[i])@ != requested@,
    }
}

pub open spec fn revive_attachment_presence_rule(
    status: AgentStatus, present: bool, accepted: bool,
) -> bool {
    accepted <==> ((status is Ready) == present)
}

pub open spec fn revive_reopened_slot_rule<S>(
    receipts: Seq<(&str, Option<&S>)>, requested: &str, selected: Option<&S>,
) -> bool {
    ||| exists|i: int| 0 <= i < receipts.len()
        && (#[trigger] receipts[i]).0@ == requested@
        && (forall|previous: int| 0 <= previous < i ==> (#[trigger] receipts[previous]).0@ != requested@)
        && selected == receipts[i].1
    ||| selected is None && (forall|i: int| 0 <= i < receipts.len() ==> (#[trigger] receipts[i]).0@ != requested@)
}

pub open spec fn retained_reopen_position_rule(
    parents: (&str, &str), status: AgentStatus, position: ReviveParticipant,
    planned: (&str, &str), previous: Option<&str>, allowed: bool,
) -> bool {
    let new_slot = previous matches Some(id) ==> id@ != position.id@;
    let exact_conversation = position.conversation matches Some(id) && id@ == planned.1@
        && id@.len() > 0;
    allowed <==> parents.0@ == parents.1@ && status is Paused && position.id@ == planned.0@
        && exact_conversation && new_slot
}

pub open spec fn revive_participant_relation(
    sandbox: &str, planned: ReviveParticipant,
    current: Option<(&str, ReviveParticipant)>,
) -> bool {
    current matches Some((parent, row))
        && parent@ == sandbox@
        && revive_participant_position_relation(planned, row)
}

pub open spec fn revive_participant_position_relation(
    planned: ReviveParticipant, row: ReviveParticipant,
) -> bool {
    (row.id@, row.owner@, row.workspace@, row.worktree@)
            == (planned.id@, planned.owner@, planned.workspace@, planned.worktree@)
        && (row.revision, row.sequence, row.generation)
            == (planned.revision, planned.sequence, planned.generation)
        && ((row.conversation, planned.conversation) matches (Some(actual), Some(expected))
            && actual@ == expected@)
}

pub open spec fn revive_participant_position_rule(
    planned: ReviveParticipant, row: ReviveParticipant, accepted: bool,
) -> bool {
    accepted <==> revive_participant_position_relation(planned, row)
}

pub open spec fn revive_publication_agent_rule<A>(
    planned: ReviveParticipant, rows: Seq<(ReviveParticipant, &A)>, selected: Option<&A>,
) -> bool {
    ||| selected is None && (forall|index: int| 0 <= index < rows.len()
        ==> (#[trigger] rows[index]).0.id@ != planned.id@)
    ||| exists|index: int| 0 <= index < rows.len() && (#[trigger] rows[index]).0.id@ == planned.id@
        && (forall|earlier: int| 0 <= earlier < index ==> (#[trigger] rows[earlier]).0.id@ != planned.id@)
        && (if revive_participant_position_relation(planned, rows[index].0) {
            selected == Some(rows[index].1)
        } else { selected is None })
}

pub open spec fn revive_participant_matches_rule(
    sandbox: &str, planned: ReviveParticipant,
    current: Option<(&str, ReviveParticipant)>, accepted: bool,
) -> bool {
    accepted <==> revive_participant_relation(sandbox, planned, current)
}

pub open spec fn revive_start_source_rule<B, H, L>(
    status: SandboxStatus, sandboxes: (&str, &str), generations: (u64, u64, u64),
    runtime_bound: bool, image: &str, source: Option<(&str, B)>, home: Option<H>, lease: Option<(MajorOpKind, L)>,
    result: Result<(B, H, L), ReviveStartRefusal>,
) -> bool {
    let held = status is Reviving && sandboxes.0@ == sandboxes.1@
        && generations.0 == generations.1 && generations.0 == generations.2 && !runtime_bound;
    if !held {
        result == Err(ReviveStartRefusal::CustodyLost)
    } else {
        match source {
            Some((stored_image, binding)) if image@ == stored_image@ => match (home, lease) {
                (Some(home), Some((MajorOpKind::ReviveSandbox, lease))) => result == Ok((binding, home, lease)),
                (None, _) => result == Err(ReviveStartRefusal::MissingHome),
                _ => result == Err(ReviveStartRefusal::CustodyLost),
            },
            _ => result == Err(ReviveStartRefusal::ChangedImage),
        }
    }
}

pub open spec fn revive_start_admission_rule<E>(
    verified_home: Result<(), E>, image: &str, generation: u64, source_generation: u64,
    result: Result<(), ReviveStartAdmissionError<E>>,
) -> bool {
    match verified_home {
        Err(error) => result == Err(ReviveStartAdmissionError::Home(error)),
        Ok(()) => if image@.len() > 0 && source_generation < generation {
            result == Ok(())
        } else { result == Err(ReviveStartAdmissionError::ChangedAdmission) },
    }
}

pub open spec fn service_access_floor_rule(scope: Option<u64>, last_grant: Option<u64>, floor: u64) -> bool {
    floor == match (scope, last_grant) {
        (Some(scope), _) => scope,
        (None, Some(grant)) => grant,
        _ => 0,
    }
}

pub open spec fn revive_active_parent_rule<Pause>(
    parent: ReviveActiveParent<Pause>, requested: &ActiveOpLease, binding: &RuntimeBinding,
    times: (Option<u64>, Option<u64>), accepted: bool,
) -> bool {
    let requested = cma_sandbox_domain::lease::lease_facts(requested);
    let current = cma_sandbox_domain::runtime_binding::exact_runtime_binding_fields(binding);
    let held = parent.status is Reviving && requested.1 is ReviveSandbox && requested.7 is Executing
        && (parent.lease matches Some(stored) && cma_sandbox_domain::lease::lease_facts(stored) == requested);
    let floor = match (parent.scope_floor, parent.last_grant_floor) {
        (Some(scope), _) => scope,
        (None, Some(grant)) => grant,
        _ => 0,
    };
    let ready = parent.home_resume_pause == Some(None)
        && cma_sandbox_domain::runtime_binding::runtime_boot_id_shape_rule(binding, true)
        && cma_runtime_wire::provider_finality::provider_finality_identifier_rule(current.1)
        && cma_runtime_wire::provider_finality::provider_finality_identifier_rule(current.2)
        && current.3 == Some(parent.generation)
        && (floor > 0 ==> (parent.credential_generation matches Some(generation)
            && generation > floor));
    let clock = times matches (Some(at), Some(bound)) && at >= bound;
    let retained = parent.suspended matches Some(previous) && {
        let previous = cma_sandbox_domain::runtime_binding::exact_runtime_binding_fields(previous);
        (current.1, current.2) == (previous.1, previous.2)
            && (previous.3 matches Some(generation) ==> parent.generation > generation)
            && current.0 is Some && current.0 != previous.0
    };
    accepted <==> held && ready && clock && retained
}

pub open spec fn revive_active_source_rule(
    status: SandboxStatus, source: Option<(&str, &str)>, handle: &str, generations: (u64, u64),
    at: Option<u64>, pending_credential: bool, result: Option<&str>,
) -> bool {
    let admissible = status is Reviving && generations.0 == generations.1
        && at is Some && !pending_credential;
    match source {
        Some((stored, image)) if admissible && stored@ == handle@ => result == Some(image),
        _ => result is None,
    }
}

pub open spec fn revive_credential_publication_rule<A>(
    current: Option<&str>, renewed: Option<(&str, A)>, queued_keys: Seq<&str>,
    result: ReviveCredentialPublication<A>,
) -> bool {
    match renewed {
        None => result is Keep,
        Some((new, _)) if (current matches Some(previous) && previous@ == new@) => result is Refuse,
        Some((_, expected)) => result matches ReviveCredentialPublication::Install { authority, revoke }
            && authority == expected
            && match current {
                None => revoke is None,
                Some(previous) => {
                    let already_queued = exists|index: int| 0 <= index < queued_keys.len()
                        && (#[trigger] queued_keys[index])@ == previous@;
                    if already_queued { revoke is None } else { revoke == Some(previous) }
                },
            },
    }
}

pub open spec fn revive_publication_event_prefix<'a, A>(
    renewed: Option<u64>, agents: Seq<(&'a A, AgentStatus)>, count: int,
) -> Seq<RevivePublicationEvent<'a, A>>
    decreases count,
{
    if count <= 0 {
        let base = seq![RevivePublicationEvent::BecameActive, RevivePublicationEvent::Revived];
        match renewed {
            Some(generation) => base.push(RevivePublicationEvent::CredentialChanged(generation)),
            None => base,
        }
    } else {
        let (agent, status) = agents[count - 1];
        revive_publication_event_prefix(renewed, agents, count - 1)
            .push(RevivePublicationEvent::AgentStatusChanged(agent, status))
    }
}

pub open spec fn revive_publication_events_rule<'a, A>(
    renewed: Option<u64>, agents: Seq<(&'a A, AgentStatus)>, events: Seq<RevivePublicationEvent<'a, A>>,
) -> bool {
    events == revive_publication_event_prefix(renewed, agents, agents.len() as int)
}

pub open spec fn revive_participant_roster_rule(
    sandbox: &str, paused_count: usize,
    positions: Seq<(ReviveParticipant, Option<(&str, ReviveParticipant)>)>, accepted: bool,
) -> bool {
    accepted <==> (paused_count == positions.len()
        && forall|i: int| 0 <= i < positions.len() ==>
            revive_participant_relation(sandbox, (#[trigger] positions[i]).0, positions[i].1))
}

pub open spec fn revive_reopened_roster_prefix<S>(
    agents: Seq<&str>, receipts: Seq<(&str, Option<&S>)>, end: int,
    selected: Seq<(usize, &S)>,
) -> bool
    recommends 0 <= end <= agents.len()
    decreases end,
{
    if end <= 0 {
        selected.len() == 0
    } else {
        let index = end - 1;
        if selected.len() > 0 && selected.last().0 == index {
            revive_reopened_slot_rule(receipts, agents[index], Some(selected.last().1))
                && revive_reopened_roster_prefix(agents, receipts, index, selected.drop_last())
        } else {
            revive_reopened_slot_rule(receipts, agents[index], None)
                && revive_reopened_roster_prefix(agents, receipts, index, selected)
        }
    }
}

pub open spec fn revive_reopened_roster_rule<S>(
    agents: Seq<&str>, receipts: Seq<(&str, Option<&S>)>, selected: Seq<(usize, &S)>,
) -> bool {
    &&& revive_reopened_roster_prefix(agents, receipts, agents.len() as int, selected)
    &&& forall|i: int| 0 <= i < selected.len() ==> (#[trigger] selected[i]).0 < agents.len()
}

pub open spec fn revive_credential_input_rule<Managed, Current>(
    admitted: Option<u64>, managed: Option<Managed>, current: Option<Current>, pending: bool,
    result: ReviveCredentialInput<Managed, Current>,
) -> bool {
    match result {
        ReviveCredentialInput::Issue { manager, generation } =>
            admitted == Some(generation) && managed == Some(manager),
        ReviveCredentialInput::Reuse(authority) =>
            admitted is None && !pending && current == Some(authority),
        ReviveCredentialInput::Refuse =>
            (admitted is Some && managed is None)
                || (admitted is None && (pending || current is None)),
    }
}

pub open spec fn retained_reopen_live_claim_rule(
    claim: RetainedReopenClaim, receiver: ReviveReceiverIdentity, now_ms: i64, accepted: bool,
) -> bool {
    let lease = cma_sandbox_domain::lease::lease_facts(claim.lease);
    let scope = match claim.attempt {
        RetainedReopenAttempt::Revive => lease.1 is ReviveSandbox && lease.7 is Executing && now_ms < lease.6,
        RetainedReopenAttempt::UpdateTarget => lease.1 is UpdateSandboxImage && lease.7 is Executing && now_ms < lease.6,
        RetainedReopenAttempt::UpdateRollback(deadline) => lease.1 is UpdateSandboxImage
            && lease.7 is FencingRollback && now_ms < deadline,
    };
    let boot = vstd::utf8::encode_utf8(receiver.boot@);
    let home = vstd::utf8::encode_utf8(receiver.home@);
    let live = scope && now_ms < lease.5
        && receiver.sandbox@.len() != 0 && receiver.generation != 0
        && cma_runtime_wire::runtime_ledger_maintenance::ledger_hex_rule(boot, 32)
        && cma_runtime_wire::runtime_status::home_identity_rule(home);
    accepted <==> live && claim.owner_epoch != 0
}

pub open spec fn retained_reopen_dispatch_rule(
    computed: (&str, &str), admitted: (&str, &str), accepted: bool,
) -> bool {
    let same_runtime = computed.0@ == admitted.0@;
    let same_payload = computed.1@ == admitted.1@;
    &&& (same_runtime && same_payload ==> accepted)
    &&& (accepted ==> same_runtime && same_payload)
}

pub open spec fn retained_reopen_publication_boot_rule<E>(
    status: Result<(), E>, dispatched_boot: &str, observed: ReviveBoot, credentials_ready: bool,
    result: Result<(), ReviveSuccessorRefusal<E>>,
) -> bool {
    match status {
        Err(error) => result == Err(ReviveSuccessorRefusal::Status(error)),
        Ok(()) => {
            let boot_ready = observed.id@ == dispatched_boot@ && observed.installation_ready && !observed.restore_pending;
            &&& (boot_ready && credentials_ready ==> result == Ok(()))
            &&& (result == Ok(()) ==> boot_ready && credentials_ready)
            &&& (result != Ok(()) ==> result == Err(ReviveSuccessorRefusal::Boot))
        }
    }
}


pub open spec fn retained_reopen_construction_rule<T, E>(
    observed: ReopenConstruction<'_, T, E>, step: ReopenConstructionStep<'_, T, E>,
) -> bool {
    match observed {
        ReopenConstruction::Claim(claim, receiver, now) => {
            let live = retained_reopen_live_claim_rule(claim, receiver, now, true);
            &&& (step is DeriveKey <==> live)
            &&& (step is InvalidClaim <==> !live)
        }
        ReopenConstruction::Key(origin, supplied, admitted, fence) => {
            let exact = origin > 0 && (supplied matches Some(key) && key@ == admitted@);
            &&& (step == (ReopenConstructionStep::ReadRoster {
                key: admitted, write_fence: fence, originating_fence: origin,
            }) <==> exact)
            &&& (step is ChangedOrigin <==> !exact)
        }
        ReopenConstruction::Tombstones(result) => match result {
            Ok(material) => step == ReopenConstructionStep::Build(material),
            Err(error) => step == ReopenConstructionStep::InvalidTombstones(error),
        },
    }
}

pub open spec fn retained_reopen_roster_row<A, P>(
    sandbox: &str, rows: Seq<(&str, ReopenRosterRow<'_, A, P>)>, index: int,
) -> bool {
    let (id, row) = rows[index];
    let previous = if index > 0 { Some(rows[index - 1].0) } else { None };
    id@ == row.position.id@
        && retained_reopen_position_rule((row.parent, sandbox), row.status, row.position, row.planned, previous, true)
}

pub open spec fn retained_reopen_roster_rule<A, P>(
    sandbox: &str, incoming: Seq<(&str, ReopenRosterRow<'_, A, P>)>,
    ordered: Seq<(&str, ReopenRosterRow<'_, A, P>)>, accepted: bool,
) -> bool {
    &&& ordered_permutation(incoming, ordered)
    &&& (accepted <==> forall |i: int| 0 <= i < ordered.len()
        ==> #[trigger] retained_reopen_roster_row(sandbox, ordered, i))
}

pub open spec fn valid_reopen_tombstone(home: &str, entry: (&str, &str, &str)) -> bool {
    let path = vstd::utf8::encode_utf8(entry.0@);
    entry.2@ == home@ && entry.1@.len() > 0 && path.len() > 0 && path[0] == b'/'
}

pub open spec fn valid_reopen_tombstones(home: &str, entries: Seq<(&str, &str, &str)>, end: int) -> bool {
    forall |i: int| 0 <= i < end ==> valid_reopen_tombstone(home, #[trigger] entries[i])
}

pub open spec fn retained_directory_prefix(entries: Seq<(&str, &str, &str)>, end: int) -> Seq<usize>
    decreases end,
{
    if end <= 0 {
        Seq::empty()
    } else {
        let index = end - 1;
        let previous = retained_directory_prefix(entries, index);
        if index == 0 || (entries[index - 1].0@, entries[index - 1].1@)
            != (entries[index].0@, entries[index].1@) {
            previous.push(index as usize)
        } else {
            previous
        }
    }
}

pub open spec fn retained_reopen_tombstones_rule(
    home: &str, entries: Seq<(&str, &str, &str)>, result: Option<Vec<usize>>,
) -> bool {
    &&& (result is Some <==> valid_reopen_tombstones(home, entries, entries.len() as int))
    &&& (result matches Some(positions) ==> positions@ == retained_directory_prefix(entries, entries.len() as int))
    &&& (result matches Some(positions) ==> forall |i: int| 0 <= i < positions@.len()
        ==> #[trigger] positions@[i] < entries.len())
}


pub open spec fn retained_reopen_verify_rule<E>(
    observed: ReopenVerification<'_, E>, step: ReopenVerificationStep<E>,
) -> bool {
    match observed {
        ReopenVerification::Custody { admitted, observed, now_ms, identity } => {
            &&& (step is CheckReceipt <==> retained_reopen_custody_rule(admitted, observed, now_ms, identity, Ok(())))
            &&& (step is Custody <==> !retained_reopen_custody_rule(admitted, observed, now_ms, identity, Ok(())))
            &&& (step matches ReopenVerificationStep::Custody(error)
                ==> retained_reopen_custody_rule(admitted, observed, now_ms, identity, Err(error)))
        }
        ReopenVerification::Receipt(result) => match result {
            Ok(()) => step is Pair,
            Err(error) => step == ReopenVerificationStep::Receipt(error),
        },
    }
}

pub open spec fn retained_reopen_pairs_rule<'a, P, O>(
    positions: Seq<P>, outcomes: Seq<O>, pairs: Seq<(&'a P, &'a O)>,
) -> bool {
    &&& pairs.len() <= positions.len() && pairs.len() <= outcomes.len()
    &&& (pairs.len() == positions.len() || pairs.len() == outcomes.len())
    &&& forall |i: int| 0 <= i < pairs.len() ==> #[trigger] pairs[i] == (&positions[i], &outcomes[i])
}

pub open spec fn retained_paused_prefix(statuses: Seq<AgentStatus>, end: int) -> Seq<usize>
    decreases end,
{
    if end <= 0 {
        Seq::empty()
    } else {
        let index = end - 1;
        let prior = retained_paused_prefix(statuses, index);
        if statuses[index] is Paused { prior.push(index as usize) } else { prior }
    }
}

pub open spec fn retained_reopen_paused_rule(statuses: Seq<AgentStatus>, selected: Seq<usize>) -> bool {
    &&& selected == retained_paused_prefix(statuses, statuses.len() as int)
    &&& forall |i: int| 0 <= i < selected.len() ==> #[trigger] selected[i] < statuses.len()
}

pub open spec fn retained_reopen_publication_rule<T, E>(
    observation: ReopenPublication<'_, T, E>, step: ReopenPublicationStep<T, E>,
) -> bool {
    match observation {
        ReopenPublication::Handle(runtime, current) => {
            &&& (step is Verify <==> runtime@ == current@)
            &&& (step is ChangedHandle <==> runtime@ != current@)
        }
        ReopenPublication::Verified(result) => match result {
            Ok(material) => step == ReopenPublicationStep::CheckRoster(material),
            Err(error) => step == ReopenPublicationStep::InvalidReceipt(error),
        },
        ReopenPublication::Roster { sandbox, paused_count, positions, material } => {
            let exact = revive_participant_roster_rule(sandbox, paused_count, positions@, true);
            &&& (step == ReopenPublicationStep::Publish(material) <==> exact)
            &&& (step is ChangedRoster <==> !exact)
        }
    }
}


pub open spec fn retained_reopen_admission_rule<R, D, T, E>(
    observation: ReopenAdmission<R, D, T, E>,
    step: ReopenAdmissionStep<R, D, T, E>,
) -> bool {
    match observation {
        ReopenAdmission::Receiver(Ok(receiver)) => step == ReopenAdmissionStep::Encode(receiver),
        ReopenAdmission::Receiver(Err(error)) => step == ReopenAdmissionStep::Refused(error),
        ReopenAdmission::Payload(Ok(dispatch)) => step == ReopenAdmissionStep::Confirm(dispatch),
        ReopenAdmission::Payload(Err(error)) => step == ReopenAdmissionStep::Refused(error),
        ReopenAdmission::Durable(Confirmed::Applied(())) | ReopenAdmission::Durable(Confirmed::Replayed(())) => step is Stop,
        ReopenAdmission::Durable(Confirmed::StaleFence | Confirmed::Superseded) => step is Lost,
        ReopenAdmission::Stopped(Ok(())) => step is Send,
        ReopenAdmission::Stopped(Err(error)) => step == ReopenAdmissionStep::Refused(error),
        ReopenAdmission::Finished(Some(receipt)) => step == ReopenAdmissionStep::Complete(receipt),
        ReopenAdmission::Finished(None) => step is Lost,
    }
}

pub open spec fn retained_reopen_delivery_rule<P, T, E>(
    observation: ReopenDelivery<P, T, E>,
    step: ReopenDeliveryStep<P, T, E>,
) -> bool {
    match observation {
        ReopenDelivery::Prepared(Ok(Some(receiver))) => step == ReopenDeliveryStep::Run(receiver),
        ReopenDelivery::Prepared(Ok(None)) => step is Direct,
        ReopenDelivery::Prepared(Err(error)) => step == ReopenDeliveryStep::Refused(error),
        ReopenDelivery::Completed(Some(receipt)) => step == ReopenDeliveryStep::Complete(receipt),
        ReopenDelivery::Completed(None) => step is Lost,
        ReopenDelivery::Confirmed(Ok(Some(Ok(receipt)))) => step == ReopenDeliveryStep::Return(receipt),
        ReopenDelivery::Confirmed(Ok(Some(Err(error)))) => step == ReopenDeliveryStep::Refused(error),
        ReopenDelivery::Confirmed(Err(error)) => step == ReopenDeliveryStep::Refused(error),
        ReopenDelivery::Confirmed(Ok(None)) => step is Lost,
    }
}

pub open spec fn retained_reopen_send_rule<D, R, S, T, E>(
    observation: ReopenSend<'_, D, R, S, T, E>,
    step: ReopenSendStep<D, R, S, T, E>,
) -> bool {
    match observation {
        ReopenSend::Encoded(Ok(dispatch)) => step == ReopenSendStep::Compare(dispatch),
        ReopenSend::Encoded(Err(error)) => step == ReopenSendStep::Refused(error),
        ReopenSend::Dispatch(computed, admitted) => {
            let exact = retained_reopen_dispatch_rule(computed, admitted, true);
            &&& (step is ReadReceiver <==> exact)
            &&& (step is ChangedDispatch <==> !exact)
        },
        ReopenSend::Receiver(Some(receiver)) => step == ReopenSendStep::Transmit(receiver),
        ReopenSend::Receiver(None) => step is MissingReceiver,
        ReopenSend::Transmitted(Ok(response)) => step == ReopenSendStep::CheckReceipt(response),
        ReopenSend::Transmitted(Err(error)) => step == ReopenSendStep::Refused(error),
        ReopenSend::Receipt(Ok(Some(status))) => step == ReopenSendStep::Observe(status),
        ReopenSend::Receipt(Ok(None)) => step is Fetch,
        ReopenSend::Receipt(Err(error)) => step == ReopenSendStep::Refused(error),
        ReopenSend::Fetched(Ok(status)) => step == ReopenSendStep::UseFetched(status),
        ReopenSend::Fetched(Err(error)) => step == ReopenSendStep::Refused(error),
        ReopenSend::Validated(Ok(receipt)) => step == ReopenSendStep::Complete(receipt),
        ReopenSend::Validated(Err(error)) => step == ReopenSendStep::Refused(error),
    }
}

pub open spec fn retained_reopen_agent_postimage_rule<'a, A, O, F, T, E>(
    observation: ReopenAgentPostimage<'a, A, O, F, T, E>,
    step: ReopenAgentPostimageStep<'a, A, O, F, T, E>,
) -> bool {
    match observation {
        ReopenAgentPostimage::Selected { current: None, .. } => step is Conflict,
        ReopenAgentPostimage::Selected { current: Some((current, state)), generation, outcome, at } => {
            let conflict = revive_agent_publication_rule(state, generation, outcome, ReviveAgentPublication::Conflict);
            &&& (step is Conflict <==> conflict)
            &&& (step is Open || step is Fail || step is Conflict)
            &&& (step matches ReopenAgentPostimageStep::Open {
                    current: row, expected_revision, at: time, receipt, generation: target, sequence, from, to,
                } ==> row == current && expected_revision == state.revision && time == at && from == state.status
                    && to is Ready
                    && revive_agent_publication_rule(state, generation, outcome, ReviveAgentPublication::Opened {
                        receipt, generation: target, sequence,
                    }))
            &&& (step matches ReopenAgentPostimageStep::Fail {
                    current: row, expected_revision, at: time, receipt, revision, sequence, from, to,
                } ==> row == current && expected_revision == state.revision && time == at && from == state.status
                    && to is Failed
                    && revive_agent_publication_rule(state, generation, outcome, ReviveAgentPublication::Fault {
                        receipt, revision, sequence,
                    }))
        },
        ReopenAgentPostimage::Applied(Err(error), _) => step == ReopenAgentPostimageStep::Model(error),
        ReopenAgentPostimage::Applied(Ok(_), None) => step is SequenceConflict,
        ReopenAgentPostimage::Applied(Ok(agent), Some(sequence)) => step == ReopenAgentPostimageStep::SetSequence(agent, sequence),
        ReopenAgentPostimage::Validated(Err(error), _) => step == ReopenAgentPostimageStep::Model(error),
        ReopenAgentPostimage::Validated(Ok(()), material) => step == ReopenAgentPostimageStep::Publish(material),
    }
}

pub open spec fn retained_paused_last(rows: Seq<&str>, index: int) -> bool {
    forall |later: int| index < later < rows.len() ==> (#[trigger] rows[later])@ != rows[index]@
}

pub open spec fn retained_paused_count(rows: Seq<&str>, end: int) -> int
    decreases end,
{
    if end <= 0 {
        0
    } else {
        let index = end - 1;
        retained_paused_count(rows, index) + if retained_paused_last(rows, index) { 1 } else { 0 }
    }
}

pub open spec fn retained_paused_selection(rows: Seq<&str>, key: &str, selected: Option<usize>) -> bool {
    match selected {
        None => forall |i: int| 0 <= i < rows.len() ==> (#[trigger] rows[i])@ != key@,
        Some(index) => index < rows.len() && rows[index as int]@ == key@
            && retained_paused_last(rows, index as int),
    }
}

pub open spec fn retained_reopen_paused_lookup_rule(
    rows: Seq<&str>, requested: Seq<&str>, result: (usize, Vec<Option<usize>>),
) -> bool {
    &&& result.0 as int == retained_paused_count(rows, rows.len() as int)
    &&& result.1@.len() == requested.len()
    &&& forall |i: int| 0 <= i < requested.len()
        ==> retained_paused_selection(rows, requested[i], #[trigger] result.1@[i])
}

pub open spec fn retained_reopen_origin_rule(fence: u64, origin: Option<u64>) -> bool {
    &&& (origin is None <==> fence == 0)
    &&& (origin == Some(fence) <==> fence > 0)
}
}
