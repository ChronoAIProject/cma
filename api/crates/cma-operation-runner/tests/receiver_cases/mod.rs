use cma_operation_runner::fenced_timeout::{OperationResource, ProviderObjectVersion, QuiescenceTarget};
use cma_operation_runner::receiver::{active_grant_numbers_match, active_image_update_source_matches, allocated_home_route, takeover_operation_scope, undispatched_create_scope, AllocatedHomeRoute};
use cma_operation_runner::receiver::{operation_grant_route, OperationGrantRoute};
use cma_operation_runner::receiver::{agent_stop_workspace, agent_worker_route, AgentWorkerRoute};
use cma_operation_runner::receiver::startup_direct_confirmation;
use cma_sandbox_domain::status::WorkspaceStatus;
use cma_operation_runner::receiver::renewing_send::{
    receiver_renewal_completion, receiver_reply_can_publish, ReceiverRenewalCompletion,
};
use cma_operation_runner::receiver::{receiver_identity_evidence_matches, ReceiverIdentityEvidence, ReceiverTargetIdentity};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_operation_runner::ownership::OwnerIdentity;
use cma_operation_runner::receiver::{
    startup_inspection_needs_confirmation, startup_lease_is_successor, startup_open_reply_matches,
    startup_open_request_matches, startup_provenance_matches,
    startup_purge_fence_is_newer, startup_receiver_owner_matches,
    startup_reconnect_conversation_matches, startup_retained_checkout_pin, startup_runtime_target,
    StartupOpenIdentity, StartupOpenResources, StartupProvenance,
};
use cma_operation_runner::receiver::{
    advance_receiver_server_time, agent_candidate_claim_matches, agent_worker_status_matches,
    allocated_receiver_home_matches,
    anchored_receiver_generation_matches, cached_receiver_has_headroom, cached_receiver_matches,
    cold_receiver_parent_matches, cold_rollback_step, cooperative_retirement_eligible,
    displaced_claim_action, displaced_lease_owned_by, drain_failure_phase,
    drain_outcome_to_publish, drain_revocation, idle_reopen_binding_matches, idle_reopen_read,
    idle_reopen_receipt_matches, image_rollback_read, image_update_grant_generation_matches,
    image_update_home_eligible, image_update_receiver_plan, image_update_replacement_generation,
    matches_revive_replacement, original_receiver_launch_is_absent, provider_entry,
    provider_permit_replay, provider_replay_read, provider_startup_window_ms,
    provider_startup_window_required, provisioning_create, provisioning_readback,
    receiver_challenge_admission, receiver_custody_retry, receiver_epoch_requires_binding,
    receiver_grant_matches, receiver_grant_plan, receiver_native_claim_matches,
    receiver_operation_expiry, receiver_operation_renews, receiver_owner_echo_matches, receiver_placement_renewal,
    receiver_readback_plan, receiver_remaining_ms, receiver_renewal_plan,
    receiver_renewal_progress, receiver_retry_batch, receiver_rollback_plan,
    receiver_runtime_binding, receiver_scope_identity_matches, receiver_send_action,
    renewed_receiver_deadline, renewed_receiver_matches, require_retryable,
    retirement_grace_elapsed, retirement_timer_action, revive_dispatch_read, revive_receiver_read,
    sandbox_worker_status, startup_conversation_generation, takeover_read, valid_open_conversation_id,
    worker_claim_matches,
    worker_lease_acquisition, worker_receiver_authorizes, worker_receiver_token,
    worker_unbound_create_authorizes,
    CachedReceiver, ChallengeAdmission, ColdRollbackEvidence, ColdRollbackRead,
    DisplacedClaimAction, DrainCause, DrainRevocation, HandoffFailure, IdleReopenRead,
    ImageRollbackRead, ImageUpdateLaunchRead, ImageUpdateReceiverPlan, PresentReceiver,
    ProviderEntry, ProviderPermit, ProviderReplayRead, ReceiverAcknowledgement, ReceiverChallenge,
    ReceiverClaim, ReceiverClaimIdentity, ReceiverClaimPurpose, ReceiverGrantCustody,
    ReceiverGrantObservation, ReceiverGrantPlan, ReceiverGrantRefresh, ReceiverGrantStep,
    ReceiverGrantWindow, ReceiverIdentity, ReceiverNativeClaim, ReceiverPlacementRenewal,
    ReceiverReadbackPlan, ReceiverRenewal, ReceiverRetryBatch, ReceiverRollbackPlan,
    ReceiverSendAction, ReceiverSendObservation, RetainedReceiver, RetirementTimerAction,
    ReviveReceiverRead, RollbackAnchor, TakeoverRead,
    WorkerLeaseAcquisition, WorkerReceiverAuthority, WorkerReclaim, RETRIES_PER_PASS,
};
use cma_operation_runner::receiver::{
    native_claim_home_policy_matches, native_claim_labels_match, native_claim_policies_match,
    native_claim_request_ids_match, native_claim_secrets_match, NativeClaimHomeMode,
    NativeClaimHomePolicy, NativeClaimPolicies, NativeClaimRequestIds,
};
use cma_operation_runner::receiver::{
    provider_object_frame_matches, receiver_claim_context_matches,
};
use cma_operation_runner::receiver::{
    active_receiver_parent, cold_native_handle_matches, retained_sandbox_receiver,
    image_update_replacement_ids_match, image_update_replacement_receipt_matches,
    ReceiverQuiescence, ReceiverResource,
};
use cma_runtime_wire::owner_protocol::SandboxOwnerToken;
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind, OpExecPhase},
    ownership::OwnershipError,
    placement::WorkScope,
    status::{AgentStatus, SandboxStatus},
};

#[test]
fn image_update_replacement_checks_home_only_for_its_ids() {
    let expected = ("runtime", "sandbox");
    for (observed, ids_match) in [
        (("runtime", "sandbox"), true),
        (("other", "sandbox"), false),
        (("runtime", "other"), false),
    ] {
        let mut home_reads = 0;
        let accepted = image_update_replacement_ids_match(expected, observed)
            && {
                home_reads += 1;
                image_update_replacement_receipt_matches(
                    ("home", "home"), Some("old"), "new", (7, 7),
                )
            };
        assert_eq!(accepted, ids_match);
        assert_eq!(home_reads, usize::from(ids_match));
    }
    for (home, prior, boot, generation, expected) in [
        (("home", "home"), Some("old"), "new", (7, 7), true),
        (("home", "other"), Some("old"), "new", (7, 7), false),
        (("home", "home"), Some("old"), "old", (7, 7), false),
        (("home", "home"), Some("old"), "new", (7, 8), false),
        (("home", "home"), None, "", (7, 7), true),
    ] {
        assert_eq!(
            image_update_replacement_receipt_matches(home, prior, boot, generation),
            expected
        );
    }
}

#[test]
fn takeover_receiver_uses_exact_parent_and_retained_identity() {
    assert!(active_receiver_parent(SandboxStatus::Active));
    assert!(!active_receiver_parent(SandboxStatus::Paused));
    assert!(!active_receiver_parent(SandboxStatus::Provisioning));

    let pinned = ReceiverQuiescence::RetainedRuntime(ReceiverIdentity {
        runtime: "fixture-runtime",
        boot: "",
        home: "",
    });
    let retained = retained_sandbox_receiver(ReceiverResource::Sandbox, pinned).unwrap();
    assert_eq!(
        (retained.runtime, retained.boot, retained.home),
        ("fixture-runtime", "", "")
    );
    for other in [
        ReceiverResource::Agent("fixture-agent"),
        ReceiverResource::Workspace("fixture-workspace"),
    ] {
        assert!(retained_sandbox_receiver(other, pinned).is_none());
    }
    let allocation = ReceiverQuiescence::Allocation {
        id: "fixture-allocation",
        claim: None,
        controller: None,
    };
    assert!(retained_sandbox_receiver(ReceiverResource::Sandbox, allocation).is_none());
    let empty = ReceiverQuiescence::RetainedRuntime(ReceiverIdentity {
        runtime: "",
        boot: "fixture-boot",
        home: "fixture-home",
    });
    assert!(retained_sandbox_receiver(ReceiverResource::Sandbox, empty).is_none());
}

#[test]
fn cold_native_handle_preserves_exact_formatted_bytes() {
    for (name, uid) in [
        ("fixture", "uid"),
        ("", ""),
        ("fixture:with:colons", ""),
        ("", "fixture:uid"),
        ("café", "水"),
    ] {
        let exact = format!("agent-sandbox:{name}:{uid}");
        assert!(cold_native_handle_matches(
            exact.as_bytes(),
            name.as_bytes(),
            uid.as_bytes()
        ));
        let with_suffix = format!("{exact}:foreign");
        assert!(!cold_native_handle_matches(
            with_suffix.as_bytes(),
            name.as_bytes(),
            uid.as_bytes()
        ));
    }
    assert!(!cold_native_handle_matches(
        b"agent-sandbox:fixture:other",
        b"fixture",
        b"uid"
    ));
    assert!(!cold_native_handle_matches(
        b"agent-sandbox:fixture;uid",
        b"fixture",
        b"uid"
    ));
    assert!(!cold_native_handle_matches(b"agent-sandbox:", b"", b""));
}

#[test]
fn cold_rollback_evidence_advances_only_on_absent_reads() {
    use ColdRollbackEvidence::{Absent, Confirmed, Failed, Read};
    use ColdRollbackRead::{AllocationJournal, DetachedClaim, RetainedClaimGuard};

    assert_eq!(
        cold_rollback_step::<u16>(AllocationJournal, Ok(false)),
        Read(DetachedClaim)
    );
    assert_eq!(
        cold_rollback_step::<u16>(DetachedClaim, Ok(false)),
        Read(RetainedClaimGuard)
    );
    assert_eq!(
        cold_rollback_step::<u16>(RetainedClaimGuard, Ok(false)),
        Absent
    );
    for source in [AllocationJournal, DetachedClaim, RetainedClaimGuard] {
        assert_eq!(cold_rollback_step::<u16>(source, Ok(true)), Confirmed);
        assert_eq!(cold_rollback_step(source, Err(41u16)), Failed(41));
    }
}

#[test]
fn receiver_server_clock_saturates_elapsed_before_adding_to_the_sample() {
    assert_eq!(advance_receiver_server_time(-5, 2), -3);
    assert_eq!(advance_receiver_server_time(i64::MAX - 1, 5), i64::MAX);
    assert_eq!(advance_receiver_server_time(i64::MIN, u128::MAX), -1);
    assert_eq!(advance_receiver_server_time(i64::MIN, 0), i64::MIN);
    assert_eq!(
        advance_receiver_server_time(-1, i64::MAX as u128),
        i64::MAX - 1
    );
}

#[test]
fn worker_status_matches_persisted_sandbox_transitions() {
    use MajorOpKind::*;
    use SandboxStatus::*;

    for (kind, expected) in [
        (ClaimPreparedSandbox, Some(Provisioning)),
        (ProvisionSandbox, Some(Provisioning)),
        (PauseSandbox, Some(Pausing)),
        (ReviveSandbox, Some(Reviving)),
        (UpdateSandboxImage, Some(Rotating)),
        (RetireSandbox, Some(Retiring)),
        (CreateWorkspace, None),
        (RemoveWorkspace, None),
        (StartAgent, None),
        (Turn, None),
        (StopAgent, None),
        (RestartAgent, None),
        (DeleteAgent, None),
    ] {
        assert_eq!(sandbox_worker_status(kind), expected);
    }
}

#[test]
fn agent_worker_checks_every_operation_and_status() {
    use AgentStatus::*;
    use AgentWorkerRoute::*;
    use MajorOpKind::*;

    for (kind, expected) in [
        (StartAgent, Some((Starting, Startup))),
        (StopAgent, Some((Stopping, Stop))),
        (RestartAgent, Some((Restarting, Control))),
        (DeleteAgent, Some((Deleting, Control))),
        (Turn, None),
        (CreateWorkspace, None),
        (RemoveWorkspace, None),
        (ClaimPreparedSandbox, None),
        (ProvisionSandbox, None),
        (PauseSandbox, None),
        (ReviveSandbox, None),
        (UpdateSandboxImage, None),
        (RetireSandbox, None),
    ] {
        for status in [
            Starting, Ready, Working, WaitingApproval, Paused, Stopping, Stopped, Restarting,
            Deleting, Failed, Deleted,
        ] {
            let expected = expected.filter(|(required, _)| *required == status);
            assert_eq!(
                agent_worker_route(kind, status),
                expected.map(|(_, route)| route)
            );
            assert_eq!(agent_worker_status_matches(kind, status), expected.is_some());
        }
    }
}

