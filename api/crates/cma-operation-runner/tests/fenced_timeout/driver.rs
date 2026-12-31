use cma_operation_runner::fenced_timeout::{
    native_retry_published,
    agent_reply_slot, quiescence_evidence_matches, require_startup_open_material,
    require_startup_open_pin, retry_wake_ms, startup_agent_slot, startup_notice_action,
    startup_confirm_rollback_cause, startup_open_origin, startup_write_completion, startup_write_witness,
    startup_purge_action, startup_purge_custody, startup_purge_reservation, startup_readback_confirmation,
    startup_receipt_to_attach, startup_receipt_to_record, startup_snapshot_action,
    startup_store_context_matches, startup_store_owner_matches,
    startup_worktree_rollback_evidence, startup_worktree_rollback_scope, Confirmed, ExecError,
    FencedTimeoutGuard, OperationContext, OperationResource, Outcome, QuiescenceAuthority,
    QuiescenceEvidence, QuiescenceProof, QuiescenceTarget, RollbackCause, StartupNoticeAction,
    StartupAgentSlot, StartupOpenMaterialRefusal, StartupOpenOrigin, StartupOpenPinRefusal, StartupPurgeAction,
    StartupWriteCompletion, StartupPurgeCustody, StartupPurgeReservation, StartupSnapshotAction,
    StartupTransactionOutcome, TimeoutError, TimeoutPersistence,
};
use cma_operation_runner::ownership::OwnerIdentity;
use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use cma_types::SandboxId;
use std::{collections::VecDeque, sync::Mutex};
use tokio::time::Instant;

#[derive(Default)]
struct RegisteredCounters(Mutex<Vec<(String, Vec<(String, String)>)>>);

impl metrics::Recorder for RegisteredCounters {
    fn describe_counter(
        &self,
        _: metrics::KeyName,
        _: Option<metrics::Unit>,
        _: metrics::SharedString,
    ) {
    }
    fn describe_gauge(
        &self,
        _: metrics::KeyName,
        _: Option<metrics::Unit>,
        _: metrics::SharedString,
    ) {
    }
    fn describe_histogram(
        &self,
        _: metrics::KeyName,
        _: Option<metrics::Unit>,
        _: metrics::SharedString,
    ) {
    }
    fn register_counter(&self, key: &metrics::Key, _: &metrics::Metadata<'_>) -> metrics::Counter {
        let labels = key
            .labels()
            .map(|label| (label.key().to_owned(), label.value().to_owned()))
            .collect();
        self.0.lock().unwrap().push((key.name().to_owned(), labels));
        metrics::Counter::noop()
    }
    fn register_gauge(&self, _: &metrics::Key, _: &metrics::Metadata<'_>) -> metrics::Gauge {
        metrics::Gauge::noop()
    }
    fn register_histogram(
        &self,
        _: &metrics::Key,
        _: &metrics::Metadata<'_>,
    ) -> metrics::Histogram {
        metrics::Histogram::noop()
    }
}

#[test]
fn native_retry_counts_only_a_classified_retry() {
    let counters = RegisteredCounters::default();
    metrics::with_local_recorder(&counters, || {
        native_retry_published(None);
        assert!(counters.0.lock().unwrap().is_empty());
        native_retry_published(Some("pending"));
    });
    assert_eq!(
        *counters.0.lock().unwrap(),
        [(
            "cma_native_create_readiness_retry_total".to_owned(),
            vec![("class".to_owned(), "pending".to_owned())],
        )]
    );
}

#[test]
fn startup_open_retries_only_after_successful_hydration() {
    use cma_operation_runner::fenced_timeout::startup_open::{
        startup_open_after_hydration, StartupOpenHydration,
    };

    let original = Err::<u64, _>("unknown runtime original".to_owned());
    assert_eq!(
        startup_open_after_hydration(original.clone(), Ok::<(), &str>(())),
        StartupOpenHydration::Retry(original.clone()),
    );
    assert_eq!(
        startup_open_after_hydration(original.clone(), Err("hydration lost custody")),
        StartupOpenHydration::Return(original),
    );
}

#[test]
fn startup_open_continues_without_repeating_a_direct_reply() {
    use cma_operation_runner::fenced_timeout::startup_open::{
        startup_open_continuation, StartupOpenContinuation,
    };
    use cma_operation_runner::fenced_timeout::StartupOpenRoute;

    for (route, poll_notice) in [
        (StartupOpenRoute::TryDirect, false),
        (StartupOpenRoute::Inspect, false),
        (StartupOpenRoute::InspectWithNotice, true),
    ] {
        assert_eq!(
            startup_open_continuation::<Result<u64, &str>>(route, None),
            StartupOpenContinuation::Inspect { poll_notice }
        );
        for reply in [Ok(17), Err("original runtime error")] {
            assert_eq!(
                startup_open_continuation(route, Some(reply)),
                StartupOpenContinuation::UseDirect(reply)
            );
        }
    }
}

#[test]
fn startup_open_replays_payload_before_resolving_skills() {
    use cma_operation_runner::fenced_timeout::startup_open::{
        startup_open_payload, StartupOpenPayload,
    };

    let skills = vec!["previous resolution", "keep its order"];
    let empty = Vec::<&str>::new();
    for resolved in [None, Some(&empty), Some(&skills)] {
        assert_eq!(
            startup_open_payload(Some(String::from("original payload")), resolved),
            StartupOpenPayload::Replay(String::from("original payload"))
        );
        let StartupOpenPayload::Build(observed) = startup_open_payload(None::<String>, resolved)
        else {
            panic!("there is no payload to replay");
        };
        assert_eq!(observed, resolved);
        if let (Some(observed), Some(original)) = (observed, resolved) {
            assert!(std::ptr::eq(observed, original));
        }
    }
}

