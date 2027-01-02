use cma_operation_runner::ownership::*;
use cma_sandbox_contract::owner_protocol::ReceiverConfirmationCustody::{NeverSent, PossiblyDelivered, ReceiverObserved};
use cma_sandbox_contract::owner_protocol::ReceiverConfirmationCustody;
use cma_sandbox_domain::ownership::Membership;

verus! {

pub fn check_signed_duration_difference_ns(ahead: (u64, u32), behind: (u64, u32)) {
    let positive = signed_duration_difference_ns((2, 1), (1, 2));
    let negative = signed_duration_difference_ns((1, 2), (2, 1));
    assert(positive == 999_999_999 && negative == -999_999_999); // checks signed_duration_difference_ns_result with check_signed_duration_difference_ns in ownership::lease_span_is_strictly_positive
    let observed = signed_duration_difference_ns(ahead, behind);
    assert(ahead == behind ==> observed == 0);
}

pub fn check_transport_observation_scope<E>(observed: Option<Result<(), E>>) {
    let missing = transport_observation_result::<u8>(None);
    let refused = transport_observation_result(Some(Err(13u8)));
    assert(missing is Ok && refused == Err(13u8)); // checks transport_observation_scope_result with check_transport_observation_scope in ownership::observation_requires_exact_identity_and_room
    let ghost supplied = observed;
    let result = transport_observation_result(observed);
    assert(result matches Err(error) ==> supplied == Some(Err(error)));
}

pub fn check_heartbeat_attempt_admission(final_attempted: bool, remaining: Option<i128>) {
    let latched = heartbeat_attempt_admission(true, None);
    let at_deadline = heartbeat_attempt_admission(false, Some(0));
    let live = heartbeat_attempt_admission(false, Some(1));
    assert(latched is Refuse && at_deadline is Refuse && live == HeartbeatAttemptAdmission::Live(1)); // checks heartbeat_attempt_admission_result with check_heartbeat_attempt_admission in ownership::heartbeat_write_window_keeps_exact_retry_room
    let result = heartbeat_attempt_admission(final_attempted, remaining);
    assert(result is ReadSpan <==> !final_attempted && remaining is None);
}

pub fn check_heartbeat_retry_wake_bound(proposed: i128, window: i128) {
    let past = heartbeat_retry_wake_bound(-1, 1);
    let limit = heartbeat_retry_wake_bound(2, 1);
    let tie = heartbeat_retry_wake_bound(1, 1);
    assert(past is Now && limit is FinalWindow && tie is Proposed); // checks heartbeat_retry_wake_bound_result with check_heartbeat_retry_wake_bound in ownership::heartbeat_transient_retry_respects_cutoff_and_latch
    let result = heartbeat_retry_wake_bound(proposed, window);
    assert(result is Now <==> proposed <= 0 || window <= 0);
}

pub fn check_serving_member_expiry() {
    let member = cma_sandbox_domain::ownership::Member {
        instance_id: String::new(), protocol: PROTOCOL_VERSION, relay_address: String::new(), expires_at_ms: 10,
        draining: false, owned_agents: 0, max_owned_agents: 0,
    };
    let mut members = Vec::new();
    members.push(member);
    let expired = Membership { now_ms: 10, members };
    let result = select_serving_member(&expired, "");
    assert(result is None);
    let live = Membership { now_ms: 9, members: expired.members };
    assert(live.members@.len() == 1);
    proof { reveal_strlit(""); }
    assert(live.members@[0].instance_id@ == ""@);
    assert(live.members@[0].protocol == PROTOCOL_VERSION);
    assert(!live.members@[0].draining && live.members@[0].expires_at_ms == 10);
    let result = select_serving_member(&live, "");
    assert(result == Some(10)); // checks serving_member_expiry_result with check_serving_member_expiry in ownership::serving_member_and_owner_lifetime_keep_first_match_and_strict_expiry
}

pub fn check_live_owner_lifetime() {
    let owner = OwnerIdentity { agent_id: "agent", instance_id: "member", epoch: 3, protocol: 1 };
    let expired = live_owner_lifetime(owner, owner, 10, 20, 10);
    assert(expired is None); // checks live_owner_lifetime_result with check_live_owner_lifetime in ownership::serving_member_and_owner_lifetime_keep_first_match_and_strict_expiry
    let live = live_owner_lifetime(owner, owner, 10, 12, 20);
    assert(live == Some(2));
    let stale = OwnerIdentity { epoch: 2, ..owner };
    let refused = live_owner_lifetime(owner, stale, 10, 12, 20);
    assert(refused is None);
}

pub fn check_live_lease_span(remaining_ns: i128) {
    let last = lease_span_is_live(1);
    assert(last); // checks lease_span_live_result with check_live_lease_span in ownership::lease_span_is_strictly_positive
    let equality = lease_span_is_live(0);
    assert(!equality);
    let live = lease_span_is_live(remaining_ns);
    assert(live <==> remaining_ns > 0);
}

pub fn check_lease_span_minimum(remaining_ns: u128, minimum_ns: u128) {
    let exact = lease_span_exceeds_minimum(200, 200);
    assert(!exact); // checks lease_span_minimum_result with check_lease_span_minimum in ownership::lease_span_must_exceed_the_requested_minimum
    let surplus = lease_span_exceeds_minimum(201, 200);
    assert(surplus);
    let short = lease_span_exceeds_minimum(199, 200);
    assert(!short);
    let eligible = lease_span_exceeds_minimum(remaining_ns, minimum_ns);
    assert(eligible <==> remaining_ns > minimum_ns);
}


pub fn check_owner_identity(admitted: OwnerIdentity<'_>, observed: OwnerIdentity<'_>) {
    let wrong = same_owner(
        OwnerIdentity { protocol: 1, ..admitted },
        OwnerIdentity { protocol: 2, ..admitted },
    );
    assert(!wrong); // checks owner_identity_result with check_owner_identity in ownership::receipt_requires_exact_owner_before_deadline
    let exact = same_owner(admitted, admitted);
    assert(exact);
    let recognized = same_owner(admitted, observed);
    assert(recognized ==> admitted.protocol == observed.protocol);
    assert(recognized ==> admitted.agent_id@ == observed.agent_id@);
    assert(recognized ==> admitted.instance_id@ == observed.instance_id@);
    assert(recognized ==> admitted.epoch == observed.epoch);
}

pub fn check_renewal_receipt(owner: OwnerIdentity<'_>, observed: OwnerIdentity<'_>, expiry: i64) {
    let admitted = OwnerIdentity { epoch: 2, ..owner };
    let stale = OwnerIdentity { epoch: 1, ..owner };
    let both_invalid = renewal_receipt(admitted, stale, 0);
    assert(both_invalid is WrongOwner); // checks renewal_receipt_result with check_renewal_receipt in ownership::receipt_requires_exact_owner_before_deadline
    let deadline_invalid = renewal_receipt(admitted, admitted, 0);
    assert(deadline_invalid is InvalidDeadline);
    let accepted = renewal_receipt(admitted, admitted, 1);
    assert(accepted is Accepted);
    let decision = renewal_receipt(owner, observed, expiry);
    assert(decision is Accepted ==> expiry > 0 && owner.epoch == observed.epoch);
    assert(decision is Accepted ==> owner.instance_id@ == observed.instance_id@);
}

pub fn check_renewal_admission(current: bool, retained: Option<bool>) {
    let refused = renewal_admission(false, Some(true));
    assert(refused is Refuse); // checks renewal_admission_result with check_renewal_admission in ownership::admission_reuses_only_when_authority_is_current
    let start = renewal_admission(true, None);
    assert(start is Start);
    let reuse = renewal_admission(true, Some(false));
    assert(reuse is Reuse);
    let replace = renewal_admission(true, Some(true));
    assert(replace is Replace);
    let decision = renewal_admission(current, retained);
    assert(!current ==> decision is Refuse);
    assert(decision is Replace ==> retained == Some(true));
    assert(decision is Start ==> retained is None);
}

pub fn check_renewal_lifetime(sample_ms: i64, expires_ms: i64) {
    let at_cutoff = renewal_lifetime_ms(100, 100);
    assert(at_cutoff is None); // checks renewal_lifetime_result with check_renewal_lifetime in ownership::lifetime_requires_positive_representable_difference
    let positive = renewal_lifetime_ms(99, 100);
    assert(positive == Some(1));
    let observed = renewal_lifetime_ms(sample_ms, expires_ms);
    assert(observed matches Some(lifetime) ==> lifetime > 0 && lifetime <= i64::MAX as u64);
    assert(observed matches Some(lifetime) ==> sample_ms as int + lifetime as int == expires_ms as int);
}

pub fn check_local_renewal<Deadline>(current: bool, supplied: SampledDeadline<Deadline>) {
    let equality = SampledDeadline { deadline: 100u64, remaining_ns: 0 };
    let due = local_renewal(true, equality);
    assert(due is Revoke); // checks local_renewal_result with check_local_renewal in ownership::local_renewal_preserves_terminal_authority
    let future = SampledDeadline { deadline: 101u64, remaining_ns: 1 };
    let terminal = local_renewal(false, future);
    assert(terminal is Preserve);
    let live = local_renewal(true, future);
    assert(live == LocalRenewal::SetDeadline(101u64));
    let decision = local_renewal(current, supplied);
    assert(!current ==> decision is Preserve);
    assert(decision matches LocalRenewal::SetDeadline(deadline) ==> supplied.remaining_ns > 0 && supplied.deadline == deadline);
}

pub fn check_observation_admission(owner: OwnerIdentity<'_>, count: usize, limit: usize) {
    let full = admits_transport_observation(Some(owner), owner, 2, 2);
    assert(!full); // checks observation_admission_result with check_observation_admission in ownership::observation_requires_exact_identity_and_room
    let room = admits_transport_observation(Some(owner), owner, 1, 2);
    assert(room);
    let other = OwnerIdentity { epoch: 8, ..owner };
    let captured = OwnerIdentity { epoch: 7, ..owner };
    let conflict = admits_transport_observation(Some(captured), other, 1, 2);
    assert(!conflict);
    let allowed = admits_transport_observation(None, owner, count, limit);
    assert(allowed ==> count < limit);
}

pub fn check_acquisition_identity(owner: OwnerIdentity<'_>, received: OwnerIdentity<'_>) {
    let no_epoch = OwnerIdentity { epoch: 0, ..owner };
    let refused = acquisition_identity_matches(owner.agent_id, owner.instance_id, owner.protocol, no_epoch);
    assert(!refused); // checks acquisition_identity_result with check_acquisition_identity in ownership::acquisition_requires_exact_identity_and_nonzero_epoch
    let first = OwnerIdentity { epoch: 1, ..owner };
    let accepted = acquisition_identity_matches(owner.agent_id, owner.instance_id, owner.protocol, first);
    assert(accepted);
    let matched = acquisition_identity_matches(owner.agent_id, owner.instance_id, owner.protocol, received);
    assert(matched ==> received.agent_id@ == owner.agent_id@);
    assert(matched ==> received.instance_id@ == owner.instance_id@);
    assert(matched ==> received.protocol == owner.protocol && received.epoch > 0);
}

pub fn check_owner_renewal_gate<Deadline>(member: RenewalMemberState, deadline: Option<Deadline>) {
    let expired_member = owner_renewal_gate(RenewalMemberState::Unavailable, Some(19u64));
    assert(expired_member is Refuse); // checks owner_renewal_gate_result with check_owner_renewal_gate in ownership::renewal_gate_keeps_the_sampled_deadline_and_distinguishes_drain
    let serving = owner_renewal_gate(RenewalMemberState::Serving { obsolete: false }, Some(19u64));
    assert(serving == OwnerRenewalGate::Proceed(19u64));
    let stop = owner_renewal_gate(
        RenewalMemberState::Draining { planned_legacy_stop: true, obsolete: false },
        Some(19u64),
    );
    assert(stop is Skip);
    let decision = owner_renewal_gate(member, deadline);
    assert(decision matches OwnerRenewalGate::Proceed(until) ==> deadline == Some(until));
    assert(decision is Proceed ==> member matches RenewalMemberState::Serving { obsolete: false });
    assert(member is Unavailable ==> decision is Refuse);
}

pub fn check_newer_acquisition(acquired: u64, retained: u64) {
    let equal = acquisition_is_newer(3, 3);
    assert(!equal); // checks newer_acquisition_result with check_newer_acquisition in ownership::acquired_custody_keeps_the_retained_epoch_first
    let successor = acquisition_is_newer(4, 3);
    assert(successor);
    let replaces = acquisition_is_newer(acquired, retained);
    assert(replaces ==> acquired > retained);
}

pub fn check_acquired_custody(acquired: u64, retained: Option<u64>, receiver: Option<u64>) {
    let both = acquired_custody(3, Some(3), Some(5));
    assert(both is KeepRetained); // checks acquired_custody_result with check_acquired_custody in ownership::acquired_custody_keeps_the_retained_epoch_first
    let receiver_ahead = acquired_custody(4, Some(3), Some(5));
    assert(receiver_ahead is RemoveSuperseded);
    let equal_receiver = acquired_custody(5, Some(3), Some(5));
    assert(equal_receiver is Continue);
    let decision = acquired_custody(acquired, retained, receiver);
    assert(retained matches Some(epoch) && acquired <= epoch ==> decision is KeepRetained);
    assert(decision is RemoveSuperseded ==> (receiver matches Some(epoch) && epoch > acquired));
}

pub fn check_next_acquisition_publication<Deadline>(deadline: Option<Deadline>, facts: AcquisitionPublicationObservations) {
    let live = AcquisitionPublicationObservations {
        allowed: true, owner_remaining_ns: Some(1), member_remaining_ns: Some(1),
        draining: Some(false), failed: Some(false), dependency_held: Some(false), skipped_heartbeats: Some(0),
    };
    let expired = next_acquisition_publication(Some(19u64), AcquisitionPublicationObservations { owner_remaining_ns: Some(0), ..live });
    assert(expired == AcquisitionPublication::Refuse(AcquisitionRefusal::OwnerExpired));
    let accepted = next_acquisition_publication(Some(19u64), live);
    assert(accepted == AcquisitionPublication::Publish(19u64));
    let unsampled = next_acquisition_publication(Some(19u64), AcquisitionPublicationObservations { draining: None, dependency_held: Some(true), ..live });
    assert(unsampled == AcquisitionPublication::SampleDraining); // checks next_acquisition_publication_result with check_next_acquisition_publication in ownership::next_acquisition_publication_reports_the_first_refusal
    let skipped = next_acquisition_publication(Some(19u64), AcquisitionPublicationObservations { skipped_heartbeats: Some(1), ..live });
    assert(skipped == AcquisitionPublication::Refuse(AcquisitionRefusal::HeartbeatSkipped));
    let ghost confirmed_until = deadline;
    let decision = next_acquisition_publication(deadline, facts);
    assert(decision matches AcquisitionPublication::Publish(until) ==>
        confirmed_until == Some(until) && (facts.owner_remaining_ns matches Some(remaining) && remaining > 0));
    assert(decision is Publish ==> facts.skipped_heartbeats == Some(0) && facts.failed == Some(false));
    assert(decision matches AcquisitionPublication::SampleOwner(until) ==>
        confirmed_until == Some(until) && facts.allowed && facts.owner_remaining_ns is None);
}

pub fn check_acquisition_publication<Deadline>(deadline: Option<SampledDeadline<Deadline>>, facts: AcquisitionPublicationFacts) {
    let live = AcquisitionPublicationFacts {
        allowed: true, member_remaining_ns: Some(1), serving: true,
        coordinator_healthy: true, dependency_ready: true, skipped_heartbeats: 0,
    };
    let expired = acquisition_publication(Some(SampledDeadline { deadline: 19u64, remaining_ns: 0 }), live);
    assert(expired == Err(AcquisitionRefusal::OwnerExpired)); // checks acquisition_publication_result with check_acquisition_publication in ownership::acquisition_publication_reports_the_first_refusal
    let valid = SampledDeadline { deadline: 19u64, remaining_ns: 1 };
    let accepted = acquisition_publication(Some(valid), live);
    assert(accepted == Ok(19u64));
    let skipped = acquisition_publication(Some(valid), AcquisitionPublicationFacts { skipped_heartbeats: 1, ..live });
    assert(skipped == Err(AcquisitionRefusal::HeartbeatSkipped));
    let decision = acquisition_publication(deadline, facts);
    assert(decision matches Ok(until) ==> (deadline matches Some(sample) && sample.deadline == until && sample.remaining_ns > 0));
    assert(decision is Ok ==> facts.skipped_heartbeats == 0 && facts.coordinator_healthy);
}

pub fn check_successor_observation(owner: OwnerIdentity<'_>, observed_epoch: u64, retained: u64) {
    let recorded = OwnerIdentity { instance_id: "member", epoch: 6, ..owner };
    proof { reveal_strlit("member"); }
    let same = successor_observation(owner.agent_id, 6, owner.protocol, Some((recorded, 1)));
    assert(same is Retain); // checks successor_observation_result with check_successor_observation in ownership::successor_requires_valid_exact_newer_evidence
    let newer = successor_observation(owner.agent_id, 5, owner.protocol, Some((recorded, 1)));
    assert(newer == SuccessorObservation::Superseded(6));
    let invalid = successor_observation(owner.agent_id, 5, owner.protocol, Some((recorded, 0)));
    assert(invalid is Invalid);
    let observed = OwnerIdentity { epoch: observed_epoch, ..recorded };
    let decision = successor_observation(owner.agent_id, retained, owner.protocol, Some((observed, 1)));
    assert(decision matches SuccessorObservation::Superseded(epoch) ==>
        epoch == observed_epoch && epoch > retained);
}

pub fn check_lifecycle_claim_equal(frame: LifecycleClaimFrame<'_>) {
    proof { reveal_strlit("starting"); reveal_strlit("ready"); }
    let admitted = LifecycleClaimFrame { status: "starting", ..frame };
    let received = LifecycleClaimFrame { status: "ready", ..frame };
    let same = same_lifecycle_claim(admitted, received);
    assert(!same); // checks lifecycle_claim_equal_result with check_lifecycle_claim_equal in ownership::lifecycle_watch_requires_non_regressing_rollback
    let repeat = same_lifecycle_claim(frame, frame);
    assert(repeat);
}

pub fn check_lifecycle_watch_action(retained: LifecycleClaimFrame<'_>, next: LifecycleClaimFrame<'_>)
    requires
        lease_facts(next.lease).2 < lease_facts(retained.lease).2,
{
    let stale_repeat = lifecycle_watch_action(retained, Some(next), next);
    assert(stale_repeat is Refuse); // checks lifecycle_watch_action_result with check_lifecycle_watch_action in ownership::lifecycle_watch_requires_non_regressing_rollback
    let withdrawn = lifecycle_watch_action(retained, None, retained);
    assert(withdrawn is Refuse);
    let same = lifecycle_watch_action(retained, Some(retained), retained);
    assert(same is Reuse);
}

pub fn check_lifecycle_renewal_due(sample: i64, expiry: i64) {
    let due = lifecycle_renewal_due(Some(1_000), Some(3_000), 4_000, 5_500);
    assert(due); // checks lifecycle_renewal_due_result with check_lifecycle_renewal_due in ownership::lifecycle_renewal_skips_only_fresh_observed_leases
    let fresh = lifecycle_renewal_due(Some(1_000), Some(3_000), 6_500, 5_500);
    assert(!fresh);
    let skew = lifecycle_renewal_due(Some(1_000), Some(3_000), 6_501, 5_500);
    assert(skew);
    let missing = lifecycle_renewal_due(None, Some(3_000), expiry, 5_500);
    assert(missing);
    let observed = lifecycle_renewal_due(Some(sample), Some(3_000), expiry, 5_500);
    assert(!observed ==> 3_000 < expiry as int - sample as int <= 5_500);
}

pub fn check_lifecycle_confirmation(frame: LifecycleClaimFrame<'_>, step: u64) {
    proof { reveal_strlit("starting"); reveal_strlit("ready"); }
    let submitted = LifecycleClaimFrame { status: "starting", ..frame };
    let changed = LifecycleClaimFrame { status: "ready", ..frame };
    let bad = lifecycle_confirmation_valid(submitted, changed, false, step);
    assert(!bad); // checks lifecycle_confirmation_result with check_lifecycle_confirmation in ownership::lifecycle_confirmation_bounds_extensions_and_refuses_changed_claims
    let same = lifecycle_confirmation_valid(frame, frame, false, step);
    assert(same);
    let duplicate = lifecycle_confirmation_valid(frame, frame, true, step);
    assert(!duplicate);
}

pub fn check_lifecycle_confirmation_extension(
    submitted: LifecycleClaimFrame<'_>, received: LifecycleClaimFrame<'_>, step: u64,
) {
    let answer = lifecycle_confirmation_valid(submitted, received, false, step);
    let ghost old = lease_facts(submitted.lease);
    let ghost new = lease_facts(received.lease);
    assert(answer ==> submitted.resource_id@ == received.resource_id@ && submitted.status@ == received.status@);
    assert(answer ==> old.3 == new.3 && old.7 == new.7);
    assert(answer ==> 0 <= new.5 as int - old.5 as int <= step as int);
}

pub fn check_batch_readback<Deadline>(
    mode: BatchReadbackMode, evidence: BatchReadbackEvidence<Deadline>,
) {
    let covers = BatchReadbackEvidence::OwnerLive { deadline: 19u64, remaining_ns: 10, observed_remaining_ns: 10 };
    let ambiguous = batch_readback_action(BatchReadbackMode::ConfirmUnacknowledgedWrite, covers);
    assert(ambiguous is Preserve); // checks batch_readback_result with check_batch_readback in ownership::batch_readback_retries_only_partial_and_never_extends_authority
    let short = batch_readback_action(
        BatchReadbackMode::ConfirmUnacknowledgedWrite,
        BatchReadbackEvidence::OwnerLive { deadline: 19u64, remaining_ns: 10, observed_remaining_ns: 9 },
    );
    assert(short is Contain);
    let retry = batch_readback_action(BatchReadbackMode::RetryPartialBatch, covers);
    assert(retry == BatchReadbackAction::Retry(19u64));
    let result = batch_readback_action(mode, evidence);
    assert(evidence is Missing ==> result is Contain);
    assert(mode is ConfirmUnacknowledgedWrite ==> !(result is Retry));
    assert(result matches BatchReadbackAction::Retry(until) ==>
        (mode is RetryPartialBatch && (evidence matches BatchReadbackEvidence::OwnerLive { deadline, .. }
            && until == deadline)));
}

pub fn check_missing_receiver(local_drained: bool, confirmation: ReceiverConfirmationCustody, contains_failures: bool) {
    let observed = missing_receiver_action(true, ReceiverObserved, true);
    assert(observed is RecordInvalid); // checks missing_receiver_result with check_missing_receiver in ownership::missing_receiver_requires_local_drain_and_no_confirmation
    let unsent = missing_receiver_action(true, NeverSent, true);
    assert(unsent is KeepForRetry);
    let undrained = missing_receiver_action(false, NeverSent, false);
    assert(undrained is ReportUnsettled);
    let action = missing_receiver_action(local_drained, confirmation, contains_failures);
    assert(action is KeepForRetry <==> local_drained && confirmation is NeverSent);
    assert(action is RecordInvalid ==> contains_failures);
    assert(action is ReportUnsettled ==> !contains_failures);
}

pub fn check_receiver_registration(known: Option<ReceiverConfirmationCustody>, count: usize, limit: usize) {
    let full = receiver_registration_action(Some(ReceiverObserved), 64, 64);
    assert(full is Preserve); // checks receiver_registration_result with check_receiver_registration in ownership::receiver_registration_reserves_existing_custody_at_capacity
    let vacant = receiver_registration_action(None, 63, 64);
    assert(vacant is Insert);
    let observed = receiver_registration_action(Some(PossiblyDelivered), 64, 64);
    assert(observed is Preserve);
    let unsent = receiver_registration_action(Some(NeverSent), 64, 64);
    assert(unsent is ReplaceUnsent);
    let action = receiver_registration_action(known, count, limit);
    assert(action is Insert <==> known is None && count < limit);
    assert(action is Refuse <==> known is None && count >= limit);
    assert(action is ReplaceUnsent <==> known == Some(NeverSent));
    match known {
        Some(PossiblyDelivered | ReceiverObserved) => assert(action is Preserve),
        None | Some(NeverSent) => assert(!(action is Preserve)),
    }
}

pub fn check_receiver_handshake(confirmation: Option<ReceiverConfirmationCustody>, current: bool, registered: bool) {
    let missing = receiver_handshake_action(ReceiverHandshake::BeginConfirmation { current: true, registered: false });
    assert(missing is RefuseConfirmation);
    let ready = receiver_handshake_action(ReceiverHandshake::BeginConfirmation { current: true, registered: true });
    assert(ready is RecordPossibleDelivery);
    let late = receiver_handshake_action(ReceiverHandshake::AcknowledgeConfirmation { current: false, registered: true });
    assert(late is Ignore);
    let observed = receiver_handshake_action(ReceiverHandshake::Observe(Some(NeverSent)));
    assert(observed is RecordObservation);

    let repeat = receiver_handshake_action(ReceiverHandshake::Observe(Some(ReceiverObserved)));
    assert(repeat is Ignore); // checks receiver_handshake_result with check_receiver_handshake in ownership::receiver_handshake_requires_exact_custody
    let observation = receiver_handshake_action(ReceiverHandshake::Observe(confirmation));
    assert(observation is RecordObservation <==> confirmation == Some(NeverSent));
    assert(observation is Ignore <==> confirmation != Some(NeverSent));
    let send = receiver_handshake_action(ReceiverHandshake::BeginConfirmation { current, registered });
    assert(send is RecordPossibleDelivery <==> current && registered);
    assert(send is RefuseConfirmation <==> !current || !registered);
    let ack = receiver_handshake_action(ReceiverHandshake::AcknowledgeConfirmation { current, registered });
    assert(ack is RecordAcknowledgement <==> current && registered);
    assert(ack is Ignore <==> !current || !registered);
}

pub fn check_heartbeat_receipt(current_ns: i128, captured_ns: i128) {
    let replaced = heartbeat_receipt_is_current(2, 1);
    assert(!replaced); // checks heartbeat_receipt_result with check_heartbeat_receipt in ownership::heartbeat_receipt_uses_current_and_captured_deadlines
    let exact = heartbeat_receipt_is_current(1, 1);
    assert(exact);
    let expired = heartbeat_receipt_is_current(0, 0);
    assert(!expired);
    let receipt = heartbeat_receipt_is_current(current_ns, captured_ns);
    assert(receipt <==> current_ns > 0 && current_ns == captured_ns);
}

pub fn check_heartbeat_write_window(remaining: u128, failures: u32, store: u64, response: u64) {
    let equality = heartbeat_write_window(2_500_000_000, 0, 2000, 500_000_000);
    assert(equality is UseStoreBudget); // checks heartbeat_write_window_result with check_heartbeat_write_window in ownership::heartbeat_write_window_keeps_exact_retry_room
    let shared = heartbeat_write_window(2_499_999_999, 0, 2000, 500_000_000);
    assert(shared == (HeartbeatWriteWindow::ShareLease { reserve_ns: 1_000_000_000 }));
    let action = heartbeat_write_window(remaining, failures, store, response);
    assert(action is ShareLease ==> failures == 0 && (remaining as int) < (store as int) * 1_000_000 + response as int);
    assert(action matches HeartbeatWriteWindow::ShareLease { reserve_ns } ==> 2 * reserve_ns as int <= remaining as int);
}

pub fn check_heartbeat_episode_start(retained: bool, generation: u64) {
    let reuse = heartbeat_episode_start(true, u64::MAX);
    assert(reuse is Keep); // checks heartbeat_episode_start_result with check_heartbeat_episode_start in ownership::heartbeat_episode_reuse_precedes_generation_exhaustion
    let exhausted = heartbeat_episode_start(false, u64::MAX);
    assert(exhausted is Exhausted);
    let last = heartbeat_episode_start(false, u64::MAX - 1);
    assert(last == HeartbeatEpisodeStart::Start(u64::MAX));
    let action = heartbeat_episode_start(retained, generation);
    assert(action is Keep <==> retained);
    assert(action is Exhausted <==> !retained && generation == u64::MAX);
    assert(action matches HeartbeatEpisodeStart::Start(next) ==> next as int == generation as int + 1);
}

pub fn check_authority_signal(observation: AuthorityObservation<u64, u64>, signal: AuthoritySignal<u64>) {
    let expired = authority_signal_action(
        AuthorityObservation::Live { until: 12u64, heartbeat_mark: Some(3u64), remaining_ns: 0 },
        AuthoritySignal::CancelReceiver(7u64),
    );
    assert(expired == (AuthoritySignalAction::Expire { until: 12, heartbeat_mark: Some(3) })); // checks authority_signal_result with check_authority_signal in ownership::expiry_wins_over_authority_signals
    let closed = authority_signal_action(
        AuthorityObservation::<u64, u64>::Closed, AuthoritySignal::Revoke(7u64),
    );
    assert(closed is Keep);
    let action = authority_signal_action(observation, signal);
    let expired_owner = (observation matches AuthorityObservation::Live { remaining_ns, .. } && remaining_ns <= 0);
    let unexpired_owner = (observation matches AuthorityObservation::Live { remaining_ns, .. } && remaining_ns > 0);
    assert(action is Expire <==> expired_owner);
    assert(action is Revoke <==> unexpired_owner && signal is Revoke);
    assert(action matches AuthoritySignalAction::Revoke(reason) ==> signal == AuthoritySignal::Revoke(reason));
    assert(action is CancelReceiver <==> unexpired_owner && signal is CancelReceiver);
    assert(action is AlreadyCancelled <==> observation is ReceiverCancelled && signal is CancelReceiver);
    assert(action is Keep <==> !expired_owner && !(observation is ReceiverCancelled && signal is CancelReceiver)
        && (!unexpired_owner || signal is Observe));
    assert(action matches AuthoritySignalAction::Expire { until, heartbeat_mark } ==>
        observation matches AuthorityObservation::Live { until: previous, heartbeat_mark: mark, remaining_ns } && remaining_ns <= 0
        && until == previous && heartbeat_mark == mark);
    assert(action matches AuthoritySignalAction::CancelReceiver { until, reason } ==>
        observation matches AuthorityObservation::Live { until: previous, remaining_ns, .. } && remaining_ns > 0
        && until == previous && signal == AuthoritySignal::CancelReceiver(reason));
}

pub fn check_authority_retirement(state: AuthorityRetirementState, intent: u64) {
    let expired = authority_retirement(AuthorityRetirementState::Expired, 9u64);
    assert(expired is Refuse); // checks authority_retirement_result with check_authority_retirement in ownership::authority_retirement_preserves_existing_custody
    let new = authority_retirement(AuthorityRetirementState::Live, 9u64);
    assert(new == AuthorityRetirement::Start(9));
    let retained = authority_retirement(AuthorityRetirementState::RetryExpired, 9u64);
    assert(retained is Continue);
    let action = authority_retirement(state, intent);
    assert(action is Continue <==> state is ReceiverCancelled || state is Retiring || state is RetryExpired || state is Unpublished);
    assert(action is Refuse <==> state is Expired || state is Revoked);
    assert(action is Start <==> state is Live);
    assert(action matches AuthorityRetirement::Start(requested) ==> state is Live && requested == intent);
}

pub fn check_retry_expiry_mark(generation: u64, evidence: Option<RetryExpiryEvidence>) {
    let mark = RetryExpiryEvidence { generation: 7, deadline_delta_ns: 0 };
    let foreign = retry_expiry_mark(8, Some(mark));
    assert(foreign is None); // checks retry_expiry_mark_result with check_retry_expiry_mark in ownership::retry_expiry_requires_generation_and_deadline
    let exact = retry_expiry_mark(7, Some(mark));
    assert(exact == Some(mark));
    let received = retry_expiry_mark(generation, evidence);
    assert(received matches Some(selected) ==> selected.generation == generation && selected.deadline_delta_ns == 0 && evidence == received);
}

pub fn check_cleanup_replacement(active: bool, observation: Option<CleanupReplacement>) {
    let current = CleanupReplacement {
        prior_epoch: 5, observed_epoch: 5, confirmed: true,
        prior_binding: [0u8; 32], observed_binding: [1u8; 32],
    };
    let same = cleanup_replacement_clears(false, Some(CleanupReplacement { observed_binding: current.prior_binding, ..current }));
    assert(!same); // checks cleanup_replacement_result with check_cleanup_replacement in ownership::cleanup_replacement_needs_confirmed_inactive_custody
    proof {
        assert(current.prior_binding@[0] == 0);
        assert(current.observed_binding@[0] == 1);
        assert(exists|i: int| 0 <= i < 32 && current.prior_binding@[i] != current.observed_binding@[i]);
    }
    let changed = cleanup_replacement_clears(false, Some(current));
    assert(changed);
    let deferred = cleanup_replacement_clears(true, Some(current));
    assert(!deferred);
    let clears = cleanup_replacement_clears(active, observation);
    assert(clears ==> (observation matches Some(mark) && mark.prior_binding@ != mark.observed_binding@));
}

pub fn check_cleanup_history(acknowledged: bool, captured: Option<u64>, epoch: u64, prior: Option<CleanupHistory<u64>>) {
    let old = CleanupHistory { epoch: 5, binding: 7u64 };
    let failure = cleanup_history_action(false, Some(9u64), 6, Some(old));
    let expected = CleanupHistoryAction::RecordFailure(CleanupHistory { epoch: 6, binding: 7u64 });
    assert(failure == expected); // checks cleanup_history_result with check_cleanup_history in ownership::cleanup_history_keeps_the_latest_epoch_and_original_binding
    let late_ack = cleanup_history_action(true, Some(7u64), 4, Some(old));
    assert(late_ack is Preserve);
    let current_ack = cleanup_history_action(true, None, 5, Some(old));
    assert(current_ack is Clear);

    let action = cleanup_history_action(acknowledged, captured, epoch, prior);
    assert(action is Clear <==> acknowledged && !(prior matches Some(old) && old.epoch > epoch));
    assert(action is RecordFailure <==> !acknowledged && captured is Some);
    assert(action matches CleanupHistoryAction::RecordFailure(history) ==> history.epoch >= epoch);
    if let CleanupHistoryAction::RecordFailure(history) = action {
        match prior {
            Some(retained) => {
                assert(history.binding == retained.binding);
                assert(history.epoch >= retained.epoch);
            }
            None => {
                assert(Some(history.binding) == captured);
                assert(history.epoch == epoch);
            }
        }
    }
}

pub fn check_prompt_admission(owner_ns: i128, member_ns: Option<i128>, window_ns: u64) {
    let equality = prompt_admitted(3_000_000_000, Some(3_000_000_001), 3_000_000_000);
    assert(!equality); // checks prompt_admission_result with check_prompt_admission in ownership::prompt_requires_each_applicable_lease_past_the_heartbeat
    let exact = prompt_admitted(3_000_000_001, Some(3_000_000_001), 3_000_000_000);
    assert(exact);
    let allowed = prompt_admitted(owner_ns, member_ns, window_ns);
    assert(allowed ==> owner_ns > window_ns as int);
    assert(allowed ==> (member_ns matches Some(remaining) ==> remaining > window_ns as int));
}

pub fn check_retirement_entry(cached: Option<u64>, owns_slot: bool) {
    let replay = retirement_entry(Some(7u64), false);
    assert(replay == RetirementEntry::Replay(7)); // checks retirement_entry_result with check_retirement_entry in ownership::retirement_entry_replays_the_exact_receipt_before_slot_admission
    let stale = retirement_entry(None::<u64>, false);
    assert(stale is Refuse);
    let fresh = retirement_entry(None::<u64>, true);
    assert(fresh is Proceed);
    let action = retirement_entry(cached, owns_slot);
    assert(action is Proceed <==> cached is None && owns_slot);
    assert(action is Refuse <==> cached is None && !owns_slot);
    assert(action is Replay <==> cached is Some);
    assert(action matches RetirementEntry::Replay(receipt) ==> cached == Some(receipt));
}

pub fn check_retirement_completion(settlement: u64, pending: Option<bool>) {
    let protected = retirement_completion(12u64, Some(true));
    assert(protected.slot is ClearPacing); // checks retirement_completion_result with check_retirement_completion in ownership::retirement_completion_keeps_pending_acquisitions
    assert(protected.settlement == 12);
    let local = retirement_completion(5u64, Some(false));
    assert(local.slot is ClearPacingAndRemove);
    let foreign = retirement_completion(7u64, None);
    assert(foreign.slot is Preserve);
    assert(foreign.settlement == 7);
    let plan = retirement_completion(settlement, pending);
    assert(plan.settlement == settlement);
    assert(plan.slot is Preserve <==> pending is None);
    assert(plan.slot is ClearPacing <==> pending == Some(true));
    assert(plan.slot is ClearPacingAndRemove <==> pending == Some(false));
}

pub fn check_heartbeat_wake(remaining: u128, reserve: u64, minimum: u64, normal: u64)
    requires minimum <= normal
{
    let short = heartbeat_wake_interval_ns(1000, 1250, 250, 3000);
    assert(short == 250); // checks heartbeat_wake_result with check_heartbeat_wake in ownership::heartbeat_wake_keeps_the_reserved_retry_window
    let within = heartbeat_wake_interval_ns(1501, 1250, 250, 3000);
    assert(within == 251);
    let long = heartbeat_wake_interval_ns(99999, 1250, 250, 3000);
    assert(long == 3000);
    let interval = heartbeat_wake_interval_ns(remaining, reserve, minimum, normal);
    assert(minimum <= interval <= normal);
    let ghost spare = (remaining as int) - reserve as int;
    assert(spare <= minimum as int ==> interval == minimum);
    assert(spare >= normal as int ==> interval == normal);
    assert((minimum as int) <= spare <= normal as int ==>
        interval as int + reserve as int == remaining as int);
}

pub fn check_heartbeat_retry_spacing(prior_failures: u32) {
    let first = heartbeat_retry_spacing_ms(0);
    assert(first == 250); // checks heartbeat_retry_spacing_result with check_heartbeat_retry_spacing in ownership::heartbeat_retry_spacing_backoff_saturates
    let second = heartbeat_retry_spacing_ms(1);
    assert(second == 500);
    let saturated = heartbeat_retry_spacing_ms(u32::MAX);
    assert(saturated == 1000);
    let spacing = heartbeat_retry_spacing_ms(prior_failures);
    assert(250 <= spacing <= 1000);
    assert(prior_failures >= 2 ==> spacing == 1000);
}

pub fn check_heartbeat_transient_retry(
    prior_failures: u32, final_attempted: bool, remaining_ns: u128, budget_ns: u64,
) {
    let boundary = heartbeat_transient_retry(0, false, 2_000_000_000, 2_000_000_000);
    assert(boundary.wake is FromReport); // checks heartbeat_transient_retry_result with check_heartbeat_transient_retry in ownership::heartbeat_transient_retry_respects_cutoff_and_latch
    let short = heartbeat_transient_retry(0, false, 1_999_999_999, 2_000_000_000);
    assert(short.wake is FromEpisodeStart);
    assert(short.failures == 1 && short.spacing_ms == 250);
    let latched = heartbeat_transient_retry(u32::MAX, true, 0, 2_000_000_000);
    assert(latched.wake is ConfirmedExpiry);
    assert(latched.failures == u32::MAX && latched.spacing_ms == 1000);
    let plan = heartbeat_transient_retry(prior_failures, final_attempted, remaining_ns, budget_ns);
    assert(prior_failures <= plan.failures);
    assert(prior_failures < u32::MAX ==> plan.failures as int == prior_failures as int + 1);
    assert(final_attempted ==> plan.wake is ConfirmedExpiry);
    assert(!final_attempted && prior_failures > 0 ==> plan.wake is FromReport);
    assert(plan.wake is FromEpisodeStart ==> prior_failures == 0 && remaining_ns < budget_ns as u128);
}

pub fn check_heartbeat_transient_generation(prior_failures: u32, generation: u64) {
    let healthy = heartbeat_transient_generation(0, 7);
    assert(healthy is None); // checks heartbeat_transient_generation_result with check_heartbeat_transient_generation in ownership::heartbeat_transient_witness_needs_a_failure
    let failed = heartbeat_transient_generation(1, u64::MAX);
    assert(failed == Some(u64::MAX));
    let witness = heartbeat_transient_generation(prior_failures, generation);
    assert(prior_failures > 0 ==> witness == Some(generation));
    assert(witness is None ==> prior_failures == 0);
}

pub fn check_local_member_row(sample: &Membership, instance_id: &str) {
    let empty = Membership { now_ms: 0, members: Vec::new() };
    let absent = local_member_row(&empty, "local");
    assert(absent is Missing); // checks local_member_row_result with check_local_member_row in ownership::membership_receipt::local_member_lookup_keeps_exact_indexes_and_duplicate_witnesses

    let mut members = Vec::new();
    members.push(Member {
        instance_id: String::new(), protocol: 1, relay_address: String::new(), expires_at_ms: 20,
        draining: false, owned_agents: 0, max_owned_agents: 1,
    });
    let single = Membership { now_ms: 0, members };
    let key = single.members[0].instance_id.as_str();
    assert(member_matches_identity(&single, key, 0));
    let found = local_member_row(&single, key);
    assert(found matches LocalMemberRow::Exact { index, member } && index == 0 && member.expires_at_ms == 20);

    let row = local_member_row(sample, instance_id);
    match row {
        LocalMemberRow::Missing => {}
        LocalMemberRow::Exact { index, member } => {
            assert(index < sample.members@.len());
            assert(member_matches_identity(sample, instance_id, index as int));
            assert(member.instance_id@ == instance_id@);
            assert(*member == sample.members@[index as int]);
        }
        LocalMemberRow::Duplicate { first, second } => {
            assert(first < second < sample.members@.len());
            assert(member_matches_identity(sample, instance_id, first as int));
            assert(sample.members@[first as int].instance_id@ == instance_id@);
            assert(sample.members@[second as int].instance_id@ == instance_id@);
        }
    }
}

pub fn check_confirmed_local_membership(row: LocalMemberRow<'_>, now_ms: i64) {
    let absent = confirmed_local_membership(LocalMemberRow::Missing, 0);
    assert(absent is Err && absent->Err_0 is Stale); // checks confirmed_local_membership_result with check_confirmed_local_membership in ownership::membership_receipt::confirmed_local_membership_preserves_protocol_priority_and_exact_expiry
    let duplicate = confirmed_local_membership(LocalMemberRow::Duplicate { first: 0, second: 1 }, 0);
    assert(duplicate is Err && duplicate->Err_0 is IncompatibleProtocol);
    let member = Member {
        instance_id: String::new(), protocol: 1, relay_address: String::new(), expires_at_ms: 20,
        draining: false, owned_agents: 0, max_owned_agents: 1,
    };
    let accepted = confirmed_local_membership(LocalMemberRow::Exact { index: 0, member: &member }, 19);
    assert(accepted == Ok(20));
    let result = confirmed_local_membership(row, now_ms);
    if let LocalMemberRow::Exact { member, .. } = row {
        assert(member.protocol != PROTOCOL_VERSION ==> result is Err && result->Err_0 is IncompatibleProtocol);
        assert(result is Ok ==> member.protocol == PROTOCOL_VERSION && !member.draining);
        assert(result is Ok ==> now_ms < member.expires_at_ms && result->Ok_0 == member.expires_at_ms);
    }
}

pub fn check_legacy_local_membership(row: LocalMemberRow<'_>) {
    let absent = legacy_local_membership(LocalMemberRow::Missing);
    assert(absent is Missing); // checks legacy_local_membership_result with check_legacy_local_membership in ownership::membership_receipt::legacy_local_membership_preserves_diagnostics_and_expired_store_value
    let duplicate = legacy_local_membership(LocalMemberRow::Duplicate { first: 0, second: 1 });
    assert(duplicate is Duplicate);
    let member = Member {
        instance_id: String::new(), protocol: 1, relay_address: String::new(), expires_at_ms: -30,
        draining: false, owned_agents: 0, max_owned_agents: 1,
    };
    let accepted = legacy_local_membership(LocalMemberRow::Exact { index: 0, member: &member });
    assert(accepted == LegacyMemberReceipt::Expiry(-30i64));
    let result = legacy_local_membership(row);
    if let LocalMemberRow::Exact { member, .. } = row {
        assert(result is Draining <==> member.draining);
        assert(result matches LegacyMemberReceipt::Expiry(expiry) ==> expiry == member.expires_at_ms);
    }
}

pub fn check_drained_local_membership(row: LocalMemberRow<'_>, now_ms: i64) {
    let absent = drained_local_membership(LocalMemberRow::Missing, 0);
    assert(absent is Err && absent->Err_0 is Stale); // checks drained_local_membership_result with check_drained_local_membership in ownership::membership_receipt::drained_local_membership_needs_a_single_live_draining_row
    let duplicate = drained_local_membership(LocalMemberRow::Duplicate { first: 0, second: 1 }, 0);
    assert(duplicate is Err && duplicate->Err_0 is Stale);
    let member = Member {
        instance_id: String::new(), protocol: 1, relay_address: String::new(), expires_at_ms: 20,
        draining: true, owned_agents: 0, max_owned_agents: 1,
    };
    let accepted = drained_local_membership(LocalMemberRow::Exact { index: 0, member: &member }, 19);
    assert(accepted == Ok(20));
    let result = drained_local_membership(row, now_ms);
    if let LocalMemberRow::Exact { member, .. } = row {
        assert(result is Ok <==> member.draining && now_ms < member.expires_at_ms);
        assert(result is Ok ==> result->Ok_0 == member.expires_at_ms);
    }
}

pub fn check_membership_watch(previous: MembershipWatchState, candidate_live: bool, eligibility_changed: bool) {
    let renewed = membership_watch_plan(MembershipWatchState::Expired, true, false);
    assert(renewed == (MembershipWatchPlan::Confirm { generation_increment: 2 })); // checks membership_watch_result with check_membership_watch in ownership::membership_watch_counts_withdrawals_and_confirmations
    let unchanged = membership_watch_plan(MembershipWatchState::Unavailable, false, true);
    assert(unchanged == (MembershipWatchPlan::Withdraw { generation_increment: 0 }));
    let decision = membership_watch_plan(previous, candidate_live, eligibility_changed);
    assert(decision is Confirm <==> candidate_live);
    match decision {
        MembershipWatchPlan::Confirm { generation_increment } => {
            assert(generation_increment <= 2);
            assert(generation_increment == 2 <==> previous is Expired);
            assert(previous is Unavailable ==> generation_increment == 1);
            assert(previous is Live ==> generation_increment == if eligibility_changed { 1u64 } else { 0u64 });
        }
        MembershipWatchPlan::Withdraw { generation_increment } => {
            assert(generation_increment == if previous is Unavailable { 0u64 } else { 1u64 });
        }
    }
}

pub fn check_reconciliation_owner(owner: OwnerIdentity<'_>, local: &str, remaining_ms: u64, first: bool) {
    let observed = OwnerIdentity { agent_id: "agent", instance_id: "peer", epoch: 1, protocol: PROTOCOL_VERSION };
    proof { reveal_strlit("peer"); }
    proof { reveal_strlit("local"); }
    let repeated = reconciliation_owner_lifetime(false, observed, "local", 10);
    assert(repeated is None); // checks reconciliation_owner_result with check_reconciliation_owner in ownership::reconciliation_owner_lifetime_requires_first_valid_foreign_evidence
    let accepted = reconciliation_owner_lifetime(true, observed, "local", 10);
    assert(accepted == Some(10u64));
    let result = reconciliation_owner_lifetime(first, owner, local, remaining_ms);
    assert(!first ==> result is None);
    assert(owner.protocol != PROTOCOL_VERSION || owner.epoch == 0 ==> result is None);
    assert(owner.instance_id@.len() == 0 || owner.instance_id@ == local@ ==> result is None);
    assert(first && owner.protocol == PROTOCOL_VERSION && owner.epoch > 0
        && owner.instance_id@.len() > 0 && owner.instance_id@ != local@ ==> result == Some(remaining_ms));
}

pub fn check_preferred_reconciliation(
    preference: Result<Option<&Member>, OwnershipError>, local: &str, now_ms: i64, elapsed_ms: i64,
) {
    let peer = Member {
        instance_id: String::new(), protocol: PROTOCOL_VERSION, relay_address: String::new(),
        expires_at_ms: 30, draining: false, owned_agents: 0, max_owned_agents: 1,
    };
    proof {
        reveal_strlit("local");
        assert(peer.instance_id@.len() == 0);
        assert("local"@.len() == 5);
        assert(peer.instance_id@ != "local"@);
    }
    let expired = preferred_reconciliation_defer(Ok(Some(&peer)), "local", 20, 10);
    assert(!expired); // checks preferred_reconciliation_result with check_preferred_reconciliation in ownership::reconciliation_preference_uses_projected_store_time_and_current_capacity
    let live = preferred_reconciliation_defer(Ok(Some(&peer)), "local", 20, 9);
    assert(live);
    let absent = preferred_reconciliation_defer(Ok(None), "local", 20, 9);
    assert(!absent);
    let selected = match &preference {
        Ok(Some(member)) => Some(*member),
        _ => None,
    };
    let defer = preferred_reconciliation_defer(preference, local, now_ms, elapsed_ms);
    if let Some(preferred) = selected {
        assert(defer ==> preferred.instance_id@ != local@ && !preferred.draining);
        assert(defer ==> preferred.protocol == PROTOCOL_VERSION && preferred.owned_agents < preferred.max_owned_agents);
    } else {
        assert(!defer);
    }
}

pub fn check_grant_placement_refresh(
    remaining_ns: u128, minimum_ns: u128, contained: bool, active_episode: Option<bool>,
) {
    let exact = grant_placement_refresh(200u128, 200u128, true, Some(false));
    assert(exact is RenewMember); // checks grant_placement_refresh_result with check_grant_placement_refresh in ownership::placement_grant_refresh_boundary
    let busy = grant_placement_refresh(199u128, 200u128, true, Some(true));
    assert(busy is ReadPlacement);
    let legacy = grant_placement_refresh(199u128, 200u128, false, None);
    assert(legacy is RenewMember);
    let plan = grant_placement_refresh(remaining_ns, minimum_ns, contained, active_episode);
    assert(plan is RenewMember ==> remaining_ns <= minimum_ns);
    assert(contained && active_episode != Some(false) ==> plan is ReadPlacement);
    assert(!contained && remaining_ns <= minimum_ns ==> plan is RenewMember);
}

}