#[test]
fn agent_stop_requires_ready_or_removing_workspace() {
    for (status, allowed) in [
        (None, false),
        (Some(WorkspaceStatus::Preparing), false),
        (Some(WorkspaceStatus::Ready), true),
        (Some(WorkspaceStatus::Removing), true),
        (Some(WorkspaceStatus::Failed), false),
        (Some(WorkspaceStatus::Removed), false),
    ] {
        assert_eq!(agent_stop_workspace(status), allowed);
    }
}

#[test]
fn workspace_wait_retry_keeps_equal_and_unreadable_revisions() {
    use cma_operation_runner::receiver::workspace_wait_retry_is_superseded;

    for (observed, retained, superseded) in [
        (None, u64::MAX, true),
        (Some(0), 0, false),
        (Some(7), 8, false),
        (Some(8), 8, false),
        (Some(9), 8, true),
        (Some(u64::MAX), u64::MAX - 1, true),
        (Some(u64::MAX), u64::MAX, false),
    ] {
        assert_eq!(
            workspace_wait_retry_is_superseded(Ok::<_, &str>(observed), retained),
            Ok(superseded),
        );
    }
    let unavailable = Err("the Agent read timed out");
    assert_eq!(
        workspace_wait_retry_is_superseded(unavailable, 8),
        Err("the Agent read timed out"),
    );
}

#[test]
fn skill_claim_requires_the_exact_agent_parent_origin_and_lease() {
    use cma_operation_runner::ownership::AcquisitionPlacement;
    use cma_operation_runner::receiver::skill_claim_lineage_matches;
    use cma_types::{AgentId, SandboxId};

    let agent = AgentId("agent".into());
    let sandbox = SandboxId("sandbox".into());
    let other_agent = AgentId("other-agent".into());
    let other_sandbox = SandboxId("other-sandbox".into());
    let requested = AcquisitionPlacement {
        agent: &agent,
        sandbox: &sandbox,
    };
    let numbered_lease = 23u64;
    let pending_origin = 7u64;
    let origin = Some(&pending_origin);
    let work_lease = Some(("member", 1));
    let ready = AgentStatus::Ready;

    for fence in [1, u64::MAX] {
        assert!(skill_claim_lineage_matches(
            requested,
            requested,
            ready,
            None::<&u64>,
            origin,
            Some(("member", fence)),
            "member",
        ));
    }

    let wrong_agent = AcquisitionPlacement {
        agent: &other_agent,
        ..requested
    };
    let wrong_sandbox = AcquisitionPlacement {
        sandbox: &other_sandbox,
        ..requested
    };
    for (label, observed, status, numbered, pending, lease) in [
        ("foreign Agent", wrong_agent, ready, None, origin, work_lease),
        (
            "foreign Sandbox",
            wrong_sandbox,
            ready,
            None,
            origin,
            work_lease,
        ),
        (
            "starting Agent",
            requested,
            AgentStatus::Starting,
            None,
            origin,
            work_lease,
        ),
        (
            "numbered lease",
            requested,
            ready,
            Some(&numbered_lease),
            origin,
            work_lease,
        ),
        ("missing origin", requested, ready, None, None, work_lease),
        ("missing work lease", requested, ready, None, origin, None),
        ("foreign holder", requested, ready, None, origin, Some(("other-member", 1))),
        ("zero fence", requested, ready, None, origin, Some(("member", 0))),
    ] {
        assert!(
            !skill_claim_lineage_matches(
                requested, observed, status, numbered, pending, lease, "member",
            ),
            "{label}",
        );
    }
}

#[test]
fn startup_generation_advances_or_refuses_overflow() {
    assert_eq!(startup_conversation_generation(None), Some(1));
    assert_eq!(startup_conversation_generation(Some(0)), Some(1));
    assert_eq!(startup_conversation_generation(Some(7)), Some(8));
    assert_eq!(
        startup_conversation_generation(Some(u64::MAX - 1)),
        Some(u64::MAX)
    );
    assert_eq!(startup_conversation_generation(Some(u64::MAX)), None);
}

#[test]
fn open_conversation_ids_preserve_the_wire_text_limits() {
    assert!(valid_open_conversation_id("a"));
    assert!(valid_open_conversation_id("a\u{a0}b"));
    assert!(valid_open_conversation_id(&"é".repeat(256)));
    assert!(!valid_open_conversation_id(&format!("{}x", "é".repeat(256))));
    for malformed in [
        "",
        "\u{2003}a",
        "a\u{a0}",
        "a\u{1f}b",
        "a\u{7f}b",
        "a\u{80}b",
    ] {
        assert!(!valid_open_conversation_id(malformed), "{malformed:?}");
    }
}

#[test]
fn startup_receiver_needs_the_ready_agent_and_recorded_epoch() {
    let owner = OwnerIdentity {
        agent_id: "agent",
        instance_id: "member",
        epoch: 7,
        protocol: 1,
    };
    assert!(startup_receiver_owner_matches(owner, "agent", Some(7)));
    assert!(!startup_receiver_owner_matches(owner, "agent", None));
    assert!(!startup_receiver_owner_matches(owner, "agent", Some(6)));
    assert!(!startup_receiver_owner_matches(owner, "agent", Some(8)));
    assert!(!startup_receiver_owner_matches(owner, "other", Some(7)));
    assert!(startup_receiver_owner_matches(
        OwnerIdentity { epoch: 0, ..owner },
        "agent",
        Some(0),
    ));
}

#[test]
fn startup_reconnect_requires_the_verified_open_conversation() {
    let expected = "conversation-é";
    assert!(startup_reconnect_conversation_matches(
        expected,
        Some(expected),
    ));
    for received in [None, Some(""), Some("conversation-e\u{301}"), Some("other")] {
        assert!(!startup_reconnect_conversation_matches(expected, received));
    }
}

#[test]
fn startup_inspection_confirms_only_a_new_executing_fence() {
    let admitted = ActiveOpLease::successor(
        None,
        "op".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        100,
    )
    .unwrap();
    assert!(!startup_inspection_needs_confirmation(admitted.observe()));
    let mut successor = admitted.take_over("successor".into(), 200).unwrap();
    assert!(startup_inspection_needs_confirmation(successor.observe()));
    let mut older = successor.observe();
    older.fence = older.origin - 1;
    assert!(!startup_inspection_needs_confirmation(older));
    successor.phase = OpExecPhase::FencingRollback;
    assert!(!startup_inspection_needs_confirmation(successor.observe()));
}

#[test]
fn startup_inspection_records_failures_and_confirms_successful_takeovers() {
    use cma_operation_runner::receiver::{startup_inspection_completion, StartupInspectionCompletion};

    let mut original = ActiveOpLease::successor(
        None,
        "op".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        100,
    )
    .unwrap();
    let success = Ok::<u8, u8>(3);
    let refusal = Err::<u8, u8>(4);
    for (phase, record_startup, confirm_successor) in [
        (OpExecPhase::Executing, true, true),
        (OpExecPhase::FencingRollback, false, false),
    ] {
        original.phase = phase;
        let successor = original.take_over("successor".into(), 200).unwrap();
        for reply in [&success, &refusal] {
            assert_eq!(
                startup_inspection_completion(original.observe(), reply),
                StartupInspectionCompletion {
                    record_startup,
                    confirm_handoff: false,
                },
            );
            let mut older = successor.observe();
            older.fence = older.origin - 1;
            assert_eq!(
                startup_inspection_completion(older, reply),
                StartupInspectionCompletion {
                    record_startup,
                    confirm_handoff: false,
                },
            );
        }
        assert_eq!(
            startup_inspection_completion(successor.observe(), &success),
            StartupInspectionCompletion {
                record_startup,
                confirm_handoff: confirm_successor,
            },
        );
        assert_eq!(
            startup_inspection_completion(successor.observe(), &refusal),
            StartupInspectionCompletion {
                record_startup,
                confirm_handoff: false,
            },
        );
    }
}

#[test]
fn startup_successor_fence_comes_from_the_retained_lease() {
    let mut original = ActiveOpLease::successor(
        None,
        "op".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        100,
    )
    .unwrap();
    assert!(!startup_lease_is_successor(&original.observe()));
    original.phase = OpExecPhase::FencingRollback;
    assert!(!startup_lease_is_successor(&original.observe()));
    let successor = original.take_over("successor".into(), 200).unwrap();
    assert!(startup_lease_is_successor(&successor.observe()));
}

#[test]
fn direct_open_confirms_only_a_successful_successor() {
    let mut original = ActiveOpLease::successor(
        None,
        "op".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        100,
    )
    .unwrap();
    let success = Ok::<u8, u8>(3);
    let failed = Err::<u8, u8>(4);
    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        original.phase = phase;
        let successor = original.take_over("successor".into(), 200).unwrap();
        assert!(!startup_direct_confirmation(&original.observe(), &success));
        assert!(!startup_direct_confirmation(&original.observe(), &failed));
        assert!(startup_direct_confirmation(&successor.observe(), &success));
        assert!(!startup_direct_confirmation(&successor.observe(), &failed));
    }
}

#[test]
fn startup_provenance_keeps_original_parent_and_runtime() {
    let admitted = ActiveOpLease::successor(
        None,
        "op".into(),
        MajorOpKind::StartAgent,
        "first".into(),
        100,
    )
    .unwrap();
    let lease = admitted.take_over("successor".into(), 200).unwrap();
    let claim = ReceiverClaim {
        sandbox: "sandbox",
        resource: ReceiverResource::Agent("agent"),
        target: ReceiverQuiescence::AgentSlot {
            runtime: "runtime",
            boot: "boot",
            slot: "agent",
            fence: 2,
        },
        lease: &lease,
        epoch: 7,
        generation: 8,
        attempt: 1,
    };
    let origin = StartupProvenance {
        sandbox: "sandbox",
        generation: 8,
        boot: "boot",
        home: "home",
        workspace: Some("workspace"),
        origin: 1,
    };
    assert!(startup_provenance_matches(
        claim,
        "workspace",
        "home",
        origin,
        1
    ));
    assert!(startup_provenance_matches(
        claim,
        "workspace",
        "home",
        origin,
        2
    ));
    assert!(!startup_provenance_matches(
        claim,
        "workspace",
        "home",
        origin,
        0
    ));
    for changed in [
        StartupProvenance {
            sandbox: "other",
            ..origin
        },
        StartupProvenance {
            generation: 7,
            ..origin
        },
        StartupProvenance {
            boot: "other",
            ..origin
        },
        StartupProvenance {
            home: "other",
            ..origin
        },
        StartupProvenance {
            workspace: Some("other"),
            ..origin
        },
        StartupProvenance {
            workspace: None,
            ..origin
        },
        StartupProvenance {
            origin: 0,
            ..origin
        },
        StartupProvenance {
            origin: 2,
            ..origin
        },
    ] {
        assert!(!startup_provenance_matches(
            claim,
            "workspace",
            "home",
            changed,
            2
        ));
    }
    let missing_home = StartupProvenance { home: "", ..origin };
    assert!(!startup_provenance_matches(
        claim,
        "workspace",
        "",
        missing_home,
        2
    ));
    let other_target = ReceiverClaim {
        target: ReceiverQuiescence::Allocation {
            id: "runtime",
            claim: None,
            controller: None,
        },
        ..claim
    };
    assert!(!startup_provenance_matches(
        other_target,
        "workspace",
        "home",
        origin,
        2
    ));
}

#[test]
fn startup_purge_requires_a_strictly_newer_fence() {
    assert!(!startup_purge_fence_is_newer(8, 7));
    assert!(!startup_purge_fence_is_newer(8, 8));
    assert!(startup_purge_fence_is_newer(8, 9));
    assert!(startup_purge_fence_is_newer(u64::MAX - 1, u64::MAX));
    assert!(!startup_purge_fence_is_newer(u64::MAX, u64::MAX));
}

#[test]
fn startup_retained_checkout_needs_exact_key_detail_and_pin() {
    let key = "original-open";
    let pin = "digest".to_owned();
    assert_eq!(
        startup_retained_checkout_pin(key, (key, "partial checkout"), Some(pin.clone())),
        Some(pin.clone()),
    );
    assert_eq!(
        startup_retained_checkout_pin(key, (key, " "), Some(pin.clone())),
        Some(pin.clone()),
    );
    assert_eq!(
        startup_retained_checkout_pin::<String>(key, (key, "detail"), None),
        None
    );
    assert_eq!(
        startup_retained_checkout_pin(key, (key, ""), Some(pin.clone())),
        None
    );
    assert_eq!(
        startup_retained_checkout_pin(key, ("successor-open", "detail"), Some(pin)),
        None
    );
}