#[test]
fn startup_checkout_retains_the_exact_suffix() {
    use cma_operation_runner::fenced_timeout::startup_open::startup_checkout_detail_offset;

    let prefix = "agent_worktree_checkout_retained: ";
    for (message, detail) in [
        ("agent_worktree_checkout_retained: ordinary detail", Some("ordinary detail")),
        ("agent_worktree_checkout_retained: répertoire", Some("répertoire")),
        ("agent_worktree_checkout_retained: ", Some("")),
        ("agent_worktree_checkout_retained:  detail", Some(" detail")),
        ("agent_worktree_checkout_retained:", None),
        ("agent_purge_checkout_retained: detail", None),
        ("wrapped: agent_worktree_checkout_retained: detail", None),
        ("", None),
    ] {
        assert_eq!(
            startup_checkout_detail_offset(message.as_bytes()).map(|offset| &message[offset..]),
            detail
        );
    }
    for (index, original) in prefix.bytes().enumerate() {
        let mut altered = prefix.as_bytes().to_owned();
        altered[index] = original ^ 1;
        assert_eq!(startup_checkout_detail_offset(&altered), None);
    }
}

#[test]
fn startup_open_preserves_each_receipt_and_refusal() {
    use cma_operation_runner::fenced_timeout::startup_open::{
        startup_open_action, StartupOpenAction, StartupOpenFailure,
    };
    use cma_operation_runner::fenced_timeout::PhaseBError as TimedError;

    type OpenFailure = StartupOpenFailure<u64, i64, String, String, String>;

    for (observed, expected) in [
        (Ok(17), StartupOpenAction::Return(Ok(17))),
        (
            Err(OpenFailure::Effect(TimedError::RetryNativeHomeAt {
                ready_at: 91,
                class: Some("existing class"),
            })),
            StartupOpenAction::Return(Err(TimedError::RetryNativeHomeAt {
                ready_at: 91,
                class: Some("existing class"),
            })),
        ),
        (
            Err(OpenFailure::StartupHold),
            StartupOpenAction::RecordHold,
        ),
        (
            Err(OpenFailure::Worktree("original checkout refusal".into())),
            StartupOpenAction::RecordWorktree("original checkout refusal".into(), TimedError::Fatal),
        ),
        (
            Err(OpenFailure::Skill("original skill failure".into())),
            StartupOpenAction::RecordSkill("original skill failure".into(), TimedError::Fatal),
        ),
        (
            Err(OpenFailure::StaleFence),
            StartupOpenAction::Stop(Ok(Outcome::StaleFence), TimedError::CustodyLost),
        ),
        (
            Err(OpenFailure::Superseded),
            StartupOpenAction::Stop(Ok(Outcome::Superseded), TimedError::CustodyLost),
        ),
        (
            Err(OpenFailure::Write("unknown write confirmation".into())),
            StartupOpenAction::Stop(Err("unknown write confirmation".into()), TimedError::CustodyLost),
        ),
    ] {
        assert_eq!(startup_open_action(observed), expected);
    }
}

#[test]
fn only_custody_refusals_return_idle() {
    use cma_operation_runner::fenced_timeout::outcome_refuses_custody;

    for (outcome, refused) in [
        (Outcome::Published, false),
        (Outcome::RolledBack, false),
        (Outcome::RetryScheduled, false),
        (Outcome::AwaitingQuiescence, false),
        (Outcome::StaleFence, true),
        (Outcome::Superseded, true),
    ] {
        assert_eq!(outcome_refuses_custody(outcome), refused);
    }
}

#[test]
fn startup_stop_takes_precedence_over_ready_attachment() {
    use cma_operation_runner::fenced_timeout::{startup_attempt_completion, StartupAttemptCompletion};

    for stopped in [Ok(Outcome::StaleFence), Err(String::from("original stop error"))] {
        assert_eq!(
            startup_attempt_completion(Some(stopped.clone()), Outcome::Published),
            StartupAttemptCompletion::Stopped(stopped),
        );
    }
    for outcome in [Outcome::Published, Outcome::RolledBack] {
        assert_eq!(
            startup_attempt_completion(None::<Result<Outcome, String>>, outcome),
            StartupAttemptCompletion::Finish(outcome),
        );
    }
}

#[test]
fn startup_ready_confirmation_preserves_first_commit_and_replay() {
    use cma_operation_runner::fenced_timeout::{
        startup_ready_action, startup_ready_confirmation, AgentStartupPublication, StartupReadyRefusal,
    };

    for (publication, expected) in [
        (AgentStartupPublication::Committed, Ok(Confirmed::Applied(()))),
        (AgentStartupPublication::Replayed, Ok(Confirmed::Replayed(()))),
        (AgentStartupPublication::StaleFence, Ok(Confirmed::StaleFence)),
        (AgentStartupPublication::Superseded, Ok(Confirmed::Superseded)),
        (AgentStartupPublication::KnownAborted, Err(StartupReadyRefusal::Aborted)),
        (AgentStartupPublication::Unresolved, Err(StartupReadyRefusal::Unresolved)),
    ] {
        assert_eq!(startup_ready_confirmation(startup_ready_action(publication)), expected);
    }
}

