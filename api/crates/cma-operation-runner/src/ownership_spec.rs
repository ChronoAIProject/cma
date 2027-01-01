verus! {

pub open spec fn transport_observation_scope_result<E>(
    observed: Option<Result<(), E>>, result: Result<(), E>,
) -> bool {
    &&& (result is Ok <==> observed is None || (observed matches Some(Ok(_))))
    &&& (result matches Err(error) ==> observed == Some(Err(error)))
}

pub open spec fn serving_member(member: Member, id: &str, now: i64) -> bool {
    member.instance_id@ == id@ && !member.draining
        && member.protocol == PROTOCOL_VERSION && now < member.expires_at_ms
}

pub open spec fn serving_member_expiry_result(sample: &Membership, id: &str, result: Option<i64>) -> bool {
    match result {
        Some(until) => exists |i: int| 0 <= i < sample.members@.len()
            && serving_member(#[trigger] sample.members@[i], id, sample.now_ms)
            && until == sample.members@[i].expires_at_ms
            && (forall |j: int| 0 <= j < i ==>
                !serving_member(#[trigger] sample.members@[j], id, sample.now_ms)),
        None => forall |i: int| 0 <= i < sample.members@.len() ==>
            !serving_member(#[trigger] sample.members@[i], id, sample.now_ms),
    }
}

pub open spec fn live_owner_lifetime_result(expected: OwnerIdentity<'_>, observed: OwnerIdentity<'_>,
    now: i64, member_until: i64, owner_until: i64, result: Option<u64>) -> bool {
    let remaining = (if member_until <= owner_until { member_until } else { owner_until }) as int - now as int;
    let exact = (expected.agent_id@, expected.instance_id@, expected.epoch, expected.protocol)
        == (observed.agent_id@, observed.instance_id@, observed.epoch, observed.protocol);
    &&& (result is Some <==> exact && 0 < remaining <= i64::MAX)
    &&& (result matches Some(ms) ==> ms as int == remaining)
}

pub open spec fn lease_span_live_result(remaining_ns: i128, result: bool) -> bool {
    result <==> remaining_ns > 0
}

pub open spec fn lease_span_minimum_result(remaining_ns: u128, minimum_ns: u128, result: bool) -> bool {
    !result <==> remaining_ns <= minimum_ns
}

pub open spec fn signed_duration_difference_ns_result(
    ahead: (u64, u32), behind: (u64, u32), result: i128,
) -> bool {
    (result as int) + (behind.0 as int) * 1_000_000_000 + (behind.1 as int)
        == (ahead.0 as int) * 1_000_000_000 + (ahead.1 as int)
}

pub open spec fn local_work_completion_result<Deadline, Output>(
    deadline: Option<Deadline>, output: Output, result: Result<Output, OwnershipError>,
) -> bool {
    &&& (result is Ok <==> deadline is Some)
    &&& (result is Ok ==> result->Ok_0 == output)
    &&& (result is Err ==> result->Err_0 is Stale)
}

pub open spec fn local_work_admission_result(live: bool, count: usize, result: LocalWorkAdmission) -> bool {
    &&& (result is Refuse <==> !live)
    &&& (result is Overflow <==> live && count == usize::MAX)
    &&& (result is Admit <==> live && count < usize::MAX)
    &&& (result matches LocalWorkAdmission::Admit(next) ==> next as int == (count as int) + 1)
}

pub open spec fn local_work_release_result(count: usize, result: Option<usize>) -> bool {
    &&& (result is None <==> count == 0)
    &&& (result matches Some(next) ==> (next as int) + 1 == count as int)
}

pub open spec fn retry_evidence_action_result<Evidence>(
    retained: Option<Evidence>, registered: usize, action: RetryEvidenceAction<Evidence>,
) -> bool {
    &&& (action is Reuse <==> retained is Some)
    &&& (action matches RetryEvidenceAction::Reuse(evidence) ==> retained == Some(evidence))
    &&& (action is Install <==> retained is None && registered == 0)
    &&& (action is Refuse <==> retained is None && registered != 0)
}

pub open spec fn owner_identity_result(
    admitted: OwnerIdentity<'_>, received: OwnerIdentity<'_>, result: bool,
) -> bool {
    result == ((admitted.agent_id@, admitted.instance_id@, admitted.epoch, admitted.protocol)
        == (received.agent_id@, received.instance_id@, received.epoch, received.protocol))
}

pub open spec fn acquisition_placement_result(
    requested: AcquisitionPlacement<'_>, captured: Option<AcquisitionPlacement<'_>>, result: bool,
) -> bool {
    result <==> (captured matches Some(placement)
        && (requested.agent.0@, requested.sandbox.0@)
            == (placement.agent.0@, placement.sandbox.0@))
}

pub open spec fn late_acquisition_readback_result(
    granted: (OwnerIdentity<'_>, i64), readback: Option<(OwnerIdentity<'_>, i64)>, result: bool,
) -> bool {
    result <==> (readback matches Some((owner, expires_at_ms))
        && owner_identity_result(granted.0, owner, true) && granted.1 <= expires_at_ms)
}

pub open spec fn renewal_receipt_result(
    admitted: OwnerIdentity<'_>, received: OwnerIdentity<'_>, expires_at_ms: i64, result: RenewalReceipt,
) -> bool {
    let exact_owner = owner_identity_result(admitted, received, true);
    &&& (result is WrongOwner <==> !exact_owner)
    &&& (result is InvalidDeadline <==> exact_owner && expires_at_ms <= 0)
    &&& (result is Accepted <==> exact_owner && expires_at_ms > 0)
}

pub open spec fn renewal_admission_result(
    current: bool, retained: Option<bool>, result: RenewalAdmission,
) -> bool {
    &&& (result is Refuse <==> !current)
    &&& (result is Start <==> current && retained is None)
    &&& (result is Reuse <==> current && retained == Some(false))
    &&& (result is Replace <==> current && retained == Some(true))
}

pub open spec fn renewal_lifetime_result(
    sample_ms: i64, expires_ms: i64, result: Option<u64>,
) -> bool {
    let delta = expires_ms as int - sample_ms as int;
    &&& (result is Some <==> 0 < delta <= i64::MAX as int)
    &&& (result matches Some(lifetime) ==> sample_ms as int + lifetime as int == expires_ms as int)
}

pub open spec fn local_renewal_result<Deadline>(
    live: bool, proposed: SampledDeadline<Deadline>, result: LocalRenewal<Deadline>,
) -> bool {
    &&& (result is Preserve <==> !live)
    &&& (result is Revoke <==> live && proposed.remaining_ns <= 0)
    &&& (result is SetDeadline <==> live && proposed.remaining_ns > 0)
    &&& (result matches LocalRenewal::SetDeadline(deadline) ==> proposed.deadline == deadline)
}

pub open spec fn observation_admission_result(
    previous: Option<OwnerIdentity<'_>>, received: OwnerIdentity<'_>,
    count: usize, limit: usize, result: bool,
) -> bool {
    !result <==> count >= limit
        || (previous matches Some(owner) && owner_identity_result(owner, received, false))
}

pub open spec fn acquisition_identity_result(
    agent_id: &str, instance_id: &str, protocol: u32, received: OwnerIdentity<'_>, result: bool,
) -> bool {
    result == ((received.agent_id@, received.instance_id@, received.protocol)
        == (agent_id@, instance_id@, protocol) && received.epoch != 0)
}

pub open spec fn owner_renewal_gate_result<Deadline>(
    member: RenewalMemberState, deadline: Option<Deadline>, result: OwnerRenewalGate<Deadline>,
) -> bool {
    let skipped = (member matches RenewalMemberState::Draining { planned_legacy_stop: true, obsolete }
        && (deadline is Some || obsolete))
        || (member matches RenewalMemberState::Serving { obsolete: true });
    let granted = member matches RenewalMemberState::Serving { obsolete: false } && deadline is Some;
    &&& (result is Skip <==> skipped)
    &&& (result is Proceed <==> granted)
    &&& (result is Refuse <==> !skipped && !granted)
    &&& (result matches OwnerRenewalGate::Proceed(until) ==> deadline == Some(until))
}

pub open spec fn newer_acquisition_result(acquired: u64, retained: u64, result: bool) -> bool {
    !result <==> acquired <= retained
}

pub open spec fn acquired_custody_result(
    acquired: u64, retained: Option<u64>, receiver_epoch: Option<u64>, result: AcquiredCustody,
) -> bool {
    let keep = retained matches Some(epoch) && acquired <= epoch;
    let superseded = receiver_epoch matches Some(epoch) && acquired < epoch;
    &&& (result is KeepRetained <==> keep)
    &&& (result is RemoveSuperseded <==> !keep && superseded)
    &&& (result is Continue <==> !keep && !superseded)
}

pub open spec fn next_acquisition_publication_result<Deadline>(
    deadline: Option<Deadline>, facts: AcquisitionPublicationObservations,
    result: AcquisitionPublication<Deadline>,
) -> bool {
    let can_sample_owner = deadline is Some && facts.allowed;
    let can_sample_member = can_sample_owner
        && (facts.owner_remaining_ns matches Some(remaining) && remaining > 0);
    let can_sample_draining = can_sample_member
        && (facts.member_remaining_ns matches Some(remaining) && remaining > 0);
    let can_sample_failure = can_sample_draining && facts.draining == Some(false);
    let can_sample_dependency = can_sample_failure && facts.failed == Some(false);
    let can_sample_heartbeats = can_sample_dependency && facts.dependency_held == Some(false);
    match result {
        AcquisitionPublication::SampleOwner(until) =>
            can_sample_owner && facts.owner_remaining_ns is None && deadline == Some(until),
        AcquisitionPublication::SampleMember => can_sample_member && facts.member_remaining_ns is None,
        AcquisitionPublication::SampleDraining => can_sample_draining && facts.draining is None,
        AcquisitionPublication::SampleFailure => can_sample_failure && facts.failed is None,
        AcquisitionPublication::SampleDependency => can_sample_dependency && facts.dependency_held is None,
        AcquisitionPublication::SampleHeartbeats => can_sample_heartbeats && facts.skipped_heartbeats is None,
        AcquisitionPublication::Publish(until) =>
            can_sample_heartbeats && facts.skipped_heartbeats == Some(0) && deadline == Some(until),
        AcquisitionPublication::Refuse(reason) => match reason {
            AcquisitionRefusal::UnconfirmedDeadline => deadline is None,
            AcquisitionRefusal::PublicationDisabled => deadline is Some && !facts.allowed,
            AcquisitionRefusal::OwnerExpired => can_sample_owner
                && (facts.owner_remaining_ns matches Some(remaining) && remaining <= 0),
            AcquisitionRefusal::MemberExpired => can_sample_member
                && (facts.member_remaining_ns matches Some(remaining) && remaining <= 0),
            AcquisitionRefusal::Draining => can_sample_draining && facts.draining == Some(true),
            AcquisitionRefusal::CoordinatorFailed => can_sample_failure && facts.failed == Some(true),
            AcquisitionRefusal::DependencyHeld => can_sample_dependency && facts.dependency_held == Some(true),
            AcquisitionRefusal::HeartbeatSkipped => can_sample_heartbeats
                && (facts.skipped_heartbeats matches Some(count) && count > 0),
        },
    }
}

pub open spec fn acquisition_publication_result<Deadline>(
    deadline: Option<SampledDeadline<Deadline>>, facts: AcquisitionPublicationFacts,
    result: Result<Deadline, AcquisitionRefusal>,
) -> bool {
    let owner_live = deadline matches Some(sample) && sample.remaining_ns > 0;
    let member_live = facts.member_remaining_ns matches Some(remaining) && remaining > 0;
    let heartbeat_confirmed = facts.skipped_heartbeats == 0;
    let evidence = seq![
        deadline is Some, facts.allowed, owner_live, member_live, facts.serving,
        facts.coordinator_healthy, facts.dependency_ready, heartbeat_confirmed,
    ];
    match result {
        Ok(until) => (deadline matches Some(sample) && sample.deadline == until) && facts.allowed && owner_live && member_live
            && facts.serving && facts.coordinator_healthy && facts.dependency_ready
            && heartbeat_confirmed,
        Err(refusal) => {
            let gate: int = match refusal {
                AcquisitionRefusal::UnconfirmedDeadline => 0,
                AcquisitionRefusal::PublicationDisabled => 1,
                AcquisitionRefusal::OwnerExpired => 2,
                AcquisitionRefusal::MemberExpired => 3,
                AcquisitionRefusal::Draining => 4,
                AcquisitionRefusal::CoordinatorFailed => 5,
                AcquisitionRefusal::DependencyHeld => 6,
                AcquisitionRefusal::HeartbeatSkipped => 7,
            };
            &&& !evidence[gate]
            &&& (gate >= 1 ==> evidence[0])
            &&& (gate >= 2 ==> evidence[1])
            &&& (gate >= 3 ==> evidence[2])
            &&& (gate >= 4 ==> evidence[3])
            &&& (gate >= 5 ==> evidence[4])
            &&& (gate >= 6 ==> evidence[5])
            &&& (gate >= 7 ==> evidence[6])
        }
    }
}

pub open spec fn legacy_cancelled_successor_result(
    retained: u64, observed: Option<u64>, result: Option<u64>,
) -> bool {
    &&& (result is Some <==> (observed matches Some(epoch) && retained < epoch))
    &&& (result is Some ==> result == observed)
}

pub open spec fn legacy_unconfirmed_may_forget_result(
    retained: OwnerIdentity<'_>, observed: Option<OwnerIdentity<'_>>, result: bool,
) -> bool {
    !result <==> (observed matches Some(owner) && owner_identity_result(retained, owner, true))
}

pub open spec fn successor_observation_result(
    agent_id: &str, retained_epoch: u64, protocol: u32,
    observed: Option<(OwnerIdentity<'_>, i64)>, result: SuccessorObservation,
) -> bool {
    let admissible = observed matches Some((owner, expiry))
        && owner.agent_id@ == agent_id@ && owner.instance_id@.len() > 0
        && owner.protocol == protocol && owner.epoch > 0 && expiry > 0;
    let replacement = observed matches Some((owner, _)) && owner.epoch > retained_epoch;
    &&& (result is Invalid <==> observed is Some && !admissible)
    &&& (result is Superseded <==> admissible && replacement)
    &&& (result is Retain <==> observed is None || (admissible && !replacement))
    &&& (result matches SuccessorObservation::Superseded(epoch) ==>
        (observed matches Some((owner, _)) && owner.epoch == epoch))
}

pub open spec fn lifecycle_frame_key(frame: LifecycleClaimFrame<'_>) -> (LifecycleResource, Seq<char>, Seq<char>) {
    (frame.resource, frame.resource_id@, frame.status@)
}

pub open spec fn lifecycle_claim_equal_result(
    prior: LifecycleClaimFrame<'_>, received: LifecycleClaimFrame<'_>, result: bool,
) -> bool {
    result == (lifecycle_frame_key(prior) == lifecycle_frame_key(received)
        && cma_sandbox_domain::lease::lease_facts(prior.lease)
           == cma_sandbox_domain::lease::lease_facts(received.lease))
}

pub open spec fn lifecycle_watch_action_result(
    retained: LifecycleClaimFrame<'_>, current: Option<LifecycleClaimFrame<'_>>,
    next: LifecycleClaimFrame<'_>, result: LifecycleWatchAction,
) -> bool {
    let last_fence = cma_sandbox_domain::lease::lease_facts(retained.lease).2;
    let next_fence = cma_sandbox_domain::lease::lease_facts(next.lease).2;
    let repeated = next_fence >= last_fence && (current matches Some(live)
        && lifecycle_claim_equal_result(live, next, true));
    let rollback = lifecycle_frame_key(retained) == lifecycle_frame_key(next)
        && cma_sandbox_domain::lease::lease_rollback_confirmation_rule(retained.lease, next.lease, true);
    &&& (result is Reuse <==> repeated)
    &&& (result is Replace <==> !repeated && (next_fence > last_fence || rollback))
    &&& (result is Refuse <==> !repeated && !(next_fence > last_fence || rollback))
}

pub open spec fn lifecycle_renewal_due_result(
    now_ms: Option<i64>, threshold_ms: Option<i64>, expiry_ms: i64,
    fresh_bound_ms: i64, result: bool,
) -> bool {
    !result <==> (now_ms matches Some(now) && threshold_ms matches Some(threshold)
        && {
            let delta = expiry_ms as int - now as int;
            let remaining = if delta < i64::MIN as int { i64::MIN as int }
                else if delta > i64::MAX as int { i64::MAX as int } else { delta };
            remaining > threshold as int && remaining <= fresh_bound_ms as int
        })
}

pub open spec fn lifecycle_confirmation_result(
    submitted: LifecycleClaimFrame<'_>, received: LifecycleClaimFrame<'_>,
    duplicate: bool, maximum_step_ms: u64, result: bool,
) -> bool {
    let old = cma_sandbox_domain::lease::lease_facts(submitted.lease);
    let new = cma_sandbox_domain::lease::lease_facts(received.lease);
    let extension = new.5 as int - old.5 as int;
    result == (!duplicate && lifecycle_frame_key(submitted) == lifecycle_frame_key(received)
        && cma_sandbox_domain::lease::lease_renews_rule(submitted.lease, received.lease, true)
        && extension <= maximum_step_ms as int
        && ((old.7 is Executing && extension > 0) ==> new.5 as int <= old.6 as int + maximum_step_ms as int))
}

pub open spec fn batch_readback_result<Deadline>(
    mode: BatchReadbackMode, evidence: BatchReadbackEvidence<Deadline>,
    result: BatchReadbackAction<Deadline>,
) -> bool {
    let contain = evidence is Missing || (mode is ConfirmUnacknowledgedWrite
        && (evidence matches BatchReadbackEvidence::OwnerLive { remaining_ns, observed_remaining_ns, .. }
            && observed_remaining_ns < remaining_ns));
    let retry = evidence is OwnerLive && mode is RetryPartialBatch;
    &&& (result is Contain <==> contain)
    &&& (result is Retry <==> retry)
    &&& (result is Preserve <==> !contain && !retry)
    &&& (result matches BatchReadbackAction::Retry(until) ==>
        (evidence matches BatchReadbackEvidence::OwnerLive { deadline, .. } && until == deadline))
}

pub open spec fn missing_receiver_result(
    local_drained: bool, confirmation: ReceiverConfirmationCustody, contains_failures: bool,
    result: MissingReceiverAction,
) -> bool {
    let can_retry = local_drained && confirmation is NeverSent;
    &&& (result is KeepForRetry <==> can_retry)
    &&& (result is RecordInvalid <==> !can_retry && contains_failures)
    &&& (result is ReportUnsettled <==> !can_retry && !contains_failures)
}

pub open spec fn receiver_registration_result(
    confirmation: Option<ReceiverConfirmationCustody>, count: usize, limit: usize, result: ReceiverRegistration,
) -> bool {
    &&& (result is Insert <==> confirmation is None && count < limit)
    &&& (result is ReplaceUnsent <==> confirmation == Some(ReceiverConfirmationCustody::NeverSent))
    &&& (result is Preserve <==> confirmation is Some && confirmation != Some(ReceiverConfirmationCustody::NeverSent))
    &&& (result is Refuse <==> confirmation is None && count >= limit)
}

pub open spec fn receiver_handshake_result(event: ReceiverHandshake, result: ReceiverHandshakeAction) -> bool {
    let prior_is_never_sent = event == ReceiverHandshake::Observe(Some(ReceiverConfirmationCustody::NeverSent));
    let can_send = event == (ReceiverHandshake::BeginConfirmation { current: true, registered: true });
    let can_acknowledge = event == (ReceiverHandshake::AcknowledgeConfirmation { current: true, registered: true });
    &&& (result is RecordObservation <==> prior_is_never_sent)
    &&& (result is RecordPossibleDelivery <==> can_send)
    &&& (result is RefuseConfirmation <==> event is BeginConfirmation && !can_send)
    &&& (result is RecordAcknowledgement <==> can_acknowledge)
    &&& (result is Ignore <==> !(event is BeginConfirmation) && !prior_is_never_sent && !can_acknowledge)
}

pub open spec fn heartbeat_receipt_result(current_ns: i128, captured_ns: i128, result: bool) -> bool {
    !result <==> current_ns <= 0 || current_ns != captured_ns
}

pub open spec fn heartbeat_write_window_result(
    remaining_ns: u128, prior_failures: u32, store_ms: u64,
    response_ns: u64, result: HeartbeatWriteWindow,
) -> bool {
    let available = remaining_ns as int;
    let response = response_ns as int;
    let store = store_ms as int * 1_000_000;
    let shares = prior_failures == 0 && 2 * response <= available < store + response;
    let budget_share = (store_ms as int / 2) * 1_000_000;
    let latch = (prior_failures == 0 && available < response + 250_000_000)
        || (prior_failures == 1 && available < response + 500_000_000)
        || (prior_failures >= 2 && available < response + 1_000_000_000);
    &&& (result is ShareLease <==> shares)
    &&& (result matches HeartbeatWriteWindow::ShareLease { reserve_ns } ==>
        reserve_ns as int <= available / 2 && reserve_ns as int <= budget_share
        && (reserve_ns as int == available / 2 || reserve_ns as int == budget_share || reserve_ns == u64::MAX))
    &&& (result matches HeartbeatWriteWindow::UseStoreBudget { latch_final } ==>
        latch_final == latch)
}

pub open spec fn heartbeat_attempt_admission_result(
    final_attempted: bool, remaining_ns: Option<i128>, result: HeartbeatAttemptAdmission,
) -> bool {
    let expired = remaining_ns matches Some(span) && span <= 0;
    &&& (result is Refuse <==> final_attempted || expired)
    &&& (result is ReadSpan <==> !final_attempted && remaining_ns is None)
    &&& (result matches HeartbeatAttemptAdmission::Live(span) ==> !final_attempted
        && span > 0 && (remaining_ns matches Some(observed) && (observed as int) == (span as int)))
}

pub open spec fn heartbeat_retry_wake_bound_result(
    proposed_ns: i128, final_window_ns: i128, result: HeartbeatWakeBound,
) -> bool {
    let live = proposed_ns > 0 && final_window_ns > 0;
    &&& (result is Now <==> !live)
    &&& (result is Proposed <==> live && proposed_ns <= final_window_ns)
    &&& (result is FinalWindow <==> live && final_window_ns < proposed_ns)
}

pub open spec fn heartbeat_episode_start_result(
    retained: bool, generation: u64, result: HeartbeatEpisodeStart,
) -> bool {
    &&& (result is Keep <==> retained)
    &&& (result is Exhausted <==> !retained && generation == u64::MAX)
    &&& (result is Start <==> !retained && generation < u64::MAX)
    &&& (result matches HeartbeatEpisodeStart::Start(next) ==> next as int == generation as int + 1)
}

pub open spec fn authority_signal_result<Deadline, Mark, Reason>(
    observation: AuthorityObservation<Deadline, Mark>, signal: AuthoritySignal<Reason>,
    result: AuthoritySignalAction<Deadline, Mark, Reason>,
) -> bool {
    let expired = (observation matches AuthorityObservation::Live { remaining_ns, .. } && remaining_ns <= 0);
    let live = observation is Live && !expired;
    let repeat = observation is ReceiverCancelled && signal is CancelReceiver;
    &&& (result is Expire <==> expired)
    &&& (result matches AuthoritySignalAction::Expire { until, heartbeat_mark } ==>
        observation matches AuthorityObservation::Live { until: original, heartbeat_mark: mark, .. }
        && (until, heartbeat_mark) == (original, mark))
    &&& (result is Revoke <==> live && signal is Revoke)
    &&& (result matches AuthoritySignalAction::Revoke(reason) ==> signal == AuthoritySignal::Revoke(reason))
    &&& (result is CancelReceiver <==> live && signal is CancelReceiver)
    &&& (result matches AuthoritySignalAction::CancelReceiver { until, reason } ==>
        observation matches AuthorityObservation::Live { until: original, .. }
        && until == original && signal == AuthoritySignal::CancelReceiver(reason))
    &&& (result is AlreadyCancelled <==> repeat)
    &&& (result is Keep <==> !expired && !repeat && (!live || signal is Observe))
}

pub open spec fn authority_retirement_result<Intent>(
    state: AuthorityRetirementState, intent: Intent, result: AuthorityRetirement<Intent>,
) -> bool {
    let retain = state is ReceiverCancelled || state is Retiring || state is RetryExpired || state is Unpublished;
    &&& (result is Continue <==> retain)
    &&& (result is Refuse <==> state is Expired || state is Revoked)
    &&& (result is Start <==> state is Live)
    &&& (result matches AuthorityRetirement::Start(requested) ==> requested == intent)
}

pub open spec fn retry_expiry_mark_result(
    generation: u64, evidence: Option<RetryExpiryEvidence>, result: Option<RetryExpiryEvidence>,
) -> bool {
    &&& (result is Some <==> (evidence matches Some(mark) && mark.generation == generation && mark.deadline_delta_ns == 0))
    &&& (result is Some ==> result == evidence)
}

pub open spec fn cleanup_binding_prefix(prior: Seq<u8>, observed: Seq<u8>, end: int) -> bool {
    forall|index: int| 0 <= index < end ==> #[trigger] prior[index] == observed[index]
}

pub open spec fn cleanup_replacement_result(
    active: bool, observation: Option<CleanupReplacement>, clears: bool,
) -> bool {
    let superseded = match observation {
        Some(evidence) => evidence.confirmed
            && evidence.prior_epoch <= evidence.observed_epoch
            && !cleanup_binding_prefix(evidence.prior_binding@, evidence.observed_binding@, 32),
        None => false,
    };
    clears <==> !active && superseded
}

pub open spec fn cleanup_history_result<Binding>(
    acknowledged: bool, captured: Option<Binding>, epoch: u64, prior: Option<CleanupHistory<Binding>>,
    result: CleanupHistoryAction<Binding>,
) -> bool {
    let superseded = prior matches Some(history) && history.epoch > epoch;
    &&& (result is Clear <==> acknowledged && !superseded)
    &&& (result is RecordFailure <==> !acknowledged && captured is Some)
    &&& (result is Preserve <==> (acknowledged && superseded) || (!acknowledged && captured is None))
    &&& (result matches CleanupHistoryAction::RecordFailure(history) ==> {
        &&& history.epoch >= epoch
        &&& (prior matches Some(retained) ==> history.binding == retained.binding
            && history.epoch >= retained.epoch
            && (history.epoch == epoch || history.epoch == retained.epoch))
        &&& (prior is None ==> Some(history.binding) == captured && history.epoch == epoch)
    })
}

pub open spec fn prompt_admission_result(
    owner_ns: i128, member_ns: Option<i128>, window_ns: u64, allowed: bool,
) -> bool {
    !allowed <==> owner_ns <= window_ns as int
        || (member_ns matches Some(remaining) && remaining <= window_ns as int)
}

pub open spec fn retirement_entry_result<Settlement>(
    cached: Option<Settlement>, owns_slot: bool, result: RetirementEntry<Settlement>,
) -> bool {
    &&& (result is Replay <==> cached is Some)
    &&& (result matches RetirementEntry::Replay(settlement) ==> cached == Some(settlement))
    &&& (result is Refuse <==> cached is None && !owns_slot)
    &&& (result is Proceed <==> cached is None && owns_slot)
}

pub open spec fn retirement_completion_result<Settlement>(
    settlement: Settlement, pending_in_exact_slot: Option<bool>, result: RetirementCompletion<Settlement>,
) -> bool {
    &&& result.settlement == settlement
    &&& (result.slot is Preserve <==> pending_in_exact_slot is None)
    &&& (result.slot is ClearPacing <==> pending_in_exact_slot == Some(true))
    &&& (result.slot is ClearPacingAndRemove <==> pending_in_exact_slot == Some(false))
}

pub open spec fn heartbeat_wake_result(
    remaining_ns: u128, reserve_ns: u64, minimum_ns: u64, normal_ns: u64,
    interval_ns: u64,
) -> bool {
    let spare = (remaining_ns as int) - reserve_ns as int;
    &&& minimum_ns <= interval_ns <= normal_ns
    &&& (spare <= minimum_ns as int ==> interval_ns == minimum_ns)
    &&& (spare >= normal_ns as int ==> interval_ns == normal_ns)
    &&& ((minimum_ns as int) <= spare <= normal_ns as int ==> interval_ns as int == spare)
}

pub open spec fn heartbeat_retry_spacing_result(prior_failures: u32, spacing_ms: u64) -> bool {
    &&& (spacing_ms == 250 <==> prior_failures == 0)
    &&& (spacing_ms == 500 <==> prior_failures == 1)
    &&& (spacing_ms == 1000 <==> prior_failures >= 2)
}

pub open spec fn heartbeat_transient_retry_result(
    prior_failures: u32, final_attempted: bool, remaining_ns: u128, store_budget_ns: u64,
    result: HeartbeatTransientRetry,
) -> bool {
    &&& prior_failures <= result.failures <= u32::MAX
    &&& (prior_failures < u32::MAX ==> result.failures as int == prior_failures as int + 1)
    &&& heartbeat_retry_spacing_result(prior_failures, result.spacing_ms)
    &&& (result.wake is ConfirmedExpiry <==> final_attempted)
    &&& (!final_attempted && prior_failures == 0 && remaining_ns < store_budget_ns as u128
        ==> result.wake is FromEpisodeStart)
    &&& (!final_attempted && (prior_failures > 0 || remaining_ns >= store_budget_ns as u128)
        ==> result.wake is FromReport)
}

pub open spec fn heartbeat_transient_generation_result(
    prior_failures: u32, generation: u64, result: Option<u64>,
) -> bool {
    &&& (result is None <==> prior_failures == 0)
    &&& (result == Some(generation) <==> prior_failures > 0)
}

pub open spec fn member_matches_identity(sample: &Membership, instance_id: &str, index: int) -> bool {
    &&& 0 <= index < sample.members@.len()
    &&& sample.members@[index].instance_id@ == instance_id@
}

pub open spec fn local_match_prefix(
    sample: &Membership, instance_id: &str, scanned: int, sole_match: Option<usize>,
) -> bool {
    &&& 0 <= scanned <= sample.members@.len()
    &&& (sole_match is Some ==> sole_match->Some_0 < scanned)
    &&& forall|index: int| 0 <= index < scanned
        ==> (#[trigger] member_matches_identity(sample, instance_id, index)
            <==> (sole_match is Some && sole_match->Some_0 as int == index))
}

pub open spec fn local_member_row_result(
    sample: &Membership, instance_id: &str, result: LocalMemberRow<'_>,
) -> bool {
    match result {
        LocalMemberRow::Missing => local_match_prefix(sample, instance_id, sample.members@.len() as int, None),
        LocalMemberRow::Exact { index, member } => {
            &&& local_match_prefix(sample, instance_id, sample.members@.len() as int, Some(index))
            &&& *member == sample.members@[index as int]
        },
        LocalMemberRow::Duplicate { first, second } => {
            &&& local_match_prefix(sample, instance_id, second as int, Some(first))
            &&& member_matches_identity(sample, instance_id, second as int)
        },
    }
}

pub open spec fn confirmed_local_membership_result(
    row: LocalMemberRow<'_>, now_ms: i64, result: Result<i64, OwnershipError>,
) -> bool {
    let incompatible = row is Duplicate
        || (row matches LocalMemberRow::Exact { member, .. } && member.protocol != PROTOCOL_VERSION);
    let live = row matches LocalMemberRow::Exact { member, .. } && member.protocol == PROTOCOL_VERSION
        && !member.draining && now_ms < member.expires_at_ms;
    &&& ((result is Err && result->Err_0 is IncompatibleProtocol) <==> incompatible)
    &&& ((result is Err && result->Err_0 is Stale) <==> (!incompatible && !live))
    &&& (result is Ok <==> live)
    &&& (row matches LocalMemberRow::Exact { member, .. }
        ==> (result is Ok ==> result->Ok_0 == member.expires_at_ms))
}

pub open spec fn legacy_local_membership_result(
    row: LocalMemberRow<'_>, result: LegacyMemberReceipt,
) -> bool {
    &&& (result is Missing <==> row is Missing)
    &&& (result is Duplicate <==> row is Duplicate)
    &&& (result is Draining <==> (row matches LocalMemberRow::Exact { member, .. } && member.draining))
    &&& (row matches LocalMemberRow::Exact { member, .. }
        ==> (result matches LegacyMemberReceipt::Expiry(expiry) ==> expiry == member.expires_at_ms))
}

pub open spec fn drained_local_membership_result(
    row: LocalMemberRow<'_>, now_ms: i64, result: Result<i64, OwnershipError>,
) -> bool {
    &&& (result is Ok <==> (row matches LocalMemberRow::Exact { member, .. }
        && member.draining && now_ms < member.expires_at_ms))
    &&& (result is Err ==> result->Err_0 is Stale)
    &&& (row matches LocalMemberRow::Exact { member, .. }
        ==> (result is Ok ==> result->Ok_0 == member.expires_at_ms))
}

pub open spec fn membership_watch_state_result(
    remaining_ns: Option<i128>, state: MembershipWatchState,
) -> bool {
    &&& (state is Unavailable <==> remaining_ns is None)
    &&& (state is Live <==> (remaining_ns matches Some(span) && span > 0))
}

pub open spec fn watch_routing_member_result(member: &Member, now_ms: i64, result: bool) -> bool {
    !result <==> member.draining || member.expires_at_ms <= now_ms
}

pub open spec fn sorted_membership_ids_repeat_result(ids: Seq<&str>, result: bool) -> bool {
    result <==> (exists |i: int| 1 <= i < ids.len() && #[trigger] ids[i]@ == ids[i - 1]@)
}

pub open spec fn membership_watch_result(
    previous: MembershipWatchState, candidate_live: bool, eligibility_changed: bool,
    result: MembershipWatchPlan,
) -> bool {
    let withdraws = !(previous is Unavailable) && (!candidate_live || previous is Expired);
    let confirms = candidate_live && (!(previous is Live) || eligibility_changed);
    let increment = match result {
        MembershipWatchPlan::Confirm { generation_increment }
        | MembershipWatchPlan::Withdraw { generation_increment } => generation_increment,
    };
    &&& (result is Confirm <==> candidate_live)
    &&& increment as int == (if withdraws { 1int } else { 0int }) + (if confirms { 1int } else { 0int })
}

pub open spec fn reconciliation_owner_result(
    removed_candidate: bool, owner: OwnerIdentity<'_>, local_member: &str,
    remaining_ms: u64, result: Option<u64>,
) -> bool {
    let usable = removed_candidate && owner.protocol == PROTOCOL_VERSION
        && owner.epoch > 0 && owner.instance_id@.len() > 0 && owner.instance_id@ != local_member@;
    &&& (result is Some <==> usable)
    &&& (result is Some ==> result->Some_0 == remaining_ms)
}

pub open spec fn preferred_reconciliation_result(
    preference: Result<Option<&Member>, OwnershipError>, local_member: &str,
    sample_ms: i64, elapsed_ms: i64, result: bool,
) -> bool {
    let stamp = crate::fenced_timeout::bounded_timestamp(sample_ms as int + elapsed_ms as int);
    result <==> (preference matches Ok(Some(member))
        && member.instance_id@ != local_member@
        && stamp < member.expires_at_ms as int
        && member.protocol == PROTOCOL_VERSION
        && !member.draining
        && member.owned_agents < member.max_owned_agents)
}

pub open spec fn grant_placement_refresh_result(
    remaining_ns: u128, minimum_ns: u128, contained: bool, active_episode: Option<bool>,
    result: GrantPlacementRefresh,
) -> bool {
    (result is RenewMember) <==> remaining_ns <= minimum_ns
        && (!contained || active_episode == Some(false))
}

}