#[test]
fn agent_candidate_claim_rejects_any_changed_binding() {
    let lease = ActiveOpLease::successor(
        None,
        "op".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        1,
    )
    .unwrap();
    let claim = ReceiverClaim {
        sandbox: "sandbox",
        resource: ReceiverResource::Agent("agent"),
        target: ReceiverQuiescence::AgentSlot {
            runtime: "runtime",
            boot: "boot",
            slot: "agent",
            fence: 9,
        },
        lease: &lease,
        epoch: 7,
        generation: 1,
        attempt: 1,
    };
    assert!(agent_candidate_claim_matches(
        claim, "agent", "sandbox", "member", 7, "owner", "worktree"
    ));
    for (agent, sandbox, member, epoch, owner, worktree) in [
        ("other", "sandbox", "member", 7, "owner", "worktree"),
        ("agent", "other", "member", 7, "owner", "worktree"),
        ("agent", "sandbox", "other", 7, "owner", "worktree"),
        ("agent", "sandbox", "member", 6, "owner", "worktree"),
        ("agent", "sandbox", "member", 8, "owner", "worktree"),
        ("agent", "sandbox", "member", 7, "", "worktree"),
        ("agent", "sandbox", "member", 7, "owner", ""),
    ] {
        assert!(!agent_candidate_claim_matches(claim, agent, sandbox, member, epoch, owner, worktree));
    }
    for changed in [
        ReceiverClaim {
            resource: ReceiverResource::Workspace("agent"),
            ..claim
        },
        ReceiverClaim {
            target: ReceiverQuiescence::AgentSlot {
                runtime: "runtime",
                boot: "boot",
                slot: "other",
                fence: 9,
            },
            ..claim
        },
    ] {
        assert!(!agent_candidate_claim_matches(
            changed, "agent", "sandbox", "member", 7, "owner", "worktree"
        ));
    }
}

#[test]
fn displaced_claim_keeps_only_the_live_assignment_or_releases_before_waking() {
    use DisplacedClaimAction::{Ignore, ReleaseThenWake, Wake};

    let scope = || WorkScope {
        member_instance_id: "lease-member",
        protocol: 0,
        buckets: &[7, 9],
        placement_revision: 20,
    };
    assert_eq!(
        displaced_claim_action(Some(&scope()), "lease-member", 7, MajorOpKind::Turn),
        Wake,
    );
    for (placement, member, shard) in [
        (Some(scope()), "different-member", 7),
        (Some(scope()), "lease-member", 8),
        (None, "lease-member", 7),
    ] {
        assert_eq!(
            displaced_claim_action(
                placement.as_ref(),
                member,
                shard,
                MajorOpKind::ReviveSandbox
            ),
            ReleaseThenWake(SandboxStatus::Reviving),
        );
    }
    assert_eq!(
        displaced_claim_action(None, "lease-member", 7, MajorOpKind::Turn),
        Ignore,
    );
}

#[test]
fn provider_window_only_reads_the_clock_for_a_fresh_runtime_transition() {
    for (kind, replayed, read) in [
        (MajorOpKind::ReviveSandbox, false, true),
        (MajorOpKind::UpdateSandboxImage, false, true),
        (MajorOpKind::ReviveSandbox, true, false),
        (MajorOpKind::PauseSandbox, false, false),
    ] {
        assert_eq!(provider_startup_window_required(kind, replayed), read);
    }
}

#[test]
fn provider_window_keeps_the_signed_clock_boundaries() {
    use OpExecPhase::{Executing, FencingRollback};
    assert_eq!(provider_startup_window_ms(Executing, 30, 20, 19), 1);
    assert_eq!(provider_startup_window_ms(Executing, 20, 30, 20), 0);
    assert_eq!(provider_startup_window_ms(Executing, 30, 20, 21), 0);
    assert_eq!(provider_startup_window_ms(FencingRollback, 30, 20, 21), 9);
    assert_eq!(
        provider_startup_window_ms(Executing, i64::MAX, i64::MAX, i64::MIN),
        i64::MAX as u64
    );
}

#[test]
fn provider_entry_keeps_the_first_qualified_source() {
    assert_eq!(
        provider_entry(Some((11, "proof")), true, Some(12), true),
        ProviderEntry::CheckStopped(11, "proof"),
    );
    assert_eq!(
        provider_entry::<_, ()>(None, true, Some(12), true),
        ProviderEntry::CheckUnpublished(12),
    );
    assert_eq!(
        provider_entry::<u64, ()>(None, true, None, true),
        ProviderEntry::Refuse
    );
    assert_eq!(
        provider_entry::<u64, ()>(None, false, None, true),
        ProviderEntry::ReadReplayPlacement,
    );
    assert_eq!(
        provider_entry::<u64, ()>(None, false, None, false),
        ProviderEntry::ChallengeReceiver,
    );
}

#[test]
fn renewal_placement_preserves_the_usable_deadline_at_the_threshold() {
    use ReceiverPlacementRenewal::{Keep, Missing, Refresh};

    assert_eq!(receiver_placement_renewal(None::<(u64, u128)>, 10), Missing);
    assert_eq!(receiver_placement_renewal(Some((21, 9)), 10), Refresh);
    assert_eq!(receiver_placement_renewal(Some((21, 10)), 10), Keep(21));
    assert_eq!(receiver_placement_renewal(Some((25, 11)), 10), Keep(25));
    assert_eq!(receiver_placement_renewal(Some((27, 0)), 0), Keep(27));
}

#[test]
fn receiver_send_requires_each_observation_in_order() {
    use ReceiverSendAction::{Dispatch, ReadLease, ReadPlacement, Refuse};

    for (observation, expected) in [
        (
            ReceiverSendObservation::Handle {
                pinned: "pin",
                requested: "other",
            },
            Refuse,
        ),
        (
            ReceiverSendObservation::Handle {
                pinned: "pin",
                requested: "pin",
            },
            ReadPlacement,
        ),
        (
            ReceiverSendObservation::Placement { assigned: false },
            Refuse,
        ),
        (
            ReceiverSendObservation::Placement { assigned: true },
            ReadLease,
        ),
        (ReceiverSendObservation::Lease { remaining: 0 }, Refuse),
        (ReceiverSendObservation::Lease { remaining: 1 }, Dispatch),
    ] {
        assert_eq!(receiver_send_action(observation), expected);
    }
}

#[test]
fn deadline_rollback_precedes_prepared_predecessor_issuance() {
    let lease = ActiveOpLease::successor(
        None,
        "prepared-create".into(),
        MajorOpKind::ClaimPreparedSandbox,
        "first".into(),
        1_000,
    )
    .unwrap();
    let mut taken = lease.take_over("successor".into(), 6_001).unwrap();
    assert_eq!(taken.deadline_at_ms, 31_000);
    assert_eq!(
        receiver_rollback_plan(&taken, None),
        ReceiverRollbackPlan::ReadClock
    );
    assert_eq!(
        receiver_rollback_plan(&taken, Some(31_000)),
        ReceiverRollbackPlan::FenceDeadline,
    );
    assert_eq!(
        receiver_rollback_plan(&taken, Some(30_999)),
        ReceiverRollbackPlan::CheckPredecessorIssuance,
    );
    assert_eq!(
        receiver_rollback_plan(&lease, Some(30_999)),
        ReceiverRollbackPlan::Continue,
    );
    taken.phase = OpExecPhase::FencingRollback;
    assert_eq!(
        receiver_rollback_plan(&taken, None),
        ReceiverRollbackPlan::Continue
    );
    assert_eq!(
        receiver_rollback_plan(&taken, Some(31_000)),
        ReceiverRollbackPlan::Continue,
    );
}

#[test]
fn receiver_grant_floor_and_refresh_threshold_are_distinct() {
    let window = ReceiverGrantWindow {
        phase: OpExecPhase::Executing,
        lease_until_ms: 12_000,
        deadline_at_ms: 11_001,
        server_now_ms: 10_000,
        placement_remaining_ms: 1_999,
    };
    let plan = |window, step| receiver_grant_plan(window, 1_000, step);
    assert_eq!(
        plan(
            window,
            ReceiverGrantStep::Prepare {
                refresh_below_ms: 2_000
            }
        ),
        ReceiverGrantPlan::CheckAgain {
            refreshes: [None, Some(ReceiverGrantRefresh::RefreshPlacement)],
        },
    );
    assert_eq!(
        plan(
            window,
            ReceiverGrantStep::Prepare {
                refresh_below_ms: 2_001
            }
        ),
        ReceiverGrantPlan::CheckAgain {
            refreshes: [
                Some(ReceiverGrantRefresh::RenewOperation),
                Some(ReceiverGrantRefresh::RefreshPlacement),
            ],
        },
    );
    assert_eq!(
        plan(window, ReceiverGrantStep::BeforeChallenge),
        ReceiverGrantPlan::Challenge
    );

    let short_hard = ReceiverGrantWindow {
        deadline_at_ms: 11_000,
        ..window
    };
    assert_eq!(
        plan(
            short_hard,
            ReceiverGrantStep::Prepare {
                refresh_below_ms: 2_000
            }
        ),
        ReceiverGrantPlan::Refuse,
    );
    for short in [
        short_hard,
        ReceiverGrantWindow {
            lease_until_ms: 11_000,
            ..window
        },
        ReceiverGrantWindow {
            placement_remaining_ms: 1_000,
            ..window
        },
    ] {
        assert_eq!(
            plan(short, ReceiverGrantStep::BeforeChallenge),
            ReceiverGrantPlan::Refuse
        );
    }

    let rollback = ReceiverGrantWindow {
        phase: OpExecPhase::FencingRollback,
        ..short_hard
    };
    assert_eq!(
        plan(rollback, ReceiverGrantStep::BeforeChallenge),
        ReceiverGrantPlan::Challenge
    );
}

#[test]
fn worker_acquisition_plans_exact_custody_at_expiry_and_placement_boundaries() {
    use WorkerLeaseAcquisition::{EpochExhausted, Keep, Reclaim, ReleaseDisplaced, Renew, Yield};

    let mut lease = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "member".into(),
        1_000,
    )
    .unwrap();
    lease.lease_until_ms = 11;
    for (requester, now, placed, epoch, expected) in [
        (
            "member",
            11,
            true,
            7,
            Reclaim {
                epoch: 7,
                source: WorkerReclaim::Expired,
            },
        ),
        (
            "other",
            11,
            true,
            7,
            Reclaim {
                epoch: 8,
                source: WorkerReclaim::Expired,
            },
        ),
        (
            "other",
            10,
            true,
            7,
            Reclaim {
                epoch: 8,
                source: WorkerReclaim::AfterTermination,
            },
        ),
        ("other", 11, true, u64::MAX, EpochExhausted),
        ("other", 10, false, u64::MAX, Yield),
        ("member", 10, false, 7, ReleaseDisplaced),
        ("member", 11, false, 7, Yield),
        ("member", 7, true, 7, Renew),
        ("member", 6, true, 7, Keep),
        ("member", i64::MIN, true, 7, Keep),
    ] {
        assert_eq!(
            worker_lease_acquisition(&lease, epoch, requester, now, placed, 5),
            expected
        );
    }
    lease.owner_member = "unclaimed".into();
    assert_eq!(
        worker_lease_acquisition(&lease, 7, "member", 10, true, 5),
        Reclaim {
            epoch: 8,
            source: WorkerReclaim::Unclaimed
        }
    );
}