#[test]
fn startup_rollback_lease_requires_settlement_and_current_scope() {
    use cma_operation_runner::fenced_timeout::{
        startup_read_completion, startup_rollback_lease_in_scope, StartupReadCompletion,
    };

    let lease = String::from("original numbered rollback lease");
    for (attempt, expected) in [
        (
            StartupTransactionOutcome::Settled(Some(lease.clone())),
            StartupReadCompletion::Settled(Some(lease.clone())),
        ),
        (StartupTransactionOutcome::Settled(None), StartupReadCompletion::Settled(None)),
        (
            StartupTransactionOutcome::Unknown(Some(lease.clone()), "lost acknowledgement"),
            StartupReadCompletion::DriverError("lost acknowledgement"),
        ),
        (
            StartupTransactionOutcome::Exhausted("retry exhausted"),
            StartupReadCompletion::DriverError("retry exhausted"),
        ),
        (StartupTransactionOutcome::Deadline, StartupReadCompletion::Deadline),
    ] {
        assert_eq!(startup_read_completion(attempt), expected);
    }

    assert_eq!(startup_rollback_lease_in_scope(&lease, true), Some(&lease));
    assert_eq!(startup_rollback_lease_in_scope(&lease, false), None);
}

#[test]
fn startup_retained_rollback_preserves_scope_and_custody() {
    use cma_operation_runner::fenced_timeout::{
        startup_retained_rollback, startup_rollback_custody_refusal,
    };

    for (observation, refusal) in [
        (Confirmed::Applied(()), None),
        (Confirmed::Replayed(()), None),
        (Confirmed::StaleFence, Some(Confirmed::StaleFence)),
        (Confirmed::Superseded, Some(Confirmed::Superseded)),
    ] {
        assert_eq!(startup_rollback_custody_refusal(observation), refusal);
    }
    for cause in [RollbackCause::Deadline, RollbackCause::EffectRefused, RollbackCause::CreateCredentialExpiry] {
        assert_eq!(startup_retained_rollback(cause, true), (Confirmed::Applied(cause), true));
        assert_eq!(startup_retained_rollback(cause, false), (Confirmed::Superseded, false));
    }
}

#[test]
fn startup_fence_allows_only_applied_effects() {
    use cma_operation_runner::fenced_timeout::startup_fence_allows_effect;

    assert!(startup_fence_allows_effect(Confirmed::Applied(())));
    assert!(!startup_fence_allows_effect(Confirmed::Replayed(())));
    assert!(!startup_fence_allows_effect(Confirmed::StaleFence));
    assert!(!startup_fence_allows_effect(Confirmed::Superseded));
}

#[test]
fn startup_rollback_keeps_the_first_failure_evidence() {
    use cma_operation_runner::fenced_timeout::{
        startup_rollback_failure_evidence, StartupRollbackFailureEvidence,
    };

    let worktree = String::from("original Worktree evidence");
    let skill = String::from("original skill evidence");
    for (first, second, expected) in [
        (Some(&worktree), Some(&skill), StartupRollbackFailureEvidence::Worktree(&worktree)),
        (Some(&worktree), None, StartupRollbackFailureEvidence::Worktree(&worktree)),
        (None, Some(&skill), StartupRollbackFailureEvidence::Skill(&skill)),
        (None, None, StartupRollbackFailureEvidence::None),
    ] {
        assert_eq!(startup_rollback_failure_evidence(first, second), expected);
    }
}

#[test]
fn startup_rollback_admission_keeps_exact_timing_and_refusals() {
    use cma_operation_runner::fenced_timeout::{
        startup_lease_phase, startup_rollback_admission, StartupLeaseTiming, StartupRollbackAdmission,
    };

    for (requested, expected) in [
        (None, StartupRollbackAdmission::Superseded),
        (Some(RollbackCause::CreateCredentialExpiry), StartupRollbackAdmission::Conflict),
        (
            Some(RollbackCause::Deadline),
            StartupRollbackAdmission::Write {
                cause: RollbackCause::Deadline,
                timing: StartupLeaseTiming::ExecutionExpired,
                retain_failure_evidence: false,
            },
        ),
        (
            Some(RollbackCause::EffectRefused),
            StartupRollbackAdmission::Write {
                cause: RollbackCause::EffectRefused,
                timing: StartupLeaseTiming::Executing,
                retain_failure_evidence: true,
            },
        ),
    ] {
        assert_eq!(startup_rollback_admission(requested), expected);
    }
    assert!(matches!(startup_lease_phase(StartupLeaseTiming::Executing), OpExecPhase::Executing));
    assert!(matches!(startup_lease_phase(StartupLeaseTiming::ExecutionExpired), OpExecPhase::Executing));
    assert!(matches!(startup_lease_phase(StartupLeaseTiming::RollingBack), OpExecPhase::FencingRollback));
}

#[test]
fn startup_rollback_cause_survives_confirmation_and_readback() {
    let cause = RollbackCause::EffectRefused;
    for (observed, expected) in [
        (Confirmed::Applied(()), Confirmed::Applied(cause)),
        (Confirmed::Replayed(()), Confirmed::Replayed(cause)),
        (Confirmed::StaleFence, Confirmed::StaleFence),
        (Confirmed::Superseded, Confirmed::Superseded),
    ] {
        assert_eq!(startup_confirm_rollback_cause(observed, cause), expected);
    }

    let marker = (cause, String::from("rollback witness"));
    let ((transition, witness), commit) = startup_write_witness(Confirmed::Applied(()), marker.clone());
    assert!(commit);
    let applied = startup_confirm_rollback_cause(transition, cause);
    let unknown = StartupTransactionOutcome::Unknown((applied, witness), "lost acknowledgement");
    assert_eq!(startup_write_completion(unknown), StartupWriteCompletion::Readback(marker));

    let settled: StartupTransactionOutcome<(Confirmed<RollbackCause>, Option<()>), ()> =
        StartupTransactionOutcome::Settled((Confirmed::Replayed(cause), None));
    assert_eq!(startup_write_completion(settled), StartupWriteCompletion::Confirmed(Confirmed::Replayed(cause)));
}

#[test]
fn startup_retry_accepts_deadline_equality_without_overflow() {
    use cma_operation_runner::fenced_timeout::startup_retry_within_deadline;

    for (ready_at_ms, deadline_ms, expected) in [
        (300, 300, true),
        (301, 300, false),
        (i64::MIN, i64::MAX, true),
        (i64::MAX, i64::MIN, false),
    ] {
        assert_eq!(startup_retry_within_deadline(ready_at_ms, deadline_ms), expected);
    }
}

#[test]
fn startup_retry_increments_the_exact_attempt_without_wrapping() {
    use cma_operation_runner::fenced_timeout::{startup_retry_attempt, StartupRetryAttempt};

    for (attempt, current, next) in [
        (0, 0, 1),
        (17, 17, 18),
        (u32::MAX, 4_294_967_295, 4_294_967_296),
    ] {
        assert_eq!(
            startup_retry_attempt(attempt),
            StartupRetryAttempt { current, increment: 1, next },
        );
    }
}

#[test]
fn startup_hold_takes_priority_over_the_ordinary_retry_deadline() {
    use cma_operation_runner::fenced_timeout::{startup_retry_admission, startup_retry_within_deadline, StartupRetryAdmission};

    for (hold, ready, expected) in [
        (Some(9), 30, StartupRetryAdmission::Hold(9)),
        (Some(i64::MAX), i64::MIN, StartupRetryAdmission::Hold(i64::MAX)),
        (None, 29, StartupRetryAdmission::Schedule(29)),
        (None, i64::MIN, StartupRetryAdmission::Schedule(i64::MIN)),
        (None, 30, StartupRetryAdmission::Schedule(30)),
    ] {
        assert_eq!(startup_retry_admission(hold, ready), expected);
    }
    assert!(startup_retry_within_deadline(29, 29));
    assert!(!startup_retry_within_deadline(30, 29));
}

#[test]
fn startup_deadline_guard_preserves_the_three_timing_modes() {
    use cma_operation_runner::fenced_timeout::{
        startup_deadline_guard, StartupDeadlineGuard, StartupLeaseTiming,
    };

    for (timing, expected) in [
        (StartupLeaseTiming::Executing, Some(StartupDeadlineGuard::BeforeDeadline)),
        (
            StartupLeaseTiming::ExecutionExpired,
            Some(StartupDeadlineGuard::AtOrAfter { headroom_ms: 3_000 }),
        ),
        (StartupLeaseTiming::RollingBack, None),
    ] {
        assert_eq!(startup_deadline_guard(timing), expected);
    }
}

#[test]
fn startup_owner_write_requires_current_authority() {
    use cma_operation_runner::fenced_timeout::{
        startup_owner_write_confirmation, StartupOwnerWrite,
    };

    for (observed, expected) in [
        (StartupOwnerWrite::Written { authority_current: true }, Ok(Confirmed::Applied(()))),
        (StartupOwnerWrite::Written { authority_current: false }, Ok(Confirmed::Superseded)),
        (StartupOwnerWrite::Conflict, Ok(Confirmed::Superseded)),
        (StartupOwnerWrite::Failed("original fence write error"), Err("original fence write error")),
    ] {
        assert_eq!(startup_owner_write_confirmation(observed), expected);
    }
}

#[test]
fn startup_open_pin_requires_both_stored_identity_fields() {
    use cma_operation_runner::fenced_timeout::{startup_open_pin_fields, StartupOpenPinFields};

    use StartupOpenPinFields::{Corrupt, Initial, Pinned};

    let payload = String::from("Open payload");
    let provenance = String::from("original provenance");
    let pin = Pinned { payload: &payload, provenance: &provenance };
    let pin_with_skills = Pinned { payload: &payload, provenance: &provenance };
    for (stored_payload, stored_provenance, skills, expected) in [
        (None, None, None, Initial),
        (None, None, Some(()), Corrupt),
        (None, Some(&provenance), None, Corrupt),
        (None, Some(&provenance), Some(()), Corrupt),
        (Some(&payload), None, None, Corrupt),
        (Some(&payload), None, Some(()), Corrupt),
        (Some(&payload), Some(&provenance), None, pin),
        (Some(&payload), Some(&provenance), Some(()), pin_with_skills),
    ] {
        let actual = startup_open_pin_fields(stored_payload, stored_provenance, skills);
        assert_eq!(actual, expected);
        if let Pinned { payload: actual_payload, provenance: actual_provenance } = actual {
            assert!(std::ptr::eq(actual_payload, &payload));
            assert!(std::ptr::eq(actual_provenance, &provenance));
        }
    }
}

#[test]
fn startup_open_pin_only_reads_back_an_unknown_write_with_a_witness() {
    let witness = String::from("exact Open witness");
    for (attempt, expected) in [
        (
            StartupTransactionOutcome::Settled((Confirmed::Replayed(()), Some(witness.clone()))),
            StartupWriteCompletion::Confirmed(Confirmed::Replayed(())),
        ),
        (
            StartupTransactionOutcome::Unknown((Confirmed::Applied(()), Some(witness.clone())), "unknown"),
            StartupWriteCompletion::Readback(witness),
        ),
        (
            StartupTransactionOutcome::Unknown((Confirmed::Applied(()), None), "no witness"),
            StartupWriteCompletion::DriverError("no witness"),
        ),
        (
            StartupTransactionOutcome::Exhausted("retry exhausted"),
            StartupWriteCompletion::DriverError("retry exhausted"),
        ),
        (
            StartupTransactionOutcome::Deadline,
            StartupWriteCompletion::Deadline,
        ),
    ] {
        assert_eq!(startup_write_completion(attempt), expected);
    }
}