#[test]
fn receiver_claim_requires_same_resource_and_complete_target() {
    assert!(provider_object_frame_matches(None, None));
    assert!(provider_object_frame_matches(
        Some(("uid", "1")),
        Some(("uid", "1"))
    ));
    assert!(!provider_object_frame_matches(
        Some(("uid", "1")),
        Some(("uid", "2"))
    ));
    assert!(!provider_object_frame_matches(
        Some(("uid", "1")),
        Some(("other", "1"))
    ));
    assert!(!provider_object_frame_matches(None, Some(("uid", "1"))));

    let lease = ActiveOpLease::successor(
        None,
        "op".into(),
        MajorOpKind::PauseSandbox,
        "owner".into(),
        1,
    )
    .unwrap();
    let retained = ReceiverClaim {
        sandbox: "sandbox",
        resource: ReceiverResource::Agent("agent"),
        target: ReceiverQuiescence::AgentSlot {
            runtime: "runtime",
            boot: "boot",
            slot: "slot",
            fence: 7,
        },
        lease: &lease,
        epoch: 1,
        generation: 2,
        attempt: 3,
    };
    assert!(receiver_claim_context_matches(
        retained,
        ReceiverClaim {
            epoch: 9,
            ..retained
        }
    ));
    for changed in [
        ReceiverClaim {
            resource: ReceiverResource::Workspace("agent"),
            ..retained
        },
        ReceiverClaim {
            resource: ReceiverResource::Agent("other"),
            ..retained
        },
        ReceiverClaim {
            target: ReceiverQuiescence::AgentSlot {
                runtime: "runtime",
                boot: "boot",
                slot: "slot",
                fence: 8,
            },
            ..retained
        },
        ReceiverClaim {
            target: ReceiverQuiescence::RetainedRuntime(ReceiverIdentity {
                runtime: "runtime",
                boot: "boot",
                home: "slot",
            }),
            ..retained
        },
    ] {
        assert!(!receiver_claim_context_matches(retained, changed));
    }
}

#[test]
fn worker_claim_keeps_exact_frame_and_applies_epoch_by_purpose() {
    use ReceiverClaimPurpose::{ConfirmReceiver, ProviderPlacement};

    let lease = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "member".into(),
        1_000,
    )
    .unwrap();
    let pinned = ReceiverClaim {
        sandbox: "sandbox",
        resource: ReceiverResource::Sandbox,
        target: ReceiverQuiescence::Allocation {
            id: "alloc",
            claim: Some(("claim", "1")),
            controller: None,
        },
        lease: &lease,
        epoch: 4,
        generation: 2,
        attempt: 1,
    };
    let matches = |requested, purpose| worker_claim_matches(pinned, requested, purpose);
    let mut expired_lease = lease.clone();
    expired_lease.lease_until_ms -= 1;
    let mut extended_lease = lease.clone();
    extended_lease.lease_until_ms += 1;
    for expiry_only in [&expired_lease, &extended_lease] {
        let request = ReceiverClaim {
            lease: expiry_only,
            ..pinned
        };
        assert!(matches(request, ProviderPlacement));
        assert!(matches(request, ConfirmReceiver));
    }
    let newer = ReceiverClaim { epoch: 5, ..pinned };
    assert!(!matches(newer, ProviderPlacement));
    assert!(matches(newer, ConfirmReceiver));

    let mut other_lease = lease.clone();
    other_lease.op_fence += 1;
    for request in [
        ReceiverClaim { epoch: 3, ..pinned },
        ReceiverClaim {
            sandbox: "other",
            ..pinned
        },
        ReceiverClaim {
            generation: 3,
            ..pinned
        },
        ReceiverClaim {
            attempt: 2,
            ..pinned
        },
        ReceiverClaim {
            lease: &other_lease,
            ..pinned
        },
    ] {
        assert!(!matches(request, ProviderPlacement));
        assert!(!matches(request, ConfirmReceiver));
    }
    let target_changed = ReceiverClaim {
        target: ReceiverQuiescence::Allocation {
            id: "alloc",
            claim: Some(("claim", "2")),
            controller: None,
        },
        ..pinned
    };
    let resource_changed = ReceiverClaim {
        resource: ReceiverResource::Agent("agent"),
        ..pinned
    };
    for changed in [target_changed, resource_changed] {
        assert!(!matches(changed, ProviderPlacement));
        assert!(!matches(changed, ConfirmReceiver));
    }
}

#[test]
fn revive_requires_exact_home_and_runtime_with_a_fresh_boot() {
    let replacement = || ReceiverIdentity {
        runtime: "runtime",
        boot: "new",
        home: "home",
    };
    let source = QuiescenceTarget::RetainedRuntime {
        runtime_id: "runtime".into(),
        boot_id: "old".into(),
        home_identity: "home".into(),
    };
    let allocation = QuiescenceTarget::Allocation {
        allocation_id: "allocation".into(), claim: None, controller: None,
    };
    let agent = QuiescenceTarget::AgentSlot {
        runtime_id: "runtime".into(), boot_id: "old".into(), slot: "agent".into(),
        authority_fence: 1,
    };
    let check = matches_revive_replacement;
    let revive = MajorOpKind::ReviveSandbox;
    let executing = OpExecPhase::Executing;
    assert!(check(revive, executing, 2, &source, replacement()));
    assert!(check(
        revive,
        executing,
        2,
        &allocation,
        replacement()
    ));
    assert!(!check(
        revive,
        executing,
        2,
        &agent,
        replacement()
    ));
    assert!(!check(revive, executing, 0, &source, replacement()));
    assert!(!check(
        revive,
        OpExecPhase::FencingRollback,
        2,
        &source,
        replacement()
    ));
    assert!(!check(
        MajorOpKind::ProvisionSandbox,
        executing,
        2,
        &source,
        replacement()
    ));
    for denied in [
        ReceiverIdentity {
            boot: "old",
            ..replacement()
        },
        ReceiverIdentity {
            runtime: "other",
            ..replacement()
        },
        ReceiverIdentity {
            home: "other",
            ..replacement()
        },
        ReceiverIdentity {
            home: "",
            ..replacement()
        },
    ] {
        assert!(!check(revive, executing, 2, &source, denied));
    }
}

#[test]
fn image_update_home_uses_the_admitted_generation_and_an_older_binding() {
    let update = MajorOpKind::UpdateSandboxImage;
    let rotating = SandboxStatus::Rotating;
    assert!(image_update_home_eligible(update, rotating, 2, 2, Some(1)));
    for invalid in [None, Some(0), Some(2), Some(3)] {
        assert!(!image_update_home_eligible(update, rotating, 2, 2, invalid));
    }
    assert!(!image_update_home_eligible(update, rotating, 2, 3, Some(1)));
    assert!(!image_update_home_eligible(
        update,
        SandboxStatus::Active,
        2,
        2,
        Some(1)
    ));
    assert!(!image_update_home_eligible(
        MajorOpKind::ReviveSandbox,
        rotating,
        2,
        2,
        Some(1)
    ));
}

#[test]
fn image_update_replacement_uses_the_exact_leg_without_wrapping() {
    assert_eq!(
        image_update_replacement_generation(OpExecPhase::Executing, 2),
        Some(2)
    );
    assert_eq!(
        image_update_replacement_generation(OpExecPhase::FencingRollback, 2),
        Some(3)
    );
    assert_eq!(
        image_update_replacement_generation(OpExecPhase::Executing, u64::MAX),
        Some(u64::MAX)
    );
    assert_eq!(
        image_update_replacement_generation(OpExecPhase::FencingRollback, u64::MAX - 1),
        Some(u64::MAX)
    );
    assert_eq!(
        image_update_replacement_generation(OpExecPhase::FencingRollback, u64::MAX),
        None
    );
}

#[test]
fn image_update_grant_keeps_original_custody_on_both_legs() {
    let matches = image_update_grant_generation_matches;
    for (phase, accepted) in [
        (OpExecPhase::Executing, [1, 2]),
        (OpExecPhase::FencingRollback, [1, 3]),
    ] {
        for observed in 0..=4 {
            assert_eq!(matches(phase, 2, observed), accepted.contains(&observed));
        }
    }
    assert!(matches(
        OpExecPhase::FencingRollback,
        u64::MAX,
        u64::MAX - 1
    ));
    assert!(!matches(OpExecPhase::FencingRollback, u64::MAX, u64::MAX));
}

#[test]
fn retry_preserves_the_original_failure_payload() {
    let unavailable = || OwnershipError::Unavailable("write uncertain".into());
    assert_eq!(
        require_retryable(
            HandoffFailure::ReceiverUnavailable("ack pending".into()),
            false
        ),
        Ok(OwnershipError::Unavailable("ack pending".into()))
    );
    assert_eq!(
        require_retryable(HandoffFailure::Ownership(unavailable()), false),
        Err(unavailable())
    );
    assert_eq!(
        require_retryable(HandoffFailure::Ownership(unavailable()), true),
        Ok(unavailable())
    );
    assert_eq!(
        require_retryable(HandoffFailure::Ownership(OwnershipError::Stale), true),
        Err(OwnershipError::Stale)
    );
}

#[test]
fn receiver_retry_pass_wraps_without_visiting_a_receiver_twice() {
    assert_eq!(RETRIES_PER_PASS, 4);
    assert_eq!(receiver_retry_batch(4, 0), None);
    assert_eq!(
        receiver_retry_batch(8, 3),
        Some(ReceiverRetryBatch { start: 2, count: 3 })
    );
    assert_eq!(
        receiver_retry_batch(4, 6),
        Some(ReceiverRetryBatch { start: 4, count: 4 })
    );
    assert_eq!(
        receiver_retry_batch(usize::MAX, usize::MAX),
        Some(ReceiverRetryBatch { start: 0, count: 4 })
    );
}

#[test]
fn receiver_retry_requires_unsettled_or_uncertain_custody() {
    assert_eq!(receiver_custody_retry(Ok(true)), Ok(false));
    assert_eq!(receiver_custody_retry(Ok(false)), Ok(true));
    assert_eq!(
        receiver_custody_retry(Err(OwnershipError::Unavailable(
            "lease read pending".into()
        ))),
        Ok(true)
    );
    assert_eq!(
        receiver_custody_retry(Err(OwnershipError::Stale)),
        Err(OwnershipError::Stale)
    );
    let invalid = OwnershipError::Invalid("invalid lease record".into());
    assert_eq!(receiver_custody_retry(Err(invalid.clone())), Err(invalid));
}

#[test]
fn retirement_timer_only_changes_under_current_authority() {
    assert_eq!(
        retirement_timer_action(false, false),
        RetirementTimerAction::Preserve
    );
    assert_eq!(
        retirement_timer_action(false, true),
        RetirementTimerAction::Preserve
    );
    assert_eq!(
        retirement_timer_action(true, false),
        RetirementTimerAction::Clear
    );
    assert_eq!(
        retirement_timer_action(true, true),
        RetirementTimerAction::Measure
    );
}

#[test]
fn retirement_grace_includes_the_exact_limit() {
    assert!(!retirement_grace_elapsed(0));
    assert!(!retirement_grace_elapsed(59));
    assert!(retirement_grace_elapsed(60));
    assert!(retirement_grace_elapsed(u64::MAX));
}

#[test]
fn displaced_lease_release_requires_the_exact_owner() {
    assert!(displaced_lease_owned_by("manager-a", "manager-a"));
    assert!(!displaced_lease_owned_by("manager-b", "manager-a"));
    assert!(!displaced_lease_owned_by("manager-a", "manager-a-previous"));
}

#[test]
fn cooperative_retirement_uses_current_authority_or_elapsed_absence() {
    let present = |current, work_blocked| {
        Some(PresentReceiver {
            current,
            work_blocked,
        })
    };
    for elapsed in [false, true] {
        assert_eq!(cooperative_retirement_eligible(elapsed, None), elapsed);
        assert!(cooperative_retirement_eligible(
            elapsed,
            present(true, false)
        ));
        assert!(!cooperative_retirement_eligible(
            elapsed,
            present(true, true)
        ));
        assert!(!cooperative_retirement_eligible(
            elapsed,
            present(false, false)
        ));
        assert!(!cooperative_retirement_eligible(
            elapsed,
            present(false, true)
        ));
    }
}

#[test]
fn drain_retries_only_an_unavailable_receiver() {
    assert_eq!(drain_revocation(Ok(())), DrainRevocation::Confirmed);
    assert_eq!(
        drain_revocation(Err(OwnershipError::Unavailable("awaiting ack".into()))),
        DrainRevocation::Retry
    );
    for refusal in [
        OwnershipError::Stale,
        OwnershipError::Invalid("receiver binding changed".into()),
        OwnershipError::IncompatibleProtocol,
    ] {
        assert_eq!(
            drain_revocation(Err(refusal.clone())),
            DrainRevocation::Refused(refusal)
        );
    }
}

#[test]
fn drain_failure_phase_requires_receivers_to_settle_first() {
    assert_eq!(drain_failure_phase(false), "receiver_revocation");
    assert_eq!(drain_failure_phase(true), "durable_release");
}