#[test]
fn startup_open_transition_only_commits_an_applied_write() {
    for (confirmation, should_commit) in [
        (Confirmed::Applied(()), true),
        (Confirmed::Replayed(()), false),
        (Confirmed::StaleFence, false),
        (Confirmed::Superseded, false),
    ] {
        let witness = String::from("original Open witness");
        let expected = should_commit.then(|| witness.clone());
        assert_eq!(
            startup_write_witness(confirmation, witness),
            ((confirmation, expected), should_commit),
        );
    }
}

#[test]
fn startup_store_context_requires_the_numbered_claim() {
    let admitted = operation();
    let claim = admitted.lease.observe();
    let changed_id = cma_sandbox_domain::lease::LeaseObservation { id: "other", ..claim };
    let changed_fence = cma_sandbox_domain::lease::LeaseObservation { fence: claim.fence + 1, ..claim };
    for (resource, observed, epoch, expected) in [
        ("agent", &claim, Some(7), true),
        ("other-agent", &claim, Some(7), false),
        ("agent", &changed_id, Some(7), false),
        ("agent", &changed_fence, Some(7), false),
        ("agent", &claim, Some(8), false),
        ("agent", &claim, None, false),
    ] {
        assert_eq!(startup_store_context_matches(resource, observed, 7, "agent", &claim, epoch), expected);
    }
}

#[test]
fn startup_store_owner_requires_the_claimed_member() {
    let admitted = operation();
    let claim = admitted.lease.observe();
    let owner = OwnerIdentity { agent_id: "agent", instance_id: claim.owner, epoch: 7, protocol: 4 };
    for (token, epoch, expected) in [
        (owner, Some(7), true),
        (OwnerIdentity { agent_id: "other-agent", ..owner }, Some(7), false),
        (OwnerIdentity { instance_id: "other-member", ..owner }, Some(7), false),
        (OwnerIdentity { epoch: 8, ..owner }, Some(7), false),
        (owner, None, false),
    ] {
        assert_eq!(startup_store_owner_matches(token, "agent", &claim, epoch), expected);
    }
}

#[test]
fn startup_open_origin_preserves_the_original_fence() {
    let admitted = operation();
    let mut observation = admitted.lease.observe();
    observation.kind = MajorOpKind::StartAgent;
    observation.fence = 17;
    for (phase, origin, expected) in [
        (OpExecPhase::Executing, 17, StartupOpenOrigin::Use(17)),
        (OpExecPhase::Executing, 9, StartupOpenOrigin::Use(9)),
        (OpExecPhase::Executing, 0, StartupOpenOrigin::Corrupt),
        (OpExecPhase::Executing, 18, StartupOpenOrigin::Corrupt),
        (OpExecPhase::FencingRollback, 17, StartupOpenOrigin::NotExecuting),
        (OpExecPhase::FencingRollback, 18, StartupOpenOrigin::NotExecuting),
    ] {
        observation.phase = phase;
        observation.origin = origin;
        assert_eq!(startup_open_origin(&observation), expected);
    }
}

#[test]
fn startup_snapshot_only_commits_the_replay_witness() {
    assert_eq!(
        startup_snapshot_action::<u8>(Ok(Confirmed::Replayed(()))),
        StartupSnapshotAction::ConfirmReplay
    );
    for witness in [
        Ok(Confirmed::Applied(())),
        Ok(Confirmed::StaleFence),
        Ok(Confirmed::Superseded),
        Err(13),
    ] {
        assert_eq!(startup_snapshot_action(witness), StartupSnapshotAction::Abort(witness));
    }
}

#[test]
fn startup_readback_requires_commit_and_current_scope() {
    for (commit, scope_current, expected) in [
        (CommitResolution::Committed, true, Some(Confirmed::Replayed(73))),
        (CommitResolution::Committed, false, Some(Confirmed::Superseded)),
        (CommitResolution::Retry("retry"), true, None),
        (CommitResolution::Unknown("unknown"), true, None),
        (CommitResolution::Failed("failed"), true, None),
        (CommitResolution::Unknown("unknown"), false, None),
    ] {
        assert_eq!(startup_readback_confirmation(commit, scope_current, 73), expected);
    }
}

#[test]
fn startup_open_material_keeps_unavailable_distinct_from_stale_custody() {
    let material = String::from("original numbered Open");
    assert_eq!(
        require_startup_open_material::<_, String>(Ok(Some(material))),
        Ok(String::from("original numbered Open"))
    );
    assert_eq!(
        require_startup_open_material::<String, String>(Ok(None)),
        Err(StartupOpenMaterialRefusal::StaleFence)
    );
    assert_eq!(
        require_startup_open_material::<String, _>(Err(String::from("read unavailable"))),
        Err(StartupOpenMaterialRefusal::Store(String::from("read unavailable")))
    );
}

#[test]
fn startup_purge_preserves_target_and_refusal_order() {
    let slot = QuiescenceTarget::AgentSlot {
        runtime_id: "runtime".into(),
        boot_id: "boot".into(),
        slot: "saved-slot".into(),
        authority_fence: 41,
    };
    assert_eq!(
        startup_agent_slot(&slot),
        Some(StartupAgentSlot {
            runtime_id: "runtime",
            boot_id: "boot",
            slot: "saved-slot",
            authority_fence: 41,
        })
    );
    assert_eq!(startup_agent_slot(&operation().quiescence_target), None);
    assert_eq!(
        startup_agent_slot(&QuiescenceTarget::RetainedRuntime {
            runtime_id: "runtime".into(),
            boot_id: "boot".into(),
            home_identity: "home".into(),
        }),
        None
    );
    assert!(matches!(
        startup_purge_reservation(None::<u8>, false),
        StartupPurgeReservation::Superseded
    ));
    assert!(matches!(
        startup_purge_reservation(Some(23), false),
        StartupPurgeReservation::Superseded
    ));
    assert!(matches!(
        startup_purge_reservation(None::<u8>, true),
        StartupPurgeReservation::Wait
    ));
    assert!(matches!(
        startup_purge_reservation(Some(23), true),
        StartupPurgeReservation::Use(23)
    ));
    assert!(matches!(
        startup_purge_custody(&None::<u8>, None),
        StartupPurgeCustody::StaleFence
    ));
    assert!(matches!(
        startup_purge_custody(&None::<u8>, Some(false)),
        StartupPurgeCustody::StaleFence
    ));
    assert!(matches!(
        startup_purge_custody(&None::<u8>, Some(true)),
        StartupPurgeCustody::StaleFence
    ));
    assert!(matches!(
        startup_purge_custody(&Some(7), None),
        StartupPurgeCustody::ReadScope
    ));
    assert!(matches!(
        startup_purge_custody(&Some(7), Some(false)),
        StartupPurgeCustody::Superseded
    ));
    assert!(matches!(
        startup_purge_custody(&Some(7), Some(true)),
        StartupPurgeCustody::Send
    ));
}

#[test]
fn startup_worktree_rollback_requires_exact_scope_and_evidence() {
    assert!(startup_worktree_rollback_scope(
        MajorOpKind::StartAgent,
        OpExecPhase::FencingRollback
    ));
    assert!(!startup_worktree_rollback_scope(
        MajorOpKind::StartAgent,
        OpExecPhase::Executing
    ));
    assert!(!startup_worktree_rollback_scope(
        MajorOpKind::StopAgent,
        OpExecPhase::FencingRollback
    ));

    let pin = "0123456789aBcDeF".repeat(4);
    let short = "a".repeat(40);
    let overlong = "a".repeat(65);
    let non_hex = format!("{}z", "a".repeat(63));
    let non_ascii = format!("{}é", "a".repeat(62));
    let key = "supervisor:open";
    let detail = "Retained checkout";
    for (observed_key, observed_pin, observed_detail, allowed) in [
        (key, pin.as_str(), detail, true),
        ("unrelated:open", pin.as_str(), detail, false),
        (key, short.as_str(), detail, false),
        (key, overlong.as_str(), detail, false),
        (key, non_hex.as_str(), detail, false),
        (key, non_ascii.as_str(), detail, false),
        (key, pin.as_str(), "", false),
    ] {
        assert_eq!(
            startup_worktree_rollback_evidence(key, observed_key, observed_pin, observed_detail),
            allowed
        );
    }
}

#[test]
fn startup_open_requires_a_confirmed_pin_and_keeps_refusals() {
    for (written, expected) in [
        (Ok(Confirmed::Applied(())), Ok(())),
        (Ok(Confirmed::Replayed(())), Ok(())),
        (
            Ok(Confirmed::StaleFence),
            Err(StartupOpenPinRefusal::StaleFence),
        ),
        (
            Ok(Confirmed::Superseded),
            Err(StartupOpenPinRefusal::Superseded),
        ),
        (
            Err(String::from("unknown commit")),
            Err(StartupOpenPinRefusal::Store(String::from("unknown commit"))),
        ),
    ] {
        assert_eq!(require_startup_open_pin(written), expected);
    }
}

#[test]
fn startup_notice_confirmation_preserves_custody_and_stops_polling() {
    for (confirmation, action) in [
        (Confirmed::Applied(()), StartupNoticeAction::WaitForOpen),
        (Confirmed::Replayed(()), StartupNoticeAction::WaitForOpen),
        (Confirmed::StaleFence, StartupNoticeAction::StaleFence),
        (Confirmed::Superseded, StartupNoticeAction::Superseded),
    ] {
        assert_eq!(startup_notice_action(confirmation), action);
    }
}

#[test]
fn startup_purge_preserves_exact_proof_and_refusal() {
    for (observed, action) in [
        (None, StartupPurgeAction::WaitForProof),
        (
            Some(Confirmed::Applied(String::from("applied-proof"))),
            StartupPurgeAction::UseProof(String::from("applied-proof")),
        ),
        (
            Some(Confirmed::Replayed(String::from("replayed-proof"))),
            StartupPurgeAction::UseProof(String::from("replayed-proof")),
        ),
        (Some(Confirmed::StaleFence), StartupPurgeAction::StaleFence),
        (Some(Confirmed::Superseded), StartupPurgeAction::Superseded),
    ] {
        assert_eq!(startup_purge_action(observed), action);
    }
}

#[test]
fn startup_records_only_the_original_confirmed_ready_receipt() {
    for confirmation in [Confirmed::Applied(()), Confirmed::Replayed(())] {
        let original = String::from("ready-receipt");
        let allocation = original.as_ptr();
        let recorded = startup_receipt_to_record(original, confirmation).unwrap();
        assert_eq!(recorded, "ready-receipt");
        assert_eq!(recorded.as_ptr(), allocation);
    }
    for refusal in [Confirmed::StaleFence, Confirmed::Superseded] {
        assert!(startup_receipt_to_record(String::from("unconfirmed-receipt"), refusal).is_none());
    }
}

fn operation() -> OperationContext {
    OperationContext {
        sandbox_id: SandboxId("sandbox".into()),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "operation".into(),
            MajorOpKind::RemoveWorkspace,
            "owner".into(),
            0,
        )
        .unwrap(),
        owner_epoch: 3,
        runtime_generation: 7,
        attempt: 1,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "allocation".into(),
            claim: None,
            controller: None,
        },
    }
}