#[test]
fn drain_labels_and_first_outcome_are_exact() {
    for (cause, expected) in [
        (DrainCause::PreStop, "prestop"),
        (DrainCause::Shutdown, "shutdown"),
        (DrainCause::OwnershipFailure, "ownership_failure"),
        (DrainCause::HttpFailure, "http_failure"),
        (DrainCause::StartupStalled, "startup_stalled"),
    ] {
        assert_eq!(cause.label(), expected);
    }
    assert_eq!(
        drain_outcome_to_publish(&None, Err::<(), _>("first")),
        Some(Err("first"))
    );
    assert_eq!(drain_outcome_to_publish(&Some(Err("first")), Ok(())), None);
}

fn wire_owner() -> SandboxOwnerToken<'static> {
    SandboxOwnerToken {
        protocol: 1,
        member: "manager",
        epoch: 9,
        sandbox: "sandbox",
        generation: 2,
        boot: "boot",
        home: "home",
    }
}

#[test]
fn wire_owner_echo_checks_every_coordinate() {
    let owner = wire_owner();
    assert!(receiver_owner_echo_matches(owner, owner));
    for different in [
        SandboxOwnerToken {
            protocol: 2,
            ..owner
        },
        SandboxOwnerToken {
            member: "elsewhere",
            ..owner
        },
        SandboxOwnerToken { epoch: 8, ..owner },
        SandboxOwnerToken {
            sandbox: "other-sandbox",
            ..owner
        },
        SandboxOwnerToken {
            generation: 1,
            ..owner
        },
        SandboxOwnerToken {
            boot: "old-boot",
            ..owner
        },
        SandboxOwnerToken {
            home: "old-home",
            ..owner
        },
    ] {
        assert!(!receiver_owner_echo_matches(owner, different));
    }
}

#[test]
fn receiver_challenge_refuses_invalid_identity_before_deadline() {
    let owner = wire_owner();
    let challenge = || ReceiverChallenge {
        requested_owner: owner,
        echoed_owner: owner,
        nonce: "nonce",
        advertised_lease_ms: 1_000,
        required_lease_ms: 1_000,
        local_remaining_ns: Some(1),
        grant_headroom_ns: 1,
    };
    assert_eq!(
        receiver_challenge_admission(challenge()),
        ChallengeAdmission::Admit
    );
    assert_eq!(
        receiver_challenge_admission(ReceiverChallenge {
            grant_headroom_ns: 0,
            ..challenge()
        }),
        ChallengeAdmission::GrantTooShort
    );
    assert_eq!(
        receiver_challenge_admission(ReceiverChallenge {
            local_remaining_ns: None,
            ..challenge()
        }),
        ChallengeAdmission::Admit
    );
    for invalid in [
        ReceiverChallenge {
            nonce: "",
            grant_headroom_ns: 0,
            ..challenge()
        },
        ReceiverChallenge {
            echoed_owner: SandboxOwnerToken {
                boot: "old-boot",
                ..owner
            },
            ..challenge()
        },
        ReceiverChallenge {
            advertised_lease_ms: 999,
            ..challenge()
        },
        ReceiverChallenge {
            local_remaining_ns: Some(0),
            ..challenge()
        },
    ] {
        assert_eq!(
            receiver_challenge_admission(invalid),
            ChallengeAdmission::InvalidChallenge
        );
    }
}

fn takeover_test_allocation(claim: bool, controller: bool) -> QuiescenceTarget {
    let provider = || ProviderObjectVersion {
        uid: "object".into(),
        resource_version: "17".into(),
    };
    QuiescenceTarget::Allocation {
        allocation_id: "allocation".into(),
        claim: claim.then(provider),
        controller: controller.then(provider),
    }
}

fn takeover_test_retained() -> QuiescenceTarget {
    QuiescenceTarget::RetainedRuntime {
        runtime_id: "runtime".into(),
        boot_id: "boot".into(),
        home_identity: "home".into(),
    }
}

fn takeover_test_agent() -> QuiescenceTarget {
    QuiescenceTarget::AgentSlot {
        runtime_id: "runtime".into(),
        boot_id: "boot".into(),
        slot: "agent".into(),
        authority_fence: 1,
    }
}

#[test]
fn takeover_reads_follow_operation_before_retained_fallback() {
    use MajorOpKind::{
        ClaimPreparedSandbox, CreateWorkspace, ProvisionSandbox, ReviveSandbox, UpdateSandboxImage,
    };

    let cold = takeover_test_allocation(false, false);
    let claim = takeover_test_allocation(true, false);
    let controller = takeover_test_allocation(false, true);
    let both = takeover_test_allocation(true, true);
    let retained = takeover_test_retained();
    let slot = takeover_test_agent();
    for (operation, target, expected) in [
        (ReviveSandbox, &retained, TakeoverRead::Revive),
        (ReviveSandbox, &slot, TakeoverRead::Revive),
        (UpdateSandboxImage, &retained, TakeoverRead::Retained),
        (UpdateSandboxImage, &cold, TakeoverRead::ImageUpdate),
        (ProvisionSandbox, &cold, TakeoverRead::ColdCreate),
        (ClaimPreparedSandbox, &cold, TakeoverRead::AllocatedCreate),
        (ProvisionSandbox, &controller, TakeoverRead::AllocatedCreate),
        (ProvisionSandbox, &claim, TakeoverRead::AllocatedCreate),
        (ProvisionSandbox, &both, TakeoverRead::AllocatedCreate),
        (CreateWorkspace, &cold, TakeoverRead::NoReceiver),
        (ProvisionSandbox, &slot, TakeoverRead::NoReceiver),
    ] {
        assert_eq!(takeover_read(operation, target), expected);
    }
}

#[test]
fn confirmed_operation_grant_requires_every_receiver_coordinate() {
    use ReceiverIdentityEvidence::{Grant, Target};
    let pinned = ReceiverTargetIdentity {
        handle: "handle", sandbox: "sandbox", member: "member", epoch: 7,
        generation: 13, boot: "boot", home: "home",
    };
    let grant = |target, write_fence| Grant { target, write_fence };
    let matches = receiver_identity_evidence_matches;
    assert!(matches(Target(pinned), Target(pinned)));
    assert!(matches(grant(pinned, 11), grant(pinned, 11)));
    assert!(!matches(grant(pinned, 11), grant(pinned, 12)));
    assert!(!matches(grant(pinned, 11), Target(pinned)));
    assert!(!matches(Target(pinned), grant(pinned, 11)));
    let changes: &[fn(&mut ReceiverTargetIdentity<'_>)] = &[
        |candidate| candidate.handle = "another handle",
        |candidate| candidate.sandbox = "another sandbox",
        |candidate| candidate.member = "another member",
        |candidate| candidate.epoch = 8,
        |candidate| candidate.generation = 14,
        |candidate| candidate.boot = "another boot",
        |candidate| candidate.home = "another home",
    ];
    for change in changes {
        let mut candidate = pinned;
        change(&mut candidate);
        assert!(!matches(Target(pinned), Target(candidate)));
        assert!(!matches(grant(pinned, 11), grant(candidate, 11)));
    }
}

#[test]
fn operation_grants_route_the_exact_target_and_generation() {
    use MajorOpKind::{ClaimPreparedSandbox, ReviveSandbox, UpdateSandboxImage};
    use OperationGrantRoute::*;

    let retained = takeover_test_retained();
    let allocation = takeover_test_allocation(true, false);
    let slot = takeover_test_agent();

    for (kind, target, observed, expected) in [
        (ReviveSandbox, &retained, 2, CheckReviveReplacement),
        (ReviveSandbox, &retained, 3, Refuse),
        (UpdateSandboxImage, &retained, 3, CheckRetainedReceiver),
        (UpdateSandboxImage, &allocation, 3, CheckImageGeneration),
        (ClaimPreparedSandbox, &allocation, 2, Admit),
        (ClaimPreparedSandbox, &allocation, 3, Refuse),
        (ReviveSandbox, &slot, 2, Refuse),
    ] {
        assert_eq!(operation_grant_route(kind, target, 2, observed), expected);
    }
}

#[test]
fn receiver_expiry_uses_the_budget_only_while_executing() {
    use OpExecPhase::{Executing, FencingRollback};
    assert_eq!(
        receiver_operation_expiry(Executing, 120, 100, 99),
        Some(100)
    );
    assert_eq!(receiver_operation_expiry(Executing, 120, 100, 100), None);
    assert_eq!(
        receiver_operation_expiry(Executing, 120, 150, 119),
        Some(120)
    );
    assert_eq!(
        receiver_operation_expiry(FencingRollback, 120, 100, 100),
        Some(120)
    );
    assert_eq!(
        receiver_operation_expiry(FencingRollback, 120, 100, 120),
        None
    );
}

#[test]
fn undispatched_create_admits_only_unbound_provisioning() {
    use MajorOpKind::{ClaimPreparedSandbox, ProvisionSandbox};

    let present = || ProviderObjectVersion {
        uid: "uid".into(),
        resource_version: "9".into(),
    };
    for claim in [None, Some(present())] {
        for controller in [None, Some(present())] {
            let expected = claim.is_none() && controller.is_none();
            let allocation = QuiescenceTarget::Allocation {
                allocation_id: "sandbox".into(),
                claim: claim.clone(),
                controller,
            };
            assert_eq!(
                undispatched_create_scope(Some(ProvisionSandbox), &allocation),
                expected
            );
            assert!(!undispatched_create_scope(
                Some(ClaimPreparedSandbox),
                &allocation
            ));
            assert_eq!(undispatched_create_scope(None, &allocation), expected);
        }
    }
    let retained = QuiescenceTarget::RetainedRuntime {
        runtime_id: "runtime".into(),
        boot_id: "boot".into(),
        home_identity: "home".into(),
    };
    assert!(!undispatched_create_scope(
        Some(ProvisionSandbox),
        &retained
    ));
    assert!(!undispatched_create_scope(None, &retained));
}

#[test]
fn active_grant_readback_pins_both_numbers() {
    assert!(active_grant_numbers_match((3, 9), (3, 9)));
    assert!(!active_grant_numbers_match((3, 8), (3, 9)));
    assert!(!active_grant_numbers_match((4, 9), (3, 9)));
    assert!(!active_grant_numbers_match((9, 3), (3, 9)));
    assert!(active_grant_numbers_match((0, u64::MAX), (0, u64::MAX)));
}

#[test]
fn active_image_update_needs_the_exact_binding_and_nonempty_boot() {
    let original = RuntimeBinding {
        boot_id: Some("legacy boot".into()),
        runtime_id: "runtime".into(),
        runtime_version: "image".into(),
        provision_generation: Some(3),
        bound_at: "prior binding".into(),
    };
    assert!(active_image_update_source_matches(&original, &original));
    for boot_id in [None, Some(String::new())] {
        let missing = RuntimeBinding { boot_id, ..original.clone() };
        assert!(!active_image_update_source_matches(&missing, &missing));
    }
    for changed in [
        RuntimeBinding { bound_at: "later binding".into(), ..original.clone() },
        RuntimeBinding { runtime_version: "another image".into(), ..original.clone() },
    ] {
        assert!(!active_image_update_source_matches(&changed, &original));
    }
}

#[test]
fn takeover_scope_requires_the_numbered_sandbox_and_exact_member() {
    assert!(takeover_operation_scope(&OperationResource::Sandbox, 1, "m", "m"));
    assert!(takeover_operation_scope(&OperationResource::Sandbox, u64::MAX, "m", "m"));
    assert!(!takeover_operation_scope(&OperationResource::Sandbox, 0, "m", "m"));
    assert!(!takeover_operation_scope(&OperationResource::Sandbox, 1, "m", "other"));
    let agent = OperationResource::Agent("agent".into());
    let workspace = OperationResource::Workspace("workspace".into());
    assert!(!takeover_operation_scope(&agent, 1, "m", "m"));
    assert!(!takeover_operation_scope(&workspace, 1, "m", "m"));
}

#[test]
fn receiver_grant_interval_preserves_the_signed_bound() {
    assert_eq!(
        receiver_remaining_ms(i64::MAX, 0),
        Some(9_223_372_036_854_775_807)
    );
    assert_eq!(receiver_remaining_ms(i64::MAX, -1), None);
    assert_eq!(receiver_remaining_ms(i64::MIN, i64::MAX), None);
    assert_eq!(receiver_remaining_ms(4, 5), None);
    assert_eq!(receiver_remaining_ms(-2, -2), Some(0));
    assert_eq!(receiver_remaining_ms(-1, -2), Some(1));
}

#[test]
fn grant_identity_requires_exact_operation_or_live_active_observation() {
    let valid = || ReceiverGrantObservation {
        sandbox: "sandbox",
        member: "member",
        epoch: 4,
        fence: 10,
        generation: 1,
        boot: "boot",
        home: "home",
    };
    let pinned = || ReceiverGrantCustody::Operation {
        member: "member",
        epoch: 4,
        fence: 10,
    };
    assert!(receiver_grant_matches(
        "sandbox",
        "member",
        pinned(),
        valid()
    ));
    for changed in [
        ReceiverGrantObservation {
            fence: 9,
            ..valid()
        },
        ReceiverGrantObservation {
            epoch: 5,
            ..valid()
        },
        ReceiverGrantObservation {
            member: "other",
            ..valid()
        },
        ReceiverGrantObservation {
            generation: 0,
            ..valid()
        },
        ReceiverGrantObservation {
            home: "",
            ..valid()
        },
        ReceiverGrantObservation {
            boot: "",
            ..valid()
        },
    ] {
        assert!(!receiver_grant_matches(
            "sandbox",
            "member",
            pinned(),
            changed
        ));
    }
    assert!(!receiver_grant_matches(
        "other",
        "member",
        pinned(),
        valid()
    ));

    let active = || ReceiverGrantCustody::Active { observed_epoch: 4 };
    assert!(receiver_grant_matches(
        "sandbox",
        "member",
        active(),
        valid()
    ));
    assert!(!receiver_grant_matches(
        "sandbox",
        "other",
        active(),
        valid()
    ));
    assert!(receiver_grant_matches(
        "sandbox",
        "member",
        active(),
        ReceiverGrantObservation {
            epoch: 5,
            ..valid()
        }
    ));
    assert!(!receiver_grant_matches(
        "sandbox",
        "member",
        active(),
        ReceiverGrantObservation {
            epoch: 3,
            ..valid()
        }
    ));
    assert!(!receiver_grant_matches(
        "sandbox",
        "member",
        active(),
        ReceiverGrantObservation {
            fence: 0,
            ..valid()
        }
    ));
}

#[test]
fn provisioning_receiver_requires_an_executing_create() {
    use MajorOpKind::{ClaimPreparedSandbox, CreateWorkspace, ProvisionSandbox};
    use OpExecPhase::{Executing, FencingRollback};
    assert!(provisioning_create(ProvisionSandbox, Executing));
    assert!(provisioning_create(ClaimPreparedSandbox, Executing));
    assert!(!provisioning_create(ProvisionSandbox, FencingRollback));
    assert!(!provisioning_create(CreateWorkspace, Executing));
}

#[test]
fn provisioning_receiver_requires_the_pinned_readback() {
    let pin = ActiveOpLease::successor(
        None,
        "prepared-create".into(),
        MajorOpKind::ClaimPreparedSandbox,
        "member-a".into(),
        1_000,
    )
    .unwrap();
    let renewed = pin.renew(2_000).unwrap();
    assert!(provisioning_readback("sandbox", &pin, "sandbox", &renewed));
    assert!(!provisioning_readback("sandbox", &pin, "other", &renewed));
    let mut foreign = renewed;
    foreign.op_kind = MajorOpKind::ProvisionSandbox;
    assert!(!provisioning_readback("sandbox", &pin, "sandbox", &foreign));
    foreign.op_kind = pin.op_kind;
    foreign.op_fence += 1;
    assert!(!provisioning_readback("sandbox", &pin, "sandbox", &foreign));
    foreign.op_fence = pin.op_fence;
    foreign.phase = OpExecPhase::FencingRollback;
    assert!(!provisioning_readback("sandbox", &pin, "sandbox", &foreign));
}

#[test]
fn startup_open_reply_requires_the_bound_slot_and_all_resources() {
    let expected = StartupOpenResources {
        agent_slot: "agent",
        worktree_path: "tree",
        branch: "branch",
        base_commit: "base",
        home: "home",
    };
    let accepts =
        |slot: &str, key: &str, resources: &StartupOpenResources<'_>, conversation: &str| {
            startup_open_reply_matches("open", slot, &expected, key, resources, conversation)
        };
    assert!(accepts("agent", "open", &expected, "conversation"));
    assert!(!accepts("other", "open", &expected, "conversation"));
    assert!(!accepts("agent", "other", &expected, "conversation"));
    assert!(!accepts("agent", "open", &expected, "a\u{80}b"));

    let wrong_slot = StartupOpenResources {
        agent_slot: "other",
        ..expected
    };
    assert!(!accepts("other", "open", &wrong_slot, "conversation"));
    for observed in [
        StartupOpenResources {
            worktree_path: "other-tree",
            ..expected
        },
        StartupOpenResources {
            branch: "other-branch",
            ..expected
        },
        StartupOpenResources {
            base_commit: "other-base",
            ..expected
        },
        StartupOpenResources {
            home: "other-home",
            ..expected
        },
    ] {
        assert!(!accepts("agent", "open", &observed, "conversation"));
    }
}