fn evidence(context: &OperationContext) -> QuiescenceEvidence {
    QuiescenceEvidence::Allocation {
        authority: QuiescenceAuthority {
            action_key: context.quiescence_key().to_string(),
            runtime_generation: 7,
            owner_member: "owner".into(),
            owner_epoch: 3,
        },
        target: context.quiescence_target.clone(),
        late_requests_fenced: true,
        inventory_complete: true,
        surviving_pods: 0,
    }
}

#[test]
fn rollback_evidence_keeps_epoch_phase_and_physical_finality() {
    let mut context = operation();
    let observed = evidence(&context);
    assert!(QuiescenceProof::confirm(&context, observed.clone()).is_none());

    context.lease.phase = OpExecPhase::FencingRollback;
    assert!(QuiescenceProof::confirm(&context, observed.clone()).is_some());
    assert!(!quiescence_evidence_matches(
        &context,
        "different-key",
        &observed
    ));

    let QuiescenceEvidence::Allocation {
        mut authority,
        target,
        ..
    } = observed
    else {
        unreachable!()
    };
    authority.owner_epoch = 2;
    assert!(QuiescenceProof::confirm(
        &context,
        QuiescenceEvidence::Allocation {
            authority,
            target,
            late_requests_fenced: true,
            inventory_complete: true,
            surviving_pods: 0,
        },
    )
    .is_none());
    assert!(!RollbackCause::CreateCredentialExpiry.applies_to(&context));
    assert!(RollbackCause::Deadline.applies_to(&context));
}

#[test]
fn retry_wake_and_outcome_require_the_confirmed_write() {
    assert_eq!(retry_wake_ms(10, 9), 1);
    assert_eq!(retry_wake_ms(10, 10), 0);
    assert_eq!(retry_wake_ms(i64::MAX, i64::MIN), i64::MAX as u64);
    for (observed, emit, expected) in [
        (Confirmed::Applied(()), true, Outcome::RetryScheduled),
        (Confirmed::Replayed(()), true, Outcome::RetryScheduled),
        (Confirmed::StaleFence, false, Outcome::StaleFence),
        (Confirmed::Superseded, false, Outcome::Superseded),
    ] {
        assert_eq!(observed.confirms_retry(), emit);
        assert_eq!(observed.resolve(Outcome::RetryScheduled), expected);
    }
}

#[derive(Debug, thiserror::Error)]
#[error("retained runtime unverified")]
struct TestError;

impl TimeoutError for TestError {
    fn retained_runtime_unverified() -> Self {
        Self
    }
}

struct RecordingPort {
    steps: Mutex<Vec<&'static str>>,
    refreshes: Mutex<VecDeque<Option<u64>>>,
    fence: Confirmed<RollbackCause>,
}

impl Default for RecordingPort {
    fn default() -> Self {
        Self {
            steps: Mutex::default(),
            refreshes: Mutex::new([Some(3), Some(3)].into()),
            fence: Confirmed::Replayed(RollbackCause::Deadline),
        }
    }
}

impl RecordingPort {
    fn record(&self, step: &'static str) {
        self.steps.lock().unwrap().push(step);
    }
}

#[async_trait::async_trait]
impl TimeoutPersistence for RecordingPort {
    type Error = TestError;

    async fn refresh_incarnation(
        &self,
        context: &OperationContext,
    ) -> Result<Option<OperationContext>, TestError> {
        self.record("refresh");
        Ok(self
            .refreshes
            .lock()
            .unwrap()
            .pop_front()
            .unwrap()
            .map(|epoch| {
                let mut current = context.clone();
                current.owner_epoch = epoch;
                current
            }))
    }