#[test]
fn startup_open_request_requires_every_pinned_coordinate() {
    let original = || StartupOpenIdentity {
        key: "open",
        agent_slot: "agent",
        workspace: "workspace",
        worktree: "tree",
        base_commit: "base",
    };
    assert!(startup_open_request_matches(original(), original()));
    for foreign in [
        StartupOpenIdentity {
            key: "other-open",
            ..original()
        },
        StartupOpenIdentity {
            agent_slot: "other-agent",
            ..original()
        },
        StartupOpenIdentity {
            workspace: "other-workspace",
            ..original()
        },
        StartupOpenIdentity {
            worktree: "other-tree",
            ..original()
        },
        StartupOpenIdentity {
            base_commit: "other-base",
            ..original()
        },
    ] {
        assert!(!startup_open_request_matches(original(), foreign));
    }
}

#[test]
fn startup_target_keeps_the_recorded_generation_and_boot() {
    assert_eq!(
        startup_runtime_target(Some(1), Some("boot")),
        Some((1, "boot"))
    );
    assert_eq!(
        startup_runtime_target(Some(u64::MAX), Some(" ")),
        Some((u64::MAX, " "))
    );
    assert_eq!(startup_runtime_target(None, Some("boot")), None);
    assert_eq!(startup_runtime_target(Some(0), Some("boot")), None);
    assert_eq!(startup_runtime_target(Some(1), None), None);
    assert_eq!(startup_runtime_target(Some(1), Some("")), None);
}

#[test]
fn runtime_binding_keeps_the_exact_generation_and_nonempty_boot() {
    assert_eq!(
        receiver_runtime_binding(Some(8), Some("boot"), "handle"),
        Some((8, "boot"))
    );
    assert_eq!(
        receiver_runtime_binding(Some(1), Some(" "), " "),
        Some((1, " "))
    );
    assert_eq!(receiver_runtime_binding(None, Some("boot"), "handle"), None);
    assert_eq!(
        receiver_runtime_binding(Some(0), Some("boot"), "handle"),
        None
    );
    assert_eq!(receiver_runtime_binding(Some(8), None, "handle"), None);
    assert_eq!(receiver_runtime_binding(Some(8), Some(""), "handle"), None);
    assert_eq!(receiver_runtime_binding(Some(8), Some("boot"), ""), None);
}

#[test]
fn cold_receiver_parent_rejects_a_changed_lease_or_parent() {
    let lease = ActiveOpLease::successor(
        None,
        "cold-create".into(),
        MajorOpKind::ProvisionSandbox,
        "member".into(),
        1_000,
    )
    .unwrap();
    let newer = lease.renew(2_000).unwrap();
    let check = |status, stored, parent| {
        cold_receiver_parent_matches(status, stored, &lease, parent, "sandbox")
    };
    assert!(check(SandboxStatus::Provisioning, Some(&lease), "sandbox"));
    assert!(!check(SandboxStatus::Provisioning, Some(&newer), "sandbox"));
    assert!(!check(SandboxStatus::Provisioning, Some(&lease), "other"));
    assert!(!check(SandboxStatus::Provisioning, None, "sandbox"));
    assert!(!check(SandboxStatus::Active, Some(&lease), "sandbox"));
}

#[test]
fn allocated_receiver_requires_only_the_exact_sandbox_and_allocation() {
    assert!(allocated_receiver_home_matches(
        &OperationResource::Sandbox,
        "sandbox",
        "sandbox",
        "allocation",
        "allocation",
        false
    ));
    assert!(!allocated_receiver_home_matches(
        &OperationResource::Sandbox,
        "sandbox",
        "sandbox",
        "allocation",
        "allocation",
        true
    ));
    assert!(!allocated_receiver_home_matches(
        &OperationResource::Sandbox,
        "sandbox",
        "sandbox",
        "allocation",
        "other",
        false
    ));
    assert!(!allocated_receiver_home_matches(
        &OperationResource::Sandbox,
        "sandbox",
        "other",
        "allocation",
        "allocation",
        false
    ));
    assert!(!allocated_receiver_home_matches(
        &OperationResource::Agent("agent".into()),
        "sandbox",
        "sandbox",
        "allocation",
        "allocation",
        false
    ));
}

#[test]
fn allocated_home_requires_a_plain_or_paired_native_receipt() {
    for pool in [false, true] {
        for (claim, authority) in [(Some(3), None), (None, Some(9))] {
            assert!(matches!(allocated_home_route(claim, authority, pool), AllocatedHomeRoute::Refuse));
        }
        assert!(matches!(allocated_home_route(Some(3), Some(9), pool), AllocatedHomeRoute::Native(3, 9)));
    }
    assert!(matches!(allocated_home_route::<u64, u64>(None, None, false), AllocatedHomeRoute::Plain));
    assert!(matches!(allocated_home_route::<u64, u64>(None, None, true), AllocatedHomeRoute::Refuse));
}

#[test]
fn image_update_receiver_plan_keeps_dispatch_and_rollback_anchor() {
    use ImageUpdateReceiverPlan::{Original, Replacement};
    assert_eq!(
        image_update_receiver_plan::<u64>(OpExecPhase::Executing, None),
        Original {
            before_anchor: false
        }
    );
    assert_eq!(
        image_update_receiver_plan::<u64>(OpExecPhase::FencingRollback, None),
        Original {
            before_anchor: true
        }
    );
    assert_eq!(
        image_update_receiver_plan(OpExecPhase::Executing, Some(12)),
        Replacement {
            dispatch: 12,
            require_anchor: false
        }
    );
    assert_eq!(
        image_update_receiver_plan(OpExecPhase::FencingRollback, Some(31)),
        Replacement {
            dispatch: 31,
            require_anchor: true
        }
    );

    let owned = String::from("dispatched replacement");
    assert_eq!(
        image_update_receiver_plan(OpExecPhase::Executing, Some(owned)),
        Replacement {
            dispatch: String::from("dispatched replacement"),
            require_anchor: false,
        }
    );
}

#[test]
fn original_receiver_requires_confirmed_empty_launch_readback() {
    use ImageUpdateLaunchRead::*;
    assert!(original_receiver_launch_is_absent(Replayed {
        permit_present: false
    }));
    for observed in [
        Applied,
        StaleFence,
        Superseded,
        Replayed {
            permit_present: true,
        },
    ] {
        assert!(!original_receiver_launch_is_absent(observed));
    }
}

#[test]
fn anchored_receiver_requires_exact_generation() {
    assert!(!anchored_receiver_generation_matches(8, 9));
    assert!(anchored_receiver_generation_matches(9, 9));
    assert!(!anchored_receiver_generation_matches(10, 9));
    assert!(anchored_receiver_generation_matches(u64::MAX, u64::MAX));
}

fn native_request_ids() -> NativeClaimRequestIds<'static> {
    NativeClaimRequestIds {
        pool_name: "pool",
        pool_uid: "pool-uid",
        template_name: "template",
        template_uid: "template-uid",
        configuration: "configuration",
        volume: "volume",
        sandbox: "sandbox",
        scope: Some("provider-scope"),
    }
}

#[test]
fn native_claim_projection_keeps_the_exact_home_fields() {
    use cma_operation_runner::receiver::native_claim_home_policy;
    use cma_runtime_wire::home_volume::{HomeVolumeMode, HomeVolumePolicy};

    for (mode, expected) in [
        (
            HomeVolumeMode::LegacySnapshot,
            NativeClaimHomeMode::Snapshot,
        ),
        (
            HomeVolumeMode::NativeVctEmptyV1,
            NativeClaimHomeMode::NativeEmpty,
        ),
        (
            HomeVolumeMode::NativeVctFullHomeV2,
            NativeClaimHomeMode::NativeFull,
        ),
    ] {
        let policy = HomeVolumePolicy {
            mode,
            storage_class: "storage".into(),
            capacity_gib: 17,
            template_name: "template".into(),
            template_generation: "generation".into(),
        };
        let projected = native_claim_home_policy(&policy);
        assert!(native_claim_home_policy_matches(
            projected,
            NativeClaimHomePolicy {
                mode: expected,
                storage_class: "storage",
                capacity_gib: 17,
                template: "template",
                generation: "generation",
            }
        ));
        assert!(!native_claim_home_policy_matches(
            projected,
            NativeClaimHomePolicy {
                template: "generation",
                generation: "template",
                ..projected
            }
        ));
    }
}

fn native_home_policy() -> NativeClaimHomePolicy<'static> {
    NativeClaimHomePolicy {
        mode: NativeClaimHomeMode::Snapshot,
        storage_class: "store",
        capacity_gib: 8,
        template: "template",
        generation: "1",
    }
}

fn native_policies() -> NativeClaimPolicies<'static> {
    let home = native_home_policy();
    NativeClaimPolicies {
        cold_canary: false,
        pool_generation: 4,
        image: "image",
        image_labels: &[],
        cpu_millis: 512,
        memory_mib: 1024,
        pool_home: home,
        allocation_home: home,
        runtime_class: None,
        service_account: "sa",
        image_pull_secrets: &[],
        fs_group_on_root_mismatch: false,
    }
}

#[test]
fn native_claim_home_keeps_the_recorded_policy_fields() {
    let exact = native_home_policy();
    assert!(native_claim_home_policy_matches(exact, exact));
    assert!(!native_claim_home_policy_matches(
        exact,
        NativeClaimHomePolicy {
            capacity_gib: 9,
            ..exact
        }
    ));
    assert!(!native_claim_home_policy_matches(
        exact,
        NativeClaimHomePolicy {
            mode: NativeClaimHomeMode::NativeFull,
            ..exact
        }
    ));
}

#[test]
fn native_claim_label_names_values_and_order_are_exact() {
    let one = [("label", "one")];
    let other = [("label", "two")];
    assert!(native_claim_labels_match(&one, &one));
    assert!(!native_claim_labels_match(&one, &other));
    assert!(!native_claim_labels_match(&[("other", "one")], &one));
}

#[test]
fn native_claim_pull_secret_order_is_exact() {
    let one = ["one", "two"];
    assert!(native_claim_secrets_match(&one, &one));
    assert!(!native_claim_secrets_match(&one, &["two", "one"]));
    assert!(!native_claim_secrets_match(&one, &["one"]));
}

#[test]
fn native_claim_policy_keeps_both_home_policies_and_pool_configuration() {
    let exact = native_policies();
    assert!(native_claim_policies_match(exact, exact));
    assert!(!native_claim_policies_match(
        exact,
        NativeClaimPolicies {
            memory_mib: 2048,
            ..exact
        }
    ));
    assert!(!native_claim_policies_match(
        exact,
        NativeClaimPolicies {
            allocation_home: NativeClaimHomePolicy {
                capacity_gib: 9,
                ..exact.allocation_home
            },
            ..exact
        }
    ));
}

#[test]
fn native_claim_request_keeps_exact_pool_template_volume_and_scope() {
    let stored = native_request_ids();
    assert!(native_claim_request_ids_match(stored, stored));
    for changed in [
        NativeClaimRequestIds {
            pool_name: "other",
            ..stored
        },
        NativeClaimRequestIds {
            pool_uid: "other",
            ..stored
        },
        NativeClaimRequestIds {
            template_name: "other",
            ..stored
        },
        NativeClaimRequestIds {
            template_uid: "other",
            ..stored
        },
        NativeClaimRequestIds {
            configuration: "other",
            ..stored
        },
        NativeClaimRequestIds {
            volume: "other",
            ..stored
        },
        NativeClaimRequestIds {
            sandbox: "other",
            ..stored
        },
        NativeClaimRequestIds {
            scope: Some("other"),
            ..stored
        },
        NativeClaimRequestIds {
            scope: None,
            ..stored
        },
    ] {
        assert!(!native_claim_request_ids_match(stored, changed));
    }
    let historical = NativeClaimRequestIds {
        scope: None,
        ..stored
    };
    assert!(native_claim_request_ids_match(historical, historical));
}

#[test]
fn native_receiver_claim_pins_prepared_generation_and_exact_receipt() {
    let claim = || ReceiverClaimIdentity {
        uid: "uid",
        name: "claim",
        sandbox_name: Some("sandbox"),
    };
    let observed = || ReceiverNativeClaim {
        stored: claim(),
        receipt: claim(),
        expected_uid: "uid",
        stored_version: "1",
        expected_version: "1",
        stored_request: native_request_ids(),
        receipt_request: native_request_ids(),
        stored_policies: native_policies(),
        receipt_policies: native_policies(),
        network_policy_match: true,
        stored_generation: 1,
        receipt_generation: 1,
        expected_generation: 1,
        operation: MajorOpKind::ClaimPreparedSandbox,
    };
    assert!(receiver_native_claim_matches(observed()));
    assert!(!receiver_native_claim_matches(ReceiverNativeClaim {
        operation: MajorOpKind::UpdateSandboxImage,
        receipt_generation: 2,
        ..observed()
    }));
    assert!(!receiver_native_claim_matches(ReceiverNativeClaim {
        receipt_request: NativeClaimRequestIds {
            volume: "different-volume",
            ..native_request_ids()
        },
        ..observed()
    }));
    for changed in [
        ReceiverNativeClaim {
            expected_generation: 2,
            ..observed()
        },
        ReceiverNativeClaim {
            expected_uid: "other",
            ..observed()
        },
        ReceiverNativeClaim {
            expected_version: "2",
            ..observed()
        },
        ReceiverNativeClaim {
            network_policy_match: false,
            ..observed()
        },
        ReceiverNativeClaim {
            receipt: ReceiverClaimIdentity {
                name: "other",
                ..claim()
            },
            ..observed()
        },
        ReceiverNativeClaim {
            receipt: ReceiverClaimIdentity {
                uid: "other",
                ..claim()
            },
            ..observed()
        },
        ReceiverNativeClaim {
            receipt: ReceiverClaimIdentity {
                sandbox_name: None,
                ..claim()
            },
            ..observed()
        },
        ReceiverNativeClaim {
            receipt: ReceiverClaimIdentity {
                sandbox_name: Some("other"),
                ..claim()
            },
            ..observed()
        },
    ] {
        assert!(!receiver_native_claim_matches(changed));
    }
    assert!(receiver_native_claim_matches(ReceiverNativeClaim {
        operation: MajorOpKind::UpdateSandboxImage,
        expected_generation: 2,
        ..observed()
    }));
}

#[test]
fn receiver_readback_preserves_the_observed_deadline() {
    assert_eq!(
        receiver_readback_plan(Some((12, 1)), Some(0)),
        ReceiverReadbackPlan::Refuse(12)
    );
    assert_eq!(
        receiver_readback_plan(Some((12, 1)), Some(1)),
        ReceiverReadbackPlan::Grant(12)
    );
    assert_eq!(
        receiver_readback_plan(Some((15, 0)), None),
        ReceiverReadbackPlan::Refuse(15)
    );
    assert_eq!(
        receiver_readback_plan::<u64>(None, None),
        ReceiverReadbackPlan::Missing
    );
}

#[test]
fn idle_reopen_requires_the_exact_receipt_and_lease() {
    let lease = ActiveOpLease::successor(
        None,
        "reopen".into(),
        MajorOpKind::ReviveSandbox,
        "member".into(),
        1_000,
    )
    .unwrap();
    let newer = lease.renew(2_000).unwrap();
    let matches = |stored, receipt_parent, owner, operation| {
        idle_reopen_receipt_matches(
            SandboxStatus::Reviving,
            stored,
            &lease,
            receipt_parent,
            "sandbox",
            (owner, "owner"),
            operation,
        )
    };
    assert!(matches(Some(&lease), "sandbox", "owner", "reopen"));
    assert!(!matches(Some(&lease), "sandbox", "foreign-owner", "reopen"));
    assert!(!matches(Some(&lease), "other", "owner", "reopen"));
    assert!(!matches(Some(&lease), "sandbox", "owner", "other"));
    assert!(!matches(Some(&newer), "sandbox", "owner", "reopen"));
    assert!(!matches(None, "sandbox", "owner", "reopen"));
}

#[test]
fn idle_reopen_pins_the_runtime_home_boot_and_both_generations() {
    let expected = || ReceiverIdentity {
        runtime: "runtime",
        boot: "boot",
        home: "home",
    };
    assert!(idle_reopen_binding_matches(
        expected(),
        expected(),
        7,
        Some(7),
        7
    ));
    assert!(!idle_reopen_binding_matches(
        expected(),
        expected(),
        7,
        Some(8),
        7
    ));
    assert!(!idle_reopen_binding_matches(
        expected(),
        expected(),
        8,
        Some(7),
        7
    ));
    assert!(!idle_reopen_binding_matches(
        expected(),
        expected(),
        7,
        None,
        7
    ));
    for altered in [
        ReceiverIdentity {
            runtime: "other",
            ..expected()
        },
        ReceiverIdentity {
            boot: "other",
            ..expected()
        },
        ReceiverIdentity {
            home: "other",
            ..expected()
        },
    ] {
        assert!(!idle_reopen_binding_matches(
            expected(),
            altered,
            7,
            Some(7),
            7
        ));
    }
}

#[test]
fn revive_dispatch_is_decoded_only_during_execution() {
    assert!(revive_dispatch_read(OpExecPhase::Executing));
    assert!(!revive_dispatch_read(OpExecPhase::FencingRollback));
}

#[test]
fn revive_dispatch_precedes_idle_allocation_reopen() {
    let allocation = takeover_test_allocation(false, false);
    let bound = takeover_test_allocation(true, true);
    let retained = takeover_test_retained();
    let slot = takeover_test_agent();
    for (target, absent) in [
        (&allocation, ReviveReceiverRead::IdleReopen),
        (&bound, ReviveReceiverRead::IdleReopen),
        (&retained, ReviveReceiverRead::NoReceiver),
        (&slot, ReviveReceiverRead::NoReceiver),
    ] {
        assert_eq!(
            revive_receiver_read(Some(12u64), target),
            ReviveReceiverRead::VerifyDispatch(12)
        );
        assert_eq!(revive_receiver_read::<u64>(None, target), absent);
    }
}

#[test]
fn idle_reopen_rechecks_on_new_or_missing_boot() {
    for (previous_boot, verify_binding_first) in [
        (Some("boot"), false),
        (Some("other-boot"), true),
        (None, true),
    ] {
        assert_eq!(
            idle_reopen_read(Some(12), previous_boot, "boot"),
            Some(IdleReopenRead {
                target: 12,
                verify_binding_first,
            })
        );
        assert_eq!(idle_reopen_read::<u64>(None, previous_boot, "boot"), None);
    }
}

#[test]
fn revive_readback_requires_same_context_and_forward_lease() {
    let lease = ActiveOpLease::successor(
        None,
        "revive".into(),
        MajorOpKind::ReviveSandbox,
        "member".into(),
        1_000,
    )
    .unwrap();
    let renewed = lease.renew(2_000).unwrap();
    let pinned = ReceiverClaim {
        sandbox: "sandbox",
        resource: ReceiverResource::Sandbox,
        target: ReceiverQuiescence::RetainedRuntime(ReceiverIdentity {
            runtime: "runtime",
            boot: "boot",
            home: "home",
        }),
        lease: &lease,
        epoch: 2,
        generation: 3,
        attempt: 4,
    };
    let extending = ReceiverClaim {
        lease: &renewed,
        ..pinned
    };
    assert!(receiver_operation_renews(pinned, pinned));
    assert!(receiver_operation_renews(extending, pinned));
    assert!(!receiver_operation_renews(pinned, extending));
    assert!(!receiver_operation_renews(
        ReceiverClaim {
            epoch: 3,
            ..extending
        },
        pinned
    ));
    let different_boot = ReceiverClaim {
        target: ReceiverQuiescence::RetainedRuntime(ReceiverIdentity {
            runtime: "runtime",
            boot: "other-boot",
            home: "home",
        }),
        ..extending
    };
    assert!(!receiver_operation_renews(different_boot, pinned));
    let mut foreign = renewed.clone();
    foreign.op_fence += 1;
    assert!(!receiver_operation_renews(
        ReceiverClaim {
            lease: &foreign,
            ..extending
        },
        pinned
    ));
}