    async fn mark_fencing_rollback(
        &self,
        _: &OperationContext,
        cause: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackCause>, TestError> {
        self.record("fence");
        assert_eq!(cause, None);
        Ok(self.fence)
    }

    async fn schedule_retry(
        &self,
        _: &OperationContext,
        _: i64,
    ) -> Result<Confirmed<()>, TestError> {
        panic!("unexpected retry")
    }

    fn arm_retry_wake(&self, _: Instant, _: i64) {
        panic!("unexpected retry wake");
    }
}

#[tokio::test]
async fn rollback_driver_awaits_fence_then_quiescence_then_readback_then_publication() {
    let port = RecordingPort {
        fence: Confirmed::Replayed(RollbackCause::EffectRefused),
        ..RecordingPort::default()
    };
    let mut context = operation();
    context.lease.phase = OpExecPhase::FencingRollback;
    let guard = FencedTimeoutGuard::new(&port, &|| panic!("rollback must skip the wall sample"));

    let result = guard
        .run(
            &context,
            async { panic!("rollback must skip forward dispatch") },
            async |fenced| {
                port.record("quiescence");
                assert_eq!(fenced.lease.phase, OpExecPhase::FencingRollback);
                Ok(QuiescenceProof::confirm(fenced, evidence(fenced)))
            },
            async |(): ()| panic!("rollback must skip forward publication"),
            async |_: QuiescenceProof, cause| {
                port.record("publish");
                assert_eq!(cause, RollbackCause::EffectRefused);
                Ok(Confirmed::Applied(()))
            },
        )
        .await
        .unwrap();

    assert_eq!(result, Outcome::RolledBack);
    assert_eq!(
        *port.steps.lock().unwrap(),
        ["refresh", "fence", "quiescence", "refresh", "publish"]
    );
}

#[tokio::test]
async fn rollback_driver_stops_before_publication_without_current_proof() {
    let replay = Confirmed::Replayed(RollbackCause::Deadline);
    let before_fence = &["refresh"][..];
    let fenced = &["refresh", "fence"][..];
    let observed = &["refresh", "fence", "quiescence"][..];
    let reread = &["refresh", "fence", "quiescence", "refresh"][..];
    let cases = [
        (
            replay,
            vec![None],
            true,
            Some(Outcome::Superseded),
            before_fence,
        ),
        (
            Confirmed::StaleFence,
            vec![Some(3)],
            true,
            Some(Outcome::StaleFence),
            fenced,
        ),
        (
            Confirmed::Superseded,
            vec![Some(3)],
            true,
            Some(Outcome::Superseded),
            fenced,
        ),
        (
            replay,
            vec![Some(3)],
            false,
            Some(Outcome::AwaitingQuiescence),
            observed,
        ),
        (
            replay,
            vec![Some(3), None],
            true,
            Some(Outcome::Superseded),
            reread,
        ),
        (replay, vec![Some(3), Some(4)], true, None, reread),
    ];

    let mut context = operation();
    context.lease.phase = OpExecPhase::FencingRollback;
    for (fence, refreshes, has_finality, expected, steps) in cases {
        let port = RecordingPort {
            steps: Mutex::default(),
            refreshes: Mutex::new(refreshes.into()),
            fence,
        };
        let guard =
            FencedTimeoutGuard::new(&port, &|| panic!("rollback must skip the wall sample"));
        let outcome = guard
            .run(
                &context,
                async { panic!("rollback must skip forward dispatch") },
                async |fenced| {
                    port.record("quiescence");
                    if has_finality {
                        Ok(Some(
                            QuiescenceProof::confirm(fenced, evidence(fenced)).unwrap(),
                        ))
                    } else {
                        Ok(None)
                    }
                },
                async |(): ()| panic!("rollback must skip forward publication"),
                async |_: QuiescenceProof, _| panic!("refused rollback must skip publication"),
            )
            .await;

        match expected {
            Some(expected) => assert_eq!(outcome.unwrap(), expected),
            None => assert!(matches!(outcome, Err(ExecError::MismatchedProof))),
        }
        assert_eq!(*port.steps.lock().unwrap(), steps);
    }
}

#[test]
fn startup_attaches_only_the_original_published_receipt_under_current_scope() {
    let receipt = String::from("open-conversation");
    let attached = startup_receipt_to_attach(&receipt, true, Outcome::Published).unwrap();
    assert!(std::ptr::eq(attached, &receipt));
    assert!(startup_receipt_to_attach(&receipt, false, Outcome::Published).is_none());
    for outcome in [
        Outcome::RolledBack,
        Outcome::RetryScheduled,
        Outcome::AwaitingQuiescence,
        Outcome::StaleFence,
        Outcome::Superseded,
    ] {
        assert!(startup_receipt_to_attach(&receipt, true, outcome).is_none());
        assert!(startup_receipt_to_attach(&receipt, false, outcome).is_none());
    }
}

#[tokio::test]
async fn startup_waits_for_open_and_for_the_ready_write_confirmation() {
    use cma_runtime_wire::fenced::FencedReceipt;
    use std::future::Future;
    use std::task::{Context, Poll, Waker};
    use tokio::sync::oneshot;

    let lease = ActiveOpLease::successor(
        None,
        "startup".into(),
        MajorOpKind::StartAgent,
        "owner".into(),
        0,
    )
    .unwrap();
    let fence = lease.op_fence;
    let context = OperationContext {
        resource: OperationResource::Agent("agent".into()),
        lease,
        quiescence_target: QuiescenceTarget::AgentSlot {
            runtime_id: "runtime".into(),
            boot_id: "boot".into(),
            slot: "agent".into(),
            authority_fence: fence,
        },
        ..operation()
    };

    for (confirmation, expected) in [
        (Confirmed::Applied(()), Outcome::Published),
        (Confirmed::Replayed(()), Outcome::Published),
        (Confirmed::StaleFence, Outcome::StaleFence),
        (Confirmed::Superseded, Outcome::Superseded),
    ] {
        let port = RecordingPort::default();
        let clock = || {
            port.record("clock");
            0
        };
        let guard = FencedTimeoutGuard::new(&port, &clock);
        let (send_open, open) = oneshot::channel::<FencedReceipt<&str, ()>>();
        let (send_confirmation, confirm_ready) = oneshot::channel();
        let mut future = std::pin::pin!(guard.run(
            &context,
            async {
                port.record("open");
                let reply = open.await.unwrap();
                assert_eq!(
                    agent_reply_slot(&context.quiescence_target, reply.reply_evidence()),
                    Some("agent"),
                );
                Ok(reply)
            },
            async |_| -> Result<Option<QuiescenceProof>, _> {
                panic!("live startup must skip rollback")
            },
            async |receipt| {
                port.record("ready");
                assert_eq!(receipt, FencedReceipt::new(fence, "conversation"));
                Ok(confirm_ready.await.unwrap())
            },
            async |_, _| panic!("live startup must skip rollback publication"),
        ));
        let mut task = Context::from_waker(Waker::noop());

        assert!(future.as_mut().poll(&mut task).is_pending());
        assert_eq!(*port.steps.lock().unwrap(), ["clock", "open"]);

        send_open
            .send(FencedReceipt::new(fence, "conversation"))
            .unwrap();
        assert!(future.as_mut().poll(&mut task).is_pending());
        assert_eq!(
            *port.steps.lock().unwrap(),
            ["clock", "open", "clock", "ready"]
        );

        send_confirmation.send(confirmation).unwrap();
        let Poll::Ready(Ok(outcome)) = future.as_mut().poll(&mut task) else {
            panic!("startup must return the confirmed write result");
        };
        assert_eq!(outcome, expected);
        assert_eq!(
            *port.steps.lock().unwrap(),
            ["clock", "open", "clock", "ready"]
        );
    }
}