#[test]
fn provider_replay_selects_reads_by_kind_and_phase() {
    use MajorOpKind::*;
    use OpExecPhase::{Executing, FencingRollback};

    for (kind, execution, rollback) in [
        (
            ProvisionSandbox,
            ProviderReplayRead::ColdAllocation,
            ProviderReplayRead::ColdRollback,
        ),
        (
            ClaimPreparedSandbox,
            ProviderReplayRead::NoReplay,
            ProviderReplayRead::PreparedRollback,
        ),
        (
            PauseSandbox,
            ProviderReplayRead::Pause,
            ProviderReplayRead::Pause,
        ),
        (
            ReviveSandbox,
            ProviderReplayRead::Revive,
            ProviderReplayRead::Revive,
        ),
        (
            UpdateSandboxImage,
            ProviderReplayRead::ImageUpdate { rollback: false },
            ProviderReplayRead::ImageUpdate { rollback: true },
        ),
        (
            CreateWorkspace,
            ProviderReplayRead::NoReplay,
            ProviderReplayRead::NoReplay,
        ),
    ] {
        assert_eq!(provider_replay_read(kind, Executing), execution);
        assert_eq!(provider_replay_read(kind, FencingRollback), rollback);
    }
}

#[test]
fn provider_replay_preserves_confirmed_permit_and_effect() {
    assert_eq!(
        provider_permit_replay("target", ProviderPermit::Applied(Some(19))),
        Some(("target", 19))
    );
    assert_eq!(
        provider_permit_replay("anchor", ProviderPermit::Replayed(Some(13))),
        Some(("anchor", 13))
    );
    for refused in [
        ProviderPermit::<u64>::Applied(None),
        ProviderPermit::Replayed(None),
        ProviderPermit::StaleFence,
        ProviderPermit::Superseded,
    ] {
        assert_eq!(provider_permit_replay("target", refused), None);
    }
}

#[test]
fn image_rollback_prefers_the_exact_confirmed_anchor() {
    assert_eq!(
        image_rollback_read::<u64>(RollbackAnchor::AwaitingPermit),
        ImageRollbackRead::ReadAnchorPermit
    );
    assert_eq!(
        image_rollback_read(RollbackAnchor::Observed(Some(13))),
        ImageRollbackRead::ReplayAnchor(13)
    );
    assert_eq!(
        image_rollback_read::<u64>(RollbackAnchor::Missing),
        ImageRollbackRead::ReadTargetPermit
    );
    assert_eq!(
        image_rollback_read::<u64>(RollbackAnchor::Observed(None)),
        ImageRollbackRead::ReadTargetPermit
    );
}

#[test]
fn cached_receiver_requires_the_exact_scope_owner_and_runtime() {
    let fixture = || CachedReceiver {
        member: "member",
        epoch: 2,
        sandbox: "sandbox",
        generation: 3,
        identity: ReceiverIdentity {
            runtime: "runtime",
            boot: "boot",
            home: "home",
        },
    };
    let check = |cached| cached_receiver_matches(2, "sandbox", "sandbox", fixture(), cached);
    assert!(check(fixture()));
    assert!(!cached_receiver_matches(
        3,
        "sandbox",
        "sandbox",
        fixture(),
        fixture()
    ));
    assert!(!cached_receiver_matches(
        2,
        "sandbox",
        "other-sandbox",
        fixture(),
        fixture()
    ));
    for invalid in [
        CachedReceiver {
            member: "other-member",
            ..fixture()
        },
        CachedReceiver {
            epoch: 3,
            ..fixture()
        },
        CachedReceiver {
            sandbox: "other-sandbox",
            ..fixture()
        },
        CachedReceiver {
            generation: 4,
            ..fixture()
        },
        CachedReceiver {
            identity: ReceiverIdentity {
                runtime: "other-runtime",
                ..fixture().identity
            },
            ..fixture()
        },
        CachedReceiver {
            identity: ReceiverIdentity {
                boot: "other-boot",
                ..fixture().identity
            },
            ..fixture()
        },
        CachedReceiver {
            identity: ReceiverIdentity {
                home: "other-home",
                ..fixture().identity
            },
            ..fixture()
        },
    ] {
        assert!(!check(invalid));
    }
}

#[test]
fn cached_receiver_requires_more_than_250_milliseconds() {
    assert!(!cached_receiver_has_headroom(250_000_000));
    assert!(cached_receiver_has_headroom(250_000_001));
}

#[test]
fn worker_receiver_pins_the_pause_binding_and_live_owner() {
    let home = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let retained = || RetainedReceiver {
        generation: 2,
        identity: ReceiverIdentity {
            runtime: "runtime",
            boot: "boot",
            home,
        },
    };
    let token = SandboxOwnerToken {
        protocol: 1,
        member: "member",
        epoch: 3,
        sandbox: "sandbox",
        generation: 2,
        boot: "boot",
        home,
    };
    let receiver = |token| WorkerReceiverAuthority {
        token,
        handle: "runtime",
    };
    let check = |receiver| worker_receiver_token("member", 3, "sandbox", receiver);
    let pause = |receiver, live| {
        check(receiver).is_some_and(|checked| {
            worker_receiver_authorizes(
                MajorOpKind::PauseSandbox,
                Some(retained()),
                checked,
                u128::from(live),
            )
        })
    };
    assert!(pause(receiver(token), true));
    for altered in [
        SandboxOwnerToken {
            member: "other",
            ..token
        },
        SandboxOwnerToken {
            sandbox: "other",
            ..token
        },
        SandboxOwnerToken { epoch: 4, ..token },
        SandboxOwnerToken {
            generation: 4,
            ..token
        },
    ] {
        assert!(!pause(receiver(altered), true));
    }
    assert!(!pause(receiver(token), false));
    assert!(!pause(
        WorkerReceiverAuthority {
            handle: "",
            ..receiver(token)
        },
        true
    ));
    assert!(!worker_receiver_authorizes(
        MajorOpKind::PauseSandbox,
        None,
        check(receiver(token)).unwrap(),
        1,
    ));

    let revive = |token| {
        check(receiver(token)).is_some_and(|checked| {
            worker_receiver_authorizes(MajorOpKind::ReviveSandbox, None, checked, 1)
        })
    };
    assert!(revive(token));
    assert!(revive(SandboxOwnerToken {
        generation: 4,
        ..token
    }));
    for malformed in [
        SandboxOwnerToken {
            protocol: 0,
            ..token
        },
        SandboxOwnerToken {
            generation: 0,
            ..token
        },
        SandboxOwnerToken { boot: "", ..token },
        SandboxOwnerToken {
            boot: "\u{2003}",
            ..token
        },
        SandboxOwnerToken {
            boot: "boot\u{009f}",
            ..token
        },
        SandboxOwnerToken {
            home: "home",
            ..token
        },
    ] {
        assert!(!revive(malformed));
        assert!(check(receiver(malformed)).is_none());
    }
}

#[test]
fn worker_unbound_create_rejects_claim_controller_and_expiry() {
    let cold = takeover_test_allocation(false, false);
    let provision = MajorOpKind::ProvisionSandbox;
    assert!(worker_unbound_create_authorizes(provision, &cold, 1));
    assert!(!worker_unbound_create_authorizes(provision, &cold, 0));
    assert!(!worker_unbound_create_authorizes(
        MajorOpKind::ClaimPreparedSandbox,
        &cold,
        1
    ));
    for target in [
        takeover_test_allocation(true, false),
        takeover_test_allocation(false, true),
        takeover_test_allocation(true, true),
        takeover_test_retained(),
        takeover_test_agent(),
    ] {
        assert!(!worker_unbound_create_authorizes(provision, &target, 1));
    }
}

#[test]
fn renewed_receiver_keeps_exact_acknowledgement_and_placement() {
    let pin = || ReceiverAcknowledgement {
        protocol: 1,
        member: "member",
        epoch: 3,
        sandbox: "sandbox",
        receiver: RetainedReceiver {
            generation: 2,
            identity: ReceiverIdentity {
                runtime: "runtime",
                boot: "boot",
                home: "home",
            },
        },
    };
    assert!(renewed_receiver_matches(true, pin(), pin()));
    assert!(!renewed_receiver_matches(false, pin(), pin()));
    for observed in [
        ReceiverAcknowledgement {
            protocol: 2,
            ..pin()
        },
        ReceiverAcknowledgement { epoch: 4, ..pin() },
        ReceiverAcknowledgement {
            member: "other",
            ..pin()
        },
        ReceiverAcknowledgement {
            sandbox: "other",
            ..pin()
        },
        ReceiverAcknowledgement {
            receiver: RetainedReceiver {
                generation: 3,
                ..pin().receiver
            },
            ..pin()
        },
    ] {
        assert!(!renewed_receiver_matches(true, pin(), observed));
    }
}

#[test]
fn renewed_receiver_deadline_requires_both_live_windows() {
    assert_eq!(renewed_receiver_deadline(1, 1, 11), Some(11));
    assert_eq!(renewed_receiver_deadline(1, 0, 11), None);
    assert_eq!(renewed_receiver_deadline(0, 1, 11), None);
}

#[test]
fn receiver_scope_pins_both_parent_and_member() {
    let matches =
        |parent, member| receiver_scope_identity_matches("sandbox", "member", parent, member);
    assert!(matches("sandbox", "member"));
    assert!(!matches("other-sandbox", "member"));
    assert!(!matches("sandbox", "other-member"));
}

#[test]
fn receiver_scope_rechecks_binding_on_either_epoch_change() {
    assert!(receiver_epoch_requires_binding(3, 4));
    assert!(receiver_epoch_requires_binding(3, 2));
    assert!(!receiver_epoch_requires_binding(3, 3));
}

#[test]
fn receiver_renewal_refreshes_once_and_keeps_exact_payloads() {
    assert_eq!(
        receiver_renewal_plan::<u64, u32>(Ok(None), false),
        ReceiverRenewal::Refresh
    );
    assert_eq!(
        receiver_renewal_plan::<u64, u32>(Ok(None), true),
        ReceiverRenewal::Missing
    );
    for retried in [false, true] {
        assert_eq!(
            receiver_renewal_plan::<u64, u32>(Ok(Some(11)), retried),
            ReceiverRenewal::Validate(11)
        );
        assert_eq!(
            receiver_renewal_plan::<u64, u32>(Err(7), retried),
            ReceiverRenewal::Unavailable(7)
        );
    }
}

#[test]
fn receiver_renewal_retry_needs_forward_progress() {
    assert!(!receiver_renewal_progress(11, 11, 0));
    assert!(!receiver_renewal_progress(11, 10, 0));
    assert!(receiver_renewal_progress(11, 12, 0));
    assert!(receiver_renewal_progress(11, 11, 1));
    assert!(!receiver_renewal_progress(i64::MAX, i64::MIN, 0));
}

#[test]
fn receiver_window_requires_positive_remaining_time() {
    use cma_operation_runner::receiver::receiver_window_live;

    assert!(!receiver_window_live(0));
    assert!(receiver_window_live(1));
    assert!(receiver_window_live(u128::MAX));
}

mod confirmation;
mod image_update_takeover;
mod targets;

#[test]
fn workspace_receiver_route_is_exact_for_every_status() {
    use cma_operation_runner::receiver::{workspace_receiver_route, WorkspaceReceiverRoute};
    use SandboxStatus::{Active, Failed, Paused, Pausing, Provisioning, Retired, Retiring, Reviving, Rotating};
    use WorkspaceReceiverRoute::{ActiveEpoch, ExecutingCreate, Refuse};

    for (status, route) in [
        (Active, ActiveEpoch),
        (Provisioning, ExecutingCreate),
        (Pausing, Refuse),
        (Paused, Refuse),
        (Reviving, Refuse),
        (Rotating, Refuse),
        (Retiring, Refuse),
        (Failed, Refuse),
        (Retired, Refuse),
    ] {
        assert_eq!(workspace_receiver_route(status), route);
    }
}

#[test]
fn renewing_send_keeps_a_reply_behind_renewal() {
    use ReceiverRenewalCompletion::{ReleaseReply, Reschedule, Stop};

    assert!(receiver_reply_can_publish(false));
    assert!(!receiver_reply_can_publish(true));
    assert_eq!(receiver_renewal_completion::<u64>(None, false), Stop);
    assert_eq!(receiver_renewal_completion::<u64>(None, true), Stop);
    assert_eq!(receiver_renewal_completion(Some(7), true), ReleaseReply);
    assert_eq!(receiver_renewal_completion(Some(7), false), Reschedule(7));
    assert_eq!(
        receiver_renewal_completion(Some(u64::MAX), false),
        Reschedule(u64::MAX)
    );
}
