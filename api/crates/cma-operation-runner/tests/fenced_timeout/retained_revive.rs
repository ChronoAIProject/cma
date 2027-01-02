use cma_operation_runner::fenced_timeout::revive_rules::{revive_boot_allowed, ReviveBoot};

#[test]
fn retained_reopen_dispatch_requires_both_fields() {
    use cma_operation_runner::fenced_timeout::revive_rules::retained_reopen_dispatch_matches;

    let admitted = ("runtime-1", "payload-1");
    assert!(retained_reopen_dispatch_matches(admitted, admitted));
    assert!(!retained_reopen_dispatch_matches(
        ("runtime-2", admitted.1),
        admitted,
    ));
    assert!(!retained_reopen_dispatch_matches(
        (admitted.0, "payload-2"),
        admitted,
    ));
}

#[test]
fn retained_reopen_publication_boot_requires_a_ready_exact_boot() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        qualify_retained_reopen_publication_boot, ReviveSuccessorRefusal,
    };

    let ready = ReviveBoot {
        id: "dispatched",
        installation_ready: true,
        restore_pending: false,
    };
    let replaced = ReviveBoot {
        id: "replaced",
        ..ready
    };
    for (observed, credentials) in [
        (replaced, true),
        (
            ReviveBoot {
                installation_ready: false,
                ..ready
            },
            true,
        ),
        (
            ReviveBoot {
                restore_pending: true,
                ..ready
            },
            true,
        ),
        (ready, false),
    ] {
        assert_eq!(
            qualify_retained_reopen_publication_boot::<&str>(Ok(()), ready.id, observed, credentials),
            Err(ReviveSuccessorRefusal::Boot),
        );
    }
    assert_eq!(
        qualify_retained_reopen_publication_boot(
            Err("original status error"),
            ready.id,
            replaced,
            false,
        ),
        Err(ReviveSuccessorRefusal::Status("original status error")),
    );
    assert_eq!(
        qualify_retained_reopen_publication_boot::<&str>(Ok(()), ready.id, ready, true),
        Ok(()),
    );
}

#[test]
fn revive_start_refuses_in_original_order() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        qualify_revive_start_admission, revive_start_source, ReviveStartAdmissionError,
        ReviveStartRefusal,
    };
    use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus};

    let original = Some(("image", "recorded source"));
    let held = Some((MajorOpKind::ReviveSandbox, "stored lease"));
    for (sandboxes, generations, image, home, lease, expected) in [
        (("a", "b"), (8, 8, 8), "other", None, None, Err(ReviveStartRefusal::CustodyLost)),
        (("a", "a"), (8, 8, 9), "other", None, held, Err(ReviveStartRefusal::CustodyLost)),
        (("a", "a"), (8, 8, 8), "other", None, held, Err(ReviveStartRefusal::ChangedImage)),
        (("a", "a"), (8, 8, 8), "image", None, None, Err(ReviveStartRefusal::MissingHome)),
        (("a", "a"), (8, 8, 8), "image", Some("home"), Some((MajorOpKind::PauseSandbox, "stored lease")), Err(ReviveStartRefusal::CustodyLost)),
        (("a", "a"), (8, 8, 8), "image", Some("home"), held, Ok(("recorded source", "home", "stored lease"))),
    ] {
        assert_eq!(revive_start_source(SandboxStatus::Reviving, sandboxes, generations, false, image, original, home, lease), expected);
    }
    assert_eq!(qualify_revive_start_admission(Err("original error"), "image", 8, 8), Err(ReviveStartAdmissionError::Home("original error")));
    assert_eq!(qualify_revive_start_admission(Ok::<(), ()>(()), "", 9, 8), Err(ReviveStartAdmissionError::ChangedAdmission));
    assert_eq!(qualify_revive_start_admission(Ok::<(), ()>(()), "image", 8, 8), Err(ReviveStartAdmissionError::ChangedAdmission));
    assert_eq!(qualify_revive_start_admission(Ok::<(), ()>(()), "image", 9, 8), Ok(()));
}

#[test]
fn revive_active_parent_binds_the_lease_and_successor() {
    use cma_operation_runner::fenced_timeout::revive_rules::{revive_active_parent_matches, service_access_floor, ReviveActiveParent};
    use cma_sandbox_domain::{lease::{ActiveOpLease, MajorOpKind, OpExecPhase}, runtime_binding::RuntimeBinding, status::SandboxStatus};

    let lease = ActiveOpLease::successor(None, "revive".into(), MajorOpKind::ReviveSandbox, "member".into(), 100).unwrap();
    let prior = RuntimeBinding {
        boot_id: Some("a".repeat(32)), runtime_id: "runtime".into(), runtime_version: "image".into(),
        provision_generation: Some(7), bound_at: "2026-01-01T00:00:00Z".into(),
    };
    let binding = RuntimeBinding { boot_id: Some("b".repeat(32)), provision_generation: Some(8), ..prior.clone() };
    let parent = ReviveActiveParent::<u64> {
        status: SandboxStatus::Reviving, lease: Some(&lease), home_resume_pause: Some(None),
        suspended: Some(&prior), generation: 8, scope_floor: Some(10), last_grant_floor: Some(12), credential_generation: Some(11),
    };
    let times = (Some(7), Some(7));
    assert_eq!(service_access_floor(Some(0), Some(12)), 0);
    assert_eq!(service_access_floor(None, Some(12)), 12);
    assert_eq!(service_access_floor(None, None), 0);
    assert!(revive_active_parent_matches(ReviveActiveParent { ..parent }, &lease, &binding, times));
    let mut renewed = lease.clone();
    renewed.lease_until_ms += 1;
    let mut wrong_phase = lease.clone();
    wrong_phase.phase = OpExecPhase::FencingRollback;
    for different in [&renewed, &wrong_phase] {
        assert!(!revive_active_parent_matches(ReviveActiveParent { ..parent }, different, &binding, times));
    }
    assert!(!revive_active_parent_matches(ReviveActiveParent { home_resume_pause: Some(Some(&1)), ..parent }, &lease, &binding, times));
    assert!(!revive_active_parent_matches(ReviveActiveParent { credential_generation: Some(10), ..parent }, &lease, &binding, times));
    assert!(!revive_active_parent_matches(ReviveActiveParent { scope_floor: None, ..parent }, &lease, &binding, times));
    assert!(revive_active_parent_matches(ReviveActiveParent { scope_floor: Some(0), credential_generation: None, ..parent }, &lease, &binding, times));
    assert!(!revive_active_parent_matches(ReviveActiveParent { ..parent }, &lease, &binding, (Some(6), Some(7))));
    for changed in [
        RuntimeBinding { boot_id: prior.boot_id.clone(), ..binding.clone() },
        RuntimeBinding { boot_id: Some("B".repeat(32)), ..binding.clone() },
        RuntimeBinding { runtime_version: "foreign-image".into(), ..binding.clone() },
        RuntimeBinding { provision_generation: Some(7), ..binding.clone() },
    ] {
        assert!(!revive_active_parent_matches(ReviveActiveParent { ..parent }, &lease, &changed, times));
    }
    let malformed = RuntimeBinding { runtime_id: " runtime".into(), ..binding.clone() };
    let malformed_prior = RuntimeBinding { runtime_id: malformed.runtime_id.clone(), ..prior.clone() };
    assert!(!revive_active_parent_matches(
        ReviveActiveParent { suspended: Some(&malformed_prior), ..parent },
        &lease, &malformed, times,
    ));
}

#[test]
fn revive_publication_prepares_only_the_original_verified_receipt() {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_guarded_publication;
    use std::cell::RefCell;

    let calls = RefCell::new(Vec::new());
    assert_eq!(revive_guarded_publication(false, "changed credential", || {
        calls.borrow_mut().push("verify");
        Ok(33)
    }, |_| {
        calls.borrow_mut().push("prepare");
        Ok(())
    }), Err("changed credential"));
    assert!(calls.borrow().is_empty());

    assert_eq!(revive_guarded_publication(true, "changed credential", || {
        calls.borrow_mut().push("verify");
        Err::<u64, _>("receipt refused")
    }, |_| {
        calls.borrow_mut().push("prepare");
        Ok(())
    }), Err("receipt refused"));
    assert_eq!(*calls.borrow(), ["verify"]);
    calls.borrow_mut().clear();

    assert_eq!(revive_guarded_publication(true, "changed credential", || {
        calls.borrow_mut().push("verify");
        Ok(33)
    }, |receipt| {
        calls.borrow_mut().push("prepare");
        Ok((receipt, "exact successor"))
    }), Ok((33, "exact successor")));
    assert_eq!(*calls.borrow(), ["verify", "prepare"]);
}

#[test]
fn revive_rollback_allocation_keeps_both_provider_versions() {
    use cma_operation_runner::fenced_timeout::{
        revive_rules::revive_rollback_allocation_matches, OperationContext, OperationResource,
        ProviderObjectVersion, QuiescenceTarget,
    };
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};

    let recorded = OperationContext {
        sandbox_id: cma_types::SandboxId("sandbox".into()),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(None, "revive".into(), MajorOpKind::ReviveSandbox, "member".into(), 100).unwrap(),
        owner_epoch: 4,
        runtime_generation: 8,
        attempt: 1,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "allocation".into(),
            claim: Some(ProviderObjectVersion { uid: "claim".into(), resource_version: "1".into() }),
            controller: Some(ProviderObjectVersion { uid: "controller".into(), resource_version: "2".into() }),
        },
    };
    assert!(revive_rollback_allocation_matches(&recorded, &recorded));
    for change_claim in [false, true] {
        let mut changed = recorded.clone();
        if let QuiescenceTarget::Allocation { claim, controller, .. } = &mut changed.quiescence_target {
            let object = if change_claim { claim } else { controller };
            object.as_mut().unwrap().resource_version = "new version".into();
        }
        assert!(!revive_rollback_allocation_matches(&recorded, &changed));
    }
    let mut stale = recorded.clone();
    stale.lease.op_fence += 1;
    assert!(!revive_rollback_allocation_matches(&recorded, &stale));
}

#[test]
fn revive_rollback_failure_selects_the_exact_code_after_proof() {
    use cma_operation_runner::fenced_timeout::{revive_rules::revive_rollback_failure, RollbackCause};

    let codes = ("timeout", "unavailable");
    for (proof, cause, expected) in [
        (None, RollbackCause::Deadline, Ok(None)),
        (None, RollbackCause::EffectRefused, Ok(None)),
        (None, RollbackCause::CreateCredentialExpiry, Ok(None)),
        (Some(13), RollbackCause::CreateCredentialExpiry, Err("conflict")),
        (Some(13), RollbackCause::Deadline, Ok(Some((13, "timeout")))),
        (Some(13), RollbackCause::EffectRefused, Ok(Some((13, "unavailable")))),
    ] {
        assert_eq!(revive_rollback_failure(proof, cause, codes, "conflict"), expected);
    }
}

#[test]
fn retained_reopen_custody_preserves_refusal_priority_and_time() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_reopen_custody, RetainedReopenAttempt, RetainedReopenClaim, RetainedReopenRefusal,
        ReviveReceiverIdentity,
    };
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};

    let mut lease = ActiveOpLease::successor(None, "reopen".into(), MajorOpKind::UpdateSandboxImage, "member".into(), 100).unwrap();
    lease.phase = OpExecPhase::FencingRollback;
    let old = RetainedReopenClaim { lease: &lease, owner_epoch: 3, attempt: RetainedReopenAttempt::UpdateRollback(200) };
    let receiver = ReviveReceiverIdentity { sandbox: "s", generation: 8, home: "home", boot: "boot" };
    let identity = ((1, receiver), Some((1, receiver)));
    assert_eq!(retained_reopen_custody(old, old, 199, identity), Ok(()));
    assert_eq!(retained_reopen_custody(old, old, 200, identity), Err(RetainedReopenRefusal::LostAuthority));
    let mut stale_lease = lease.clone();
    stale_lease.op_fence += 1;
    let stale = RetainedReopenClaim { lease: &stale_lease, owner_epoch: 9, ..old };
    assert_eq!(retained_reopen_custody(old, stale, 200, ((1, receiver), None)), Err(RetainedReopenRefusal::StaleFence(stale_lease.op_fence)));
    let changed = RetainedReopenClaim { attempt: RetainedReopenAttempt::UpdateRollback(201), ..old };
    assert_eq!(retained_reopen_custody(old, changed, 199, identity), Err(RetainedReopenRefusal::LostAuthority));
    let different_receiver = ReviveReceiverIdentity { boot: "another boot", ..receiver };
    for wrong in [None, Some((2, receiver)), Some((1, different_receiver))] {
        assert_eq!(retained_reopen_custody(old, old, 199, ((1, receiver), wrong)), Err(RetainedReopenRefusal::LostAuthority));
    }
}

#[test]
fn retained_reopen_position_rejects_duplicate_and_foreign_coordinates() {
    use cma_operation_runner::fenced_timeout::revive_rules::{retained_reopen_position_matches, ReviveParticipant};
    use cma_sandbox_domain::status::AgentStatus::{Paused, Ready};

    let position = ReviveParticipant {
        id: "agent", owner: "owner", workspace: "workspace", worktree: "worktree",
        revision: 9, conversation: Some("recorded"), sequence: 10, generation: Some(8),
    };
    for (parent, status, slot, conversation, prior, expected) in [
        ("sandbox", Paused, "agent", "recorded", None, true),
        ("sandbox", Paused, "agent", "recorded", Some("previous"), true),
        ("sandbox", Paused, "agent", "recorded", Some("agent"), false),
        ("foreign", Paused, "agent", "recorded", None, false),
        ("sandbox", Ready, "agent", "recorded", None, false),
        ("sandbox", Paused, "other", "recorded", None, false),
        ("sandbox", Paused, "agent", "other", None, false),
        ("sandbox", Paused, "agent", "", None, false),
    ] {
        assert_eq!(retained_reopen_position_matches((parent, "sandbox"), status, position, (slot, conversation), prior), expected);
    }
}

#[test]
fn revive_publication_orders_events_with_and_without_renewal() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_publication_events, RevivePublicationEvent::*,
    };
    use cma_sandbox_domain::status::AgentStatus::{Failed, Ready};

    assert_eq!(
        revive_publication_events(Some(11), &[(&"b", Failed), (&"a", Ready)]),
        [BecameActive, Revived, CredentialChanged(11), AgentStatusChanged(&"b", Failed), AgentStatusChanged(&"a", Ready)],
    );
    assert_eq!(
        revive_publication_events(None, &[(&"a", Ready)]),
        [BecameActive, Revived, AgentStatusChanged(&"a", Ready)],
    );
    assert_eq!(revive_publication_events::<&str>(None, &[]), [BecameActive, Revived]);
}

#[test]
fn revive_agent_publication_preserves_receipt_generation_and_log_tail() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_agent_publication, ReviveAgentPublication::{Conflict, Fault, Opened},
        ReviveAgentPublicationState,
    };
    use cma_sandbox_domain::status::AgentStatus::{Paused, Ready};

    let parked = ReviveAgentPublicationState {
        status: Paused,
        active_turn: None,
        has_turn_timeout: false,
        generation: Some(9),
        revision: 4,
        sequence: u64::MAX - 1,
    };
    let opened = Ok::<_, (&str, &str)>("exact conversation");
    let fault = Err::<&str, _>(("fault", "detail"));
    assert_eq!(revive_agent_publication(parked, 7, opened), Opened {
        receipt: "exact conversation", generation: 10, sequence: None,
    });
    assert_eq!(revive_agent_publication(parked, 12, fault), Fault {
        receipt: ("fault", "detail"), revision: 5, sequence: Some(u64::MAX),
    });
    assert_eq!(revive_agent_publication(ReviveAgentPublicationState { revision: u64::MAX, ..parked }, 7, fault), Conflict);
    for refused in [
        ReviveAgentPublicationState { status: Ready, ..parked },
        ReviveAgentPublicationState { active_turn: Some(1), ..parked },
        ReviveAgentPublicationState { has_turn_timeout: true, ..parked },
        ReviveAgentPublicationState { generation: None, ..parked },
        ReviveAgentPublicationState { generation: Some(0), ..parked },
        ReviveAgentPublicationState { generation: Some(u64::MAX), ..parked },
    ] {
        assert_eq!(revive_agent_publication(refused, 7, opened), Conflict);
        assert_eq!(revive_agent_publication(refused, 7, fault), Conflict);
    }
}

#[test]
fn revive_publication_checks_first_matching_agent_without_fallthrough() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        same_revive_participant_position, select_revive_publication_agent, ReviveParticipant,
    };

    let planned = ReviveParticipant {
        id: "agent",
        owner: "owner",
        workspace: "workspace",
        worktree: "worktree",
        revision: 9,
        conversation: Some("retained"),
        sequence: 33,
        generation: Some(4),
    };
    let stale = ReviveParticipant { sequence: 32, ..planned };
    let unrelated = ReviveParticipant { id: "unrelated", ..planned };
    assert!(same_revive_participant_position(planned, planned));
    assert!(!same_revive_participant_position(planned, stale));
    assert_eq!(select_revive_publication_agent(planned, &[(stale, &1), (planned, &2)]), None);
    assert_eq!(select_revive_publication_agent(planned, &[(unrelated, &1), (planned, &2)]), Some(&2));
    assert_eq!(select_revive_publication_agent(planned, &[(planned, &1), (planned, &2)]), Some(&1));
    assert_eq!(select_revive_publication_agent(planned, &[(unrelated, &1)]), None);
}

#[test]
fn revive_dispatch_refuses_missing_or_changed_payload_receiver() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_payload_receiver_matches, ReviveReceiverIdentity,
    };

    let observed = ReviveReceiverIdentity {
        sandbox: "sandbox",
        generation: 8,
        home: "home",
        boot: "boot",
    };
    assert!(revive_payload_receiver_matches(observed, Some(observed)));
    for planned in [
        None,
        Some(ReviveReceiverIdentity {
            sandbox: "different-sandbox",
            ..observed
        }),
        Some(ReviveReceiverIdentity {
            generation: 7,
            ..observed
        }),
        Some(ReviveReceiverIdentity {
            home: "different-home",
            ..observed
        }),
        Some(ReviveReceiverIdentity {
            boot: "previous-boot",
            ..observed
        }),
    ] {
        assert!(!revive_payload_receiver_matches(observed, planned));
    }
}

#[test]
fn only_fresh_resume_reads_the_stopped_predecessor() {
    use cma_operation_runner::fenced_timeout::revive_rules::resume_needs_stopped_predecessor;
    use cma_sandbox_contract::runtime::RuntimeTransitionAction::{Resume, Suspend};

    let saved = 1_u8;
    for (action, permit, expected) in [
        (Resume, None, true),
        (Resume, Some(&saved), false),
        (Suspend, None, false),
        (Suspend, Some(&saved), false),
    ] {
        assert_eq!(resume_needs_stopped_predecessor(action, permit), expected);
    }
}

#[test]
fn stopped_predecessor_requires_its_exact_provider_observation() {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_stopped_predecessor_matches;

    for (uid, home, generation, image, version, expected) in [
        ("uid", Some("home"), 8, Some("image"), "revision", true),
        ("other", Some("home"), 8, Some("image"), "revision", false),
        ("uid", Some("other"), 8, Some("image"), "revision", false),
        ("uid", None, 8, Some("image"), "revision", false),
        ("uid", Some("home"), 7, Some("image"), "revision", false),
        ("uid", Some("home"), 8, Some("other"), "revision", false),
        ("uid", Some("home"), 8, None, "revision", false),
        ("uid", Some("home"), 8, Some("image"), "", false),
    ] {
        assert_eq!(
            revive_stopped_predecessor_matches(
                ("uid", uid), (home, "home"), (generation, 8), (image, "image"), version,
            ),
            expected,
        );
    }
}

#[test]
fn revive_active_publication_refuses_every_changed_source() {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_active_source;
    use cma_sandbox_domain::status::SandboxStatus::{Active, Reviving};

    let source = Some(("runtime", "recorded-image"));
    for (status, source, handle, generations, at, pending, expected) in [
        (Reviving, source, "runtime", (8, 8), Some(1), false, Some("recorded-image")),
        (Active, source, "runtime", (8, 8), Some(1), false, None),
        (Reviving, None, "runtime", (8, 8), Some(1), false, None),
        (Reviving, source, "another", (8, 8), Some(1), false, None),
        (Reviving, source, "runtime", (8, 9), Some(1), false, None),
        (Reviving, source, "runtime", (8, 8), None, false, None),
        (Reviving, source, "runtime", (8, 8), Some(1), true, None),
    ] {
        assert_eq!(revive_active_source(status, source, handle, generations, at, pending), expected);
    }
}

#[test]
fn revive_active_publication_preserves_credential_revoke_evidence() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_credential_publication, ReviveCredentialPublication::{Install, Keep, Refuse},
    };
    let renewed = "the exact renewed authority";
    assert_eq!(revive_credential_publication::<&str>(Some("old"), None, &["old"]), Keep);
    assert_eq!(revive_credential_publication(Some("same"), Some(("same", renewed)), &[]), Refuse);
    assert_eq!(
        revive_credential_publication(Some("old"), Some(("new", renewed)), &["unrelated"]),
        Install { authority: renewed, revoke: Some("old") }
    );
    assert_eq!(
        revive_credential_publication(Some("old"), Some(("new", renewed)), &["unrelated", "old"]),
        Install { authority: renewed, revoke: None }
    );
    assert_eq!(
        revive_credential_publication(None, Some(("new", renewed)), &[]),
        Install { authority: renewed, revoke: None }
    );
}

#[test]
fn revive_publication_validates_every_participant_position() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_participant_roster_matches, ReviveParticipant,
    };

    let planned = ReviveParticipant {
        id: "agent",
        owner: "owner",
        workspace: "workspace",
        worktree: "worktree",
        revision: 2,
        conversation: Some("conversation"),
        sequence: 7,
        generation: Some(8),
    };
    let matched = (planned, Some(("sandbox", planned)));
    assert!(revive_participant_roster_matches("sandbox", 2, &[matched, matched]));
    assert!(revive_participant_roster_matches("sandbox", 0, &[]));
    assert!(!revive_participant_roster_matches("sandbox", 1, &[matched, matched]));
    assert!(!revive_participant_roster_matches("sandbox", 2, &[matched, (planned, None)]));
    assert!(!revive_participant_roster_matches(
        "sandbox", 2, &[matched, (planned, Some(("different-sandbox", planned)))],
    ));
    for changed in [
        ReviveParticipant { id: "different", ..planned },
        ReviveParticipant { owner: "different", ..planned },
        ReviveParticipant { workspace: "different", ..planned },
        ReviveParticipant { worktree: "different", ..planned },
        ReviveParticipant { revision: 3, ..planned },
        ReviveParticipant { conversation: None, ..planned },
        ReviveParticipant { conversation: Some("different"), ..planned },
        ReviveParticipant { sequence: 8, ..planned },
        ReviveParticipant { generation: Some(9), ..planned },
    ] {
        assert!(!revive_participant_roster_matches(
            "sandbox", 2, &[matched, (planned, Some(("sandbox", changed)))],
        ));
    }
}

#[test]
fn revive_attachment_keeps_all_reopened_agents_in_the_original_order() {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_reopened_roster;

    let receipts = [
        ("a", Some(&10)),
        ("c", None),
        ("c", Some(&20)),
        ("b", Some(&20)),
    ];
    assert_eq!(
        revive_reopened_roster(&["b", "c", "a", "b"], &receipts),
        [(0, &20), (2, &10), (3, &20)]
    );
    assert!(revive_reopened_roster(&["c", "missing"], &receipts).is_empty());
}

#[test]
fn revive_attachment_refuses_a_fault_on_the_first_matching_agent() {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_reopened_slot;

    let first = String::from("first receipt");
    let second = String::from("second receipt");
    assert_eq!(
        revive_reopened_slot(&[("first", None), ("first", Some(&second))], "first"),
        None
    );
    assert!(std::ptr::eq(
        revive_reopened_slot(&[("first", Some(&first)), ("first", Some(&second))], "first")
            .unwrap(),
        &first
    ));
    assert!(std::ptr::eq(
        revive_reopened_slot(&[("other", Some(&first)), ("first", Some(&second))], "first")
            .unwrap(),
        &second
    ));
    assert_eq!(revive_reopened_slot(&[("other", Some(&first))], "first"), None);
}

#[test]
fn revive_attachment_presence_follows_ready_status() {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_attachment_presence_matches;
    use cma_sandbox_domain::status::AgentStatus::{Failed, Ready};

    assert!(revive_attachment_presence_matches(Ready, true));
    assert!(!revive_attachment_presence_matches(Ready, false));
    assert!(!revive_attachment_presence_matches(Failed, true));
    assert!(revive_attachment_presence_matches(Failed, false));
}

#[test]
fn revive_notification_keeps_ready_indices_in_order() {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_ready_notification_indices;
    use cma_sandbox_domain::status::AgentStatus::{Failed, Paused, Ready};

    assert_eq!(revive_ready_notification_indices(&[Ready, Failed, Ready]), [0, 2]);
    assert!(revive_ready_notification_indices(&[Failed, Paused]).is_empty());
    assert!(revive_ready_notification_indices(&[]).is_empty());
}

#[test]
fn revive_attachment_keeps_the_later_generation() {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_attachment_generation;

    assert_eq!(revive_attachment_generation(None, 8), None);
    assert_eq!(revive_attachment_generation(Some(0), 8), None);
    assert_eq!(revive_attachment_generation(Some(u64::MAX), 8), None);
    assert_eq!(revive_attachment_generation(Some(7), 6), Some(8));
    assert_eq!(revive_attachment_generation(Some(7), 8), Some(8));
    assert_eq!(revive_attachment_generation(Some(7), 9), Some(9));
    assert_eq!(revive_attachment_generation(Some(u64::MAX - 1), 8), Some(u64::MAX));
}

#[test]
fn revive_attachment_refuses_each_changed_identity_field() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_attachment_matches, ReviveAttachment, ReviveAttachmentTarget,
    };
    use cma_sandbox_domain::status::AgentStatus::{Failed, Ready};

    let target = ReviveAttachmentTarget {
        status: Ready,
        agent_parent: ("sandbox", "owner"),
        sandbox_parent: ("sandbox", "owner"),
        agent: "agent",
        runtime: "runtime",
        boot: Some("boot"),
        conversation: Some("conversation"),
        generation: Some(8),
        expected_generation: 8,
    };
    let observed = ReviveAttachment {
        slot: "agent",
        runtime: "runtime",
        boot: "boot",
        fence: 1,
        operation: "reopen",
        conversation: "conversation",
    };
    assert!(revive_attachment_matches(target, observed));
    for wrong in [
        ReviveAttachmentTarget { status: Failed, ..target },
        ReviveAttachmentTarget { agent_parent: ("sandbox-x", "owner"), ..target },
        ReviveAttachmentTarget { agent_parent: ("sandbox", "owner-x"), ..target },
        ReviveAttachmentTarget { boot: None, ..target },
        ReviveAttachmentTarget { conversation: None, ..target },
        ReviveAttachmentTarget { generation: None, ..target },
        ReviveAttachmentTarget { generation: Some(9), ..target },
    ] {
        assert!(!revive_attachment_matches(wrong, observed));
    }
    for wrong in [
        ReviveAttachment { slot: "agent-x", ..observed },
        ReviveAttachment { runtime: "runtime-x", ..observed },
        ReviveAttachment { boot: "boot-x", ..observed },
        ReviveAttachment { fence: 0, ..observed },
        ReviveAttachment { operation: "", ..observed },
        ReviveAttachment { conversation: "conversation-x", ..observed },
    ] {
        assert!(!revive_attachment_matches(target, wrong));
    }
}

#[test]
fn revive_roster_lookup_keeps_the_first_exact_agent() {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_roster_index;

    assert_eq!(revive_roster_index(&[], "agent"), None);
    assert_eq!(revive_roster_index(&["agent-x"], "agent"), None);
    assert_eq!(revive_roster_index(&["agent"], "agent"), Some(0));
    assert_eq!(revive_roster_index(&["agent-x", "agent", "agent"], "agent"), Some(1));
}

#[test]
fn revive_suspends_only_a_running_replacement_boot() {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_predecessor_inspection;
    use cma_sandbox_contract::runtime::RuntimeLifecycle;

    let mut lifecycle = RuntimeLifecycle {
        state: "RuNNing".into(),
        reason: Some("diagnostic".into()),
    };
    let inspect = |observed, state: &RuntimeLifecycle, boot| {
        revive_predecessor_inspection("original", observed, state, "old", boot)
    };
    assert!(inspect("original", &lifecycle, "new"));
    assert!(!inspect("other", &lifecycle, "new"));
    assert!(!inspect("original", &lifecycle, "old"));
    lifecycle.state = "Stopped".into();
    assert!(!inspect("original", &lifecycle, "new"));
}

#[test]
fn revive_samples_custody_only_on_the_exact_reread() {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_predecessor_custody;
    use std::cell::Cell;

    let reads = Cell::new(0);
    let check = |stored, live| {
        revive_predecessor_custody(&7, stored, |a, b| a == b, || {
            reads.set(reads.get() + 1);
            live
        })
    };
    assert!(!check(None, true));
    assert!(!check(Some(&8), true));
    assert_eq!(reads.get(), 0);
    assert!(!check(Some(&7), false));
    assert_eq!(reads.get(), 1);
    assert!(check(Some(&7), true));
    assert_eq!(reads.get(), 2);
}

#[test]
fn only_pause_and_revive_completions_need_forward_write_custody() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        forward_publication, ForwardPublication,
    };
    use cma_sandbox_domain::status::SandboxStatus::{Active, Paused, Pausing, Reviving};

    assert!(matches!(
        forward_publication(Pausing, Paused),
        Some(ForwardPublication::Pause)
    ));
    assert!(matches!(
        forward_publication(Reviving, Active),
        Some(ForwardPublication::Revive)
    ));
    assert!(forward_publication(Pausing, Active).is_none());
    assert!(forward_publication(Reviving, Paused).is_none());
    assert!(forward_publication(Reviving, Reviving).is_none());
}

#[test]
fn revive_status_refusal_precedes_the_successor_boot_check() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        qualify_revive_successor, ReviveSuccessorRefusal,
    };

    let observed = ReviveBoot {
        id: "observed",
        installation_ready: true,
        restore_pending: false,
    };
    for dispatched in [None, Some("different")] {
        assert_eq!(
            qualify_revive_successor(Err("invalid provider status"), None, dispatched, observed),
            Err(ReviveSuccessorRefusal::Status("invalid provider status"))
        );
    }
    assert_eq!(
        qualify_revive_successor::<&str>(Ok(()), Some("predecessor"), Some("observed"), observed),
        Ok(())
    );
    assert_eq!(
        qualify_revive_successor::<&str>(Ok(()), Some("predecessor"), Some("different"), observed),
        Err(ReviveSuccessorRefusal::Boot)
    );
    assert_eq!(
        qualify_revive_successor::<&str>(Ok(()), Some("observed"), None, observed),
        Err(ReviveSuccessorRefusal::Boot)
    );
}

#[test]
fn revive_keeps_the_exact_successor_boot() {
    let ready = ReviveBoot {
        id: "successor",
        installation_ready: true,
        restore_pending: false,
    };
    assert!(revive_boot_allowed(Some("predecessor"), None, ready));
    assert!(revive_boot_allowed(None, None, ready));
    assert!(revive_boot_allowed(
        Some("predecessor"),
        Some("successor"),
        ready
    ));
    assert!(!revive_boot_allowed(
        Some("successor"),
        Some("successor"),
        ready
    ));
    assert!(!revive_boot_allowed(
        Some("predecessor"),
        Some("foreign"),
        ready
    ));
    assert!(!revive_boot_allowed(
        Some("predecessor"),
        Some("successor"),
        ReviveBoot {
            restore_pending: true,
            ..ready
        },
    ));
    assert!(!revive_boot_allowed(
        None,
        None,
        ReviveBoot {
            installation_ready: false,
            ..ready
        },
    ));
}

use cma_operation_runner::fenced_timeout::revive::{resume_retained, RetainedRevivePort};
use std::sync::Mutex;

#[derive(Default)]
struct RecordResume {
    calls: Mutex<Vec<&'static str>>,
    replay_permit: bool,
    stopped_predecessor: bool,
    dispatch: Option<&'static str>,
    failure: Option<&'static str>,
}

impl RecordResume {
    fn record(&self, step: &'static str) -> Result<(), &'static str> {
        self.calls.lock().unwrap().push(step);
        if self.failure == Some(step) {
            return Err(step);
        }
        Ok(())
    }
}

impl RetainedRevivePort for RecordResume {
    type Target = &'static str;
    type Dispatch = &'static str;
    type Launch = &'static str;
    type Permit = &'static str;
    type Receipt = &'static str;
    type Error = &'static str;

    fn has_resume_permit(&self) -> Result<bool, Self::Error> {
        self.record("qualify permit presence")?;
        Ok(self.replay_permit)
    }

    fn has_stopped_predecessor(&self) -> Result<bool, Self::Error> {
        self.record("qualify stopped predecessor")?;
        Ok(self.stopped_predecessor)
    }

    async fn dispatch(&self) -> Result<Option<Self::Dispatch>, Self::Error> {
        self.record("read persisted dispatch")?;
        Ok(self.dispatch)
    }

    async fn inspect_dispatched(
        &self,
        target: &Self::Target,
        dispatch: &Self::Dispatch,
    ) -> Result<Self::Receipt, Self::Error> {
        self.record("inspect pinned boot")?;
        assert_eq!(*target, "same home and image");
        Ok(*dispatch)
    }

    fn prepare_resume(&self, target: Self::Target) -> Self::Launch {
        self.record("prepare same home and image").unwrap();
        target
    }

    async fn reserve_resume(&self) -> Result<Self::Permit, Self::Error> {
        self.record("reserve or read Resume permit")?;
        Ok("original Resume permit")
    }

    async fn check_start(&self, permit: &Self::Permit) -> Result<(), Self::Error> {
        assert_eq!(*permit, "original Resume permit");
        self.record("check exact permit and payer")
    }

    fn check_placement(&self) -> Result<(), Self::Error> {
        self.record("check current placement")
    }

    async fn resume(
        &self,
        target: Self::Launch,
        permit: Self::Permit,
    ) -> Result<Self::Receipt, Self::Error> {
        self.record("resume with exact permit")?;
        assert_eq!(target, "same home and image");
        assert_eq!(permit, "original Resume permit");
        Ok("new boot")
    }

    fn verify_successor(
        &self,
        dispatch: Option<&Self::Dispatch>,
        receipt: Self::Receipt,
    ) -> Result<Self::Receipt, Self::Error> {
        self.record("verify exact successor")?;
        let allowed = revive_boot_allowed(
            Some("old boot"),
            dispatch.copied(),
            ReviveBoot {
                id: receipt,
                installation_ready: true,
                restore_pending: false,
            },
        );
        allowed.then_some(receipt).ok_or("foreign boot")
    }
}

#[tokio::test]
async fn revive_replays_a_dispatched_boot_without_resuming_again() {
    let port = RecordResume {
        replay_permit: true,
        stopped_predecessor: true,
        dispatch: Some("new boot"),
        ..RecordResume::default()
    };
    assert_eq!(
        resume_retained(&port, "same home and image").await,
        Ok("new boot")
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "qualify permit presence",
            "read persisted dispatch",
            "inspect pinned boot",
            "verify exact successor"
        ],
    );

    let port = RecordResume {
        stopped_predecessor: true,
        failure: Some("check exact permit and payer"),
        ..RecordResume::default()
    };
    assert_eq!(
        resume_retained(&port, "same home and image").await,
        Err("check exact permit and payer")
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "qualify permit presence",
            "qualify stopped predecessor",
            "prepare same home and image",
            "reserve or read Resume permit",
            "check exact permit and payer"
        ],
    );

    let port = RecordResume {
        stopped_predecessor: true,
        failure: Some("check current placement"),
        ..RecordResume::default()
    };
    assert_eq!(
        resume_retained(&port, "same home and image").await,
        Err("check current placement")
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "qualify permit presence",
            "qualify stopped predecessor",
            "prepare same home and image",
            "reserve or read Resume permit",
            "check exact permit and payer",
            "check current placement"
        ],
    );

    let port = RecordResume {
        replay_permit: true,
        dispatch: None,
        ..RecordResume::default()
    };
    assert_eq!(
        resume_retained(&port, "same home and image").await,
        Ok("new boot")
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "qualify permit presence",
            "read persisted dispatch",
            "prepare same home and image",
            "reserve or read Resume permit",
            "check exact permit and payer",
            "check current placement",
            "resume with exact permit",
            "verify exact successor"
        ],
    );
}

#[tokio::test]
async fn revive_dispatch_reads_fail_before_provider_effects() {
    let port = RecordResume {
        failure: Some("qualify stopped predecessor"),
        ..RecordResume::default()
    };
    assert_eq!(
        resume_retained(&port, "same home and image").await,
        Err("qualify stopped predecessor")
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        ["qualify permit presence", "qualify stopped predecessor"]
    );

    let port = RecordResume {
        failure: Some("read persisted dispatch"),
        ..RecordResume::default()
    };
    assert_eq!(
        resume_retained(&port, "same home and image").await,
        Err("read persisted dispatch")
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "qualify permit presence",
            "qualify stopped predecessor",
            "read persisted dispatch"
        ]
    );

    let port = RecordResume {
        dispatch: Some("new boot"),
        ..RecordResume::default()
    };
    assert_eq!(
        resume_retained(&port, "same home and image").await,
        Ok("new boot")
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "qualify permit presence",
            "qualify stopped predecessor",
            "read persisted dispatch",
            "inspect pinned boot",
            "verify exact successor"
        ]
    );
}

#[test]
fn revive_replay_requires_exact_inspected_runtime() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_inspection_matches, ReviveInspection,
    };

    let exact = ReviveInspection {
        handle: "retained",
        sandbox: "sbx_revive",
        generation: 8,
        running: true,
    };
    assert!(revive_inspection_matches(
        "retained",
        "retained",
        "sbx_revive",
        8,
        exact
    ));
    assert!(!revive_inspection_matches(
        "retained",
        "other",
        "sbx_revive",
        8,
        exact
    ));
    assert!(!revive_inspection_matches(
        "other",
        "retained",
        "sbx_revive",
        8,
        exact
    ));
    assert!(!revive_inspection_matches(
        "retained", "retained", "other", 8, exact
    ));
    assert!(!revive_inspection_matches(
        "retained",
        "retained",
        "sbx_revive",
        7,
        exact
    ));
    assert!(!revive_inspection_matches(
        "retained",
        "retained",
        "sbx_revive",
        8,
        ReviveInspection {
            running: false,
            ..exact
        },
    ));
}

#[test]
fn revive_replay_selects_status_only_after_inspection_matches() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_inspection_route, ReviveInspection, ReviveInspectionRoute,
    };

    let exact = ReviveInspection {
        handle: "retained",
        sandbox: "sbx_revive",
        generation: 8,
        running: true,
    };
    let status = String::from("embedded status");
    let allocation = status.as_ptr();
    let embedded =
        revive_inspection_route("retained", "retained", "sbx_revive", 8, Some((exact, Some(status))));
    let ReviveInspectionRoute::UseObserved(handle, observed) = embedded else {
        panic!("qualified inspection must use the status it received");
    };
    assert_eq!(observed, "embedded status");
    assert_eq!(observed.as_ptr(), allocation);
    assert_eq!(handle, "retained");
    assert_eq!(
        revive_inspection_route::<String>("retained", "retained", "sbx_revive", 8, None),
        ReviveInspectionRoute::Unobserved
    );
    assert_eq!(
        revive_inspection_route::<String>("retained", "retained", "sbx_revive", 8, Some((exact, None))),
        ReviveInspectionRoute::ReadStatus("retained")
    );
    for status in [Some(String::from("embedded status")), None] {
        assert_eq!(
            revive_inspection_route("retained", "other", "sbx_revive", 8, Some((exact, status))),
            ReviveInspectionRoute::Refuse
        );
    }
}

use cma_operation_runner::fenced_timeout::{
    revive::{stop_revive, ReviveRollbackPort},
    Confirmed,
};

struct RecordStop {
    calls: Mutex<Vec<&'static str>>,
    resume: Confirmed<Option<&'static str>>,
    fence_confirmed: bool,
    original_stopped: bool,
    replacement_stopped: Mutex<bool>,
    reserve: bool,
    placed: bool,
    stop_confirmed: bool,
}

impl RecordStop {
    fn record(&self, action: &'static str) {
        self.calls.lock().unwrap().push(action);
    }
}

impl ReviveRollbackPort for RecordStop {
    type Target = &'static str;
    type Permit = &'static str;
    type Error = &'static str;

    async fn read_resume_permit(&self) -> Result<Confirmed<Option<Self::Permit>>, Self::Error> {
        self.record("read retained Resume permit");
        Ok(self.resume)
    }

    async fn fence_resume(
        &self,
        original: &Self::Target,
        permit: Self::Permit,
    ) -> Result<bool, Self::Error> {
        assert_eq!((*original, permit), ("original", "retained Resume"));
        self.record("fence retained Resume");
        Ok(self.fence_confirmed)
    }

    async fn verify_suspended(&self, target: &Self::Target) -> Result<(), Self::Error> {
        let stopped = if *target == "original" {
            self.record("verify original");
            self.original_stopped
        } else {
            assert_eq!(*target, "replacement");
            self.record("verify replacement");
            *self.replacement_stopped.lock().unwrap()
        };
        if stopped {
            Ok(())
        } else {
            Err("compute absence unconfirmed")
        }
    }

    fn replacement(&self, original: &Self::Target) -> Self::Target {
        assert_eq!(*original, "original");
        self.record("construct exact replacement");
        "replacement"
    }

    async fn reserve_suspend(
        &self,
        replacement: &Self::Target,
    ) -> Result<Option<Self::Permit>, Self::Error> {
        assert_eq!(*replacement, "replacement");
        self.record("reserve rollback Suspend");
        Ok(self.reserve.then_some("replacement Suspend"))
    }

    fn check_rollback_placement(&self) -> Result<bool, Self::Error> {
        self.record("recheck placement");
        Ok(self.placed)
    }

    async fn stop_replacement(
        &self,
        replacement: &Self::Target,
        permit: Self::Permit,
    ) -> Result<(), Self::Error> {
        assert_eq!(
            (*replacement, permit),
            ("replacement", "replacement Suspend")
        );
        self.record("suspend replacement");
        *self.replacement_stopped.lock().unwrap() = self.stop_confirmed;
        Ok(())
    }
}

#[tokio::test]
async fn revive_rollback_requires_physical_absence() {
    let mut port = RecordStop {
        calls: Mutex::new(Vec::new()),
        resume: Confirmed::StaleFence,
        fence_confirmed: true,
        original_stopped: false,
        replacement_stopped: Mutex::new(false),
        reserve: true,
        placed: true,
        stop_confirmed: false,
    };
    assert_eq!(stop_revive(&port, "original").await, Ok(None));
    assert_eq!(
        std::mem::take(&mut *port.calls.lock().unwrap()),
        ["read retained Resume permit"],
    );

    port.resume = Confirmed::Replayed(None);
    assert_eq!(
        stop_revive(&port, "original").await,
        Err("compute absence unconfirmed"),
    );
    assert_eq!(
        std::mem::take(&mut *port.calls.lock().unwrap()),
        ["read retained Resume permit", "verify original"],
    );
    port.original_stopped = true;
    assert_eq!(stop_revive(&port, "original").await, Ok(Some("original")));
    assert_eq!(
        std::mem::take(&mut *port.calls.lock().unwrap()),
        ["read retained Resume permit", "verify original"],
    );

    port.resume = Confirmed::Replayed(Some("retained Resume"));
    port.original_stopped = false;
    port.placed = false;
    assert_eq!(stop_revive(&port, "original").await, Ok(None));
    assert_eq!(
        std::mem::take(&mut *port.calls.lock().unwrap()),
        [
            "read retained Resume permit",
            "fence retained Resume",
            "verify original",
            "construct exact replacement",
            "verify replacement",
            "reserve rollback Suspend",
            "recheck placement",
        ],
    );

    port.placed = true;
    assert_eq!(
        stop_revive(&port, "original").await,
        Err("compute absence unconfirmed"),
    );
    assert_eq!(
        &std::mem::take(&mut *port.calls.lock().unwrap())[6..],
        [
            "recheck placement",
            "suspend replacement",
            "verify replacement"
        ],
    );

    port.stop_confirmed = true;
    assert_eq!(
        stop_revive(&port, "original").await,
        Ok(Some("replacement"))
    );
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "read retained Resume permit",
            "fence retained Resume",
            "verify original",
            "construct exact replacement",
            "verify replacement",
            "reserve rollback Suspend",
            "recheck placement",
            "suspend replacement",
            "verify replacement",
        ],
    );
}

#[tokio::test]
async fn revive_rollback_refuses_before_later_provider_effects() {
    let mut port = RecordStop {
        calls: Mutex::new(Vec::new()),
        resume: Confirmed::Applied(Some("retained Resume")),
        fence_confirmed: false,
        original_stopped: false,
        replacement_stopped: Mutex::new(false),
        reserve: false,
        placed: true,
        stop_confirmed: false,
    };
    assert_eq!(stop_revive(&port, "original").await, Ok(None));
    assert_eq!(
        std::mem::take(&mut *port.calls.lock().unwrap()),
        ["read retained Resume permit", "fence retained Resume"],
    );

    port.fence_confirmed = true;
    assert_eq!(stop_revive(&port, "original").await, Ok(None));
    assert_eq!(
        std::mem::take(&mut *port.calls.lock().unwrap()),
        [
            "read retained Resume permit",
            "fence retained Resume",
            "verify original",
            "construct exact replacement",
            "verify replacement",
            "reserve rollback Suspend",
        ],
    );

    *port.replacement_stopped.lock().unwrap() = true;
    assert_eq!(stop_revive(&port, "original").await, Ok(Some("replacement")));
    assert_eq!(
        *port.calls.lock().unwrap(),
        [
            "read retained Resume permit",
            "fence retained Resume",
            "verify original",
            "construct exact replacement",
            "verify replacement",
        ],
    );
}

#[test]
fn revive_rollback_checks_the_actual_generation_and_restore() {
    use cma_operation_runner::fenced_timeout::{
        revive_rules::{revive_rollback_claim, ReviveRollbackClaim},
        OperationResource,
    };
    use cma_sandbox_domain::{
        lease::{MajorOpKind, OpExecPhase},
        status::SandboxStatus,
    };
    let claim = ReviveRollbackClaim {
        resource: &OperationResource::Sandbox,
        claimed_sandbox: "sbx_revive",
        observed_sandbox: "sbx_revive",
        kind: MajorOpKind::ReviveSandbox,
        phase: OpExecPhase::FencingRollback,
        status: SandboxStatus::Reviving,
        generation: 8,
        high_water: 8,
        operation: "revive-1",
        restore: None,
    };
    assert!(!revive_rollback_claim(ReviveRollbackClaim {
        generation: 7,
        ..claim
    }));
    assert!(!revive_rollback_claim(ReviveRollbackClaim {
        restore: Some(("older", false)),
        ..claim
    }));
    assert!(!revive_rollback_claim(ReviveRollbackClaim {
        restore: Some(("revive-1", true)),
        ..claim
    }));
    assert!(revive_rollback_claim(ReviveRollbackClaim {
        restore: Some(("older", true)),
        ..claim
    }));
    assert!(revive_rollback_claim(claim));
}

#[test]
fn revive_rollback_source_preserves_refusal_order() {
    use cma_operation_runner::fenced_timeout::{
        revive_rules::{select_revive_rollback_source, ReviveRollbackClaim, ReviveRollbackSourceDecision},
        OperationResource,
    };
    use cma_sandbox_domain::{lease::{MajorOpKind, OpExecPhase}, status::SandboxStatus};

    let claim = ReviveRollbackClaim {
        resource: &OperationResource::Sandbox,
        claimed_sandbox: "sandbox",
        observed_sandbox: "sandbox",
        kind: MajorOpKind::ReviveSandbox,
        phase: OpExecPhase::FencingRollback,
        status: SandboxStatus::Reviving,
        generation: 8,
        high_water: 8,
        operation: "revive",
        restore: None,
    };
    use ReviveRollbackSourceDecision::{MissingHome, MissingRuntime, Stop, Yield};
    assert_eq!(
        select_revive_rollback_source::<&str, &str>(
            ReviveRollbackClaim { generation: 7, ..claim }, None, None,
        ),
        Yield
    );
    assert_eq!(select_revive_rollback_source::<&str, &str>(claim, None, None), MissingRuntime);
    assert_eq!(select_revive_rollback_source::<&str, &str>(claim, Some("runtime"), None), MissingHome);
    assert_eq!(
        select_revive_rollback_source(claim, Some("runtime"), Some("home")),
        Stop { binding: "runtime", home: "home" }
    );
}

#[test]
fn rollback_publication_rechecks_the_exact_retained_parent() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_rollback_publication, ReviveRollbackBinding, ReviveRollbackParent,
        ReviveRollbackPublication::{AdvanceSource, KeepSource},
        ReviveRollbackSource,
    };
    use cma_sandbox_domain::status::SandboxStatus;

    let binding = ReviveRollbackBinding {
        runtime_id: "original-runtime",
        image: "image:original",
        boot: Some("original-boot"),
        generation: Some(7),
        bound_at: "2030-01-01T00:00:00Z",
    };
    let parent = ReviveRollbackParent {
        status: SandboxStatus::Reviving,
        runtime_bound: false,
        updated_at: Some(20),
        binding: Some(binding),
        home: Some("original-home"),
    };
    let source = ReviveRollbackSource {
        binding,
        home: "original-home",
        stopped_generation: 7,
        attempt_generation: 9,
    };

    assert_eq!(
        revive_rollback_publication(parent, source, Some(20)),
        Some(KeepSource)
    );
    let replacement = ReviveRollbackSource {
        stopped_generation: 9,
        ..source
    };
    assert_eq!(
        revive_rollback_publication(parent, replacement, Some(20)),
        Some(AdvanceSource(9))
    );
    let foreign = ReviveRollbackSource {
        stopped_generation: 8,
        ..source
    };
    assert_eq!(revive_rollback_publication(parent, foreign, Some(21)), None);
    assert_eq!(revive_rollback_publication(parent, source, Some(19)), None);
    assert_eq!(revive_rollback_publication(parent, source, None), None);

    for different in [
        ReviveRollbackBinding {
            runtime_id: "other-runtime",
            ..binding
        },
        ReviveRollbackBinding {
            image: "image:other",
            ..binding
        },
        ReviveRollbackBinding {
            boot: None,
            ..binding
        },
        ReviveRollbackBinding {
            generation: Some(6),
            ..binding
        },
        ReviveRollbackBinding {
            bound_at: "2030-01-01T00:00:01Z",
            ..binding
        },
    ] {
        let changed = ReviveRollbackParent {
            binding: Some(different),
            ..parent
        };
        assert_eq!(revive_rollback_publication(changed, source, Some(20)), None);
    }
    for changed in [
        ReviveRollbackParent {
            status: SandboxStatus::Retiring,
            ..parent
        },
        ReviveRollbackParent {
            runtime_bound: true,
            ..parent
        },
        ReviveRollbackParent {
            updated_at: None,
            ..parent
        },
        ReviveRollbackParent {
            binding: None,
            ..parent
        },
        ReviveRollbackParent {
            home: Some("other-home"),
            ..parent
        },
    ] {
        assert_eq!(revive_rollback_publication(changed, source, Some(20)), None);
    }
}

#[tokio::test]
async fn revive_sends_only_the_confirmed_reopen() {
    use cma_operation_runner::fenced_timeout::revive::dispatch_revive_reopen;

    for confirmation in [
        Ok(Confirmed::Applied(())),
        Ok(Confirmed::Replayed(())),
        Ok(Confirmed::StaleFence),
        Ok(Confirmed::Superseded),
        Err("store unavailable"),
    ] {
        for receiver in [Ok("exact receipt"), Err("receiver lost")] {
            let calls = Mutex::new(Vec::new());
            let batch = ("replacement boot", ["original conversation"], ["tombstone"]);
            let result = dispatch_revive_reopen(
                batch,
                async |pin| {
                    assert_eq!(*pin, batch);
                    calls.lock().unwrap().push("finish durable dispatch");
                    confirmation
                },
                async |request| {
                    assert_eq!(request, batch);
                    assert_eq!(*calls.lock().unwrap(), ["finish durable dispatch"]);
                    calls.lock().unwrap().push("check and send to receiver");
                    receiver
                },
            )
            .await;
            let calls = calls.into_inner().unwrap();
            match confirmation {
                Ok(Confirmed::Applied(()) | Confirmed::Replayed(())) => {
                    assert_eq!(result, receiver.map(Some));
                    assert_eq!(
                        calls,
                        ["finish durable dispatch", "check and send to receiver"]
                    );
                }
                Ok(Confirmed::StaleFence | Confirmed::Superseded) => {
                    assert_eq!(result, Ok(None));
                    assert_eq!(calls, ["finish durable dispatch"]);
                }
                Err(error) => {
                    assert_eq!(result, Err(error));
                    assert_eq!(calls, ["finish durable dispatch"]);
                }
            }
        }
    }
}

#[test]
fn revive_requires_both_the_original_credential_and_its_renewal() {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_publication_credential_matches;

    let original = ("source", "connection");
    let check = |stored, renewal, dispatched| {
        revive_publication_credential_matches(stored, &original, renewal, dispatched, |a, b| a == b)
    };
    assert!(check(&original, None, None));
    assert!(check(&original, Some(7), Some(7)));
    assert!(!check(&("other", "connection"), Some(7), Some(7)));
    assert!(!check(&("source", "other"), None, None));
    assert!(!check(&original, Some(7), Some(8)));
    assert!(!check(&original, None, Some(7)));
    assert!(!check(&original, Some(7), None));
}

#[test]
fn revive_publication_requires_the_exact_credential_renewal() {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_renewal_matches;

    assert!(revive_renewal_matches(None, None));
    assert!(revive_renewal_matches(Some(u64::MAX), Some(u64::MAX)));
    assert!(!revive_renewal_matches(Some(7), None));
    assert!(!revive_renewal_matches(None, Some(7)));
    assert!(!revive_renewal_matches(Some(7), Some(8)));
    assert!(!revive_renewal_matches(Some(8), Some(7)));
}

#[tokio::test]
async fn revive_checks_followup_after_confirmed_publication() {
    use cma_operation_runner::fenced_timeout::revive::publish_revive_reopen;

    for (observation, follows) in [
        (Ok((Confirmed::Applied(()), Some(true))), true),
        (Ok((Confirmed::Applied(()), Some(false))), false),
        (Ok((Confirmed::Replayed(()), None)), true),
        (Ok((Confirmed::StaleFence, Some(true))), false),
        (Ok((Confirmed::Superseded, None)), false),
        (Err("publication failed"), false),
    ] {
        let calls = Mutex::new(Vec::new());
        let result = publish_revive_reopen(
            async {
                calls.lock().unwrap().push("finish publication");
                observation
            },
            async || {
                assert_eq!(*calls.lock().unwrap(), ["finish publication"]);
                calls.lock().unwrap().push("check committed update");
            },
        )
        .await;
        assert_eq!(result, observation.map(|(confirmed, _)| confirmed));
        let expected: &[&str] = if follows {
            &["finish publication", "check committed update"]
        } else {
            &["finish publication"]
        };
        assert_eq!(calls.into_inner().unwrap(), expected);
    }
}

#[test]
fn revive_samples_custody_before_reserving_the_predecessor_stop() {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_predecessor_reservation_boot;
    use cma_sandbox_domain::lease::MajorOpKind::{PauseSandbox, ReviveSandbox};
    use std::cell::Cell;

    let visits = Cell::new(0);
    let reserve = |kind, operation: &[u8], boot, live| {
        revive_predecessor_reservation_boot(kind, b"original", operation, 7, boot, || {
            visits.set(visits.get() + 1);
            live
        })
    };
    assert_eq!(reserve(PauseSandbox, b"runtime-loss:original:7", Some("boot"), true), None);
    assert_eq!(reserve(ReviveSandbox, b"runtime-loss:foreign:7", Some("boot"), true), None);
    assert_eq!(reserve(ReviveSandbox, b"runtime-loss:original:8", Some("boot"), true), None);
    assert_eq!(visits.get(), 0);
    assert_eq!(reserve(ReviveSandbox, b"runtime-loss:original:7", Some("boot"), false), None);
    assert_eq!(visits.get(), 1);
    assert_eq!(reserve(ReviveSandbox, b"runtime-loss:original:7", None, true), None);
    assert_eq!(visits.get(), 2);
    assert_eq!(reserve(ReviveSandbox, b"runtime-loss:original:7", Some("boot"), true), Some("boot"));
    assert_eq!(visits.get(), 3);
}

#[test]
fn revive_predecessor_permit_must_name_the_retained_controller() {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_predecessor_controller_matches;

    assert!(revive_predecessor_controller_matches("controller", "controller"));
    assert!(!revive_predecessor_controller_matches("controller", "controller-2"));
    assert!(!revive_predecessor_controller_matches("controller-2", "controller"));
    assert!(!revive_predecessor_controller_matches("controller", ""));
}

#[test]
fn revive_publication_refuses_a_foreign_agent_after_a_matching_one() {
    use cma_operation_runner::fenced_timeout::revive_rules::revive_roster_parent_matches;

    let exact = ("sandbox", "owner");
    assert!(revive_roster_parent_matches(exact, &[]));
    assert!(revive_roster_parent_matches(exact, &[exact, exact]));
    assert!(!revive_roster_parent_matches(exact, &[exact, ("foreign", "owner")]));
    assert!(!revive_roster_parent_matches(exact, &[exact, ("sandbox", "foreign")]));
}

#[test]
fn revive_credential_selection_preserves_issue_and_reuse() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        revive_credential_input, ReviveCredentialInput,
    };

    assert_eq!(
        revive_credential_input(Some(u64::MAX), Some("issuer"), Some("authority"), true),
        ReviveCredentialInput::Issue { manager: "issuer", generation: u64::MAX }
    );
    assert_eq!(
        revive_credential_input(Some(8), None::<&str>, Some("authority"), false),
        ReviveCredentialInput::Refuse
    );
    assert_eq!(
        revive_credential_input(None, Some("issuer"), Some("authority"), false),
        ReviveCredentialInput::Reuse("authority")
    );
    assert_eq!(
        revive_credential_input(None, Some("issuer"), Some("authority"), true),
        ReviveCredentialInput::Refuse
    );
    assert_eq!(
        revive_credential_input(None, Some("issuer"), None::<&str>, false),
        ReviveCredentialInput::Refuse
    );
}

#[test]
fn retained_reopen_initial_claim_requires_live_attempt_and_receiver() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_reopen_live_claim, RetainedReopenAttempt, RetainedReopenClaim, ReviveReceiverIdentity,
    };
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};

    let mut lease = ActiveOpLease::successor(
        None, "reopen".into(), MajorOpKind::UpdateSandboxImage, "member".into(), 1,
    ).unwrap();
    lease.phase = OpExecPhase::FencingRollback;
    lease.deadline_at_ms = 10;
    lease.lease_until_ms = 20;
    let boot = "ab".repeat(16);
    let home = "a".repeat(43);
    let receiver = ReviveReceiverIdentity { sandbox: "sandbox", generation: 8, home: &home, boot: &boot };
    let rollback = RetainedReopenClaim { lease: &lease, owner_epoch: 3, attempt: RetainedReopenAttempt::UpdateRollback(15) };
    let longer = RetainedReopenClaim { attempt: RetainedReopenAttempt::UpdateRollback(21), ..rollback };
    assert!(retained_reopen_live_claim(rollback, receiver, 14));
    assert!(!retained_reopen_live_claim(rollback, receiver, 15));
    assert!(!retained_reopen_live_claim(longer, receiver, 20));
    for wrong in [
        ReviveReceiverIdentity { sandbox: "", ..receiver },
        ReviveReceiverIdentity { generation: 0, ..receiver },
        ReviveReceiverIdentity { home: "wrong", ..receiver },
        ReviveReceiverIdentity { boot: "ab", ..receiver },
        ReviveReceiverIdentity { boot: "ABABABABABABABABABABABABABABABAB", ..receiver },
    ] {
        assert!(!retained_reopen_live_claim(rollback, wrong, 14));
    }
    for wrong in [
        RetainedReopenClaim { owner_epoch: 0, ..rollback },
        RetainedReopenClaim { attempt: RetainedReopenAttempt::Revive, ..rollback },
        RetainedReopenClaim { attempt: RetainedReopenAttempt::UpdateTarget, ..rollback },
    ] {
        assert!(!retained_reopen_live_claim(wrong, receiver, 14));
    }
}

#[test]
fn reopen_construction_keeps_original_key_and_current_fence() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_reopen_construction, ReopenConstruction, ReopenConstructionStep,
        RetainedReopenAttempt, RetainedReopenClaim, ReviveReceiverIdentity,
    };
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    let lease = ActiveOpLease::successor(
        None,
        "op".into(),
        MajorOpKind::ReviveSandbox,
        "member".into(),
        1,
    )
    .unwrap();
    let claim = RetainedReopenClaim {
        lease: &lease,
        owner_epoch: 1,
        attempt: RetainedReopenAttempt::Revive,
    };
    let boot = "b".repeat(32);
    let home = "a".repeat(43);
    let receiver = ReviveReceiverIdentity {
        sandbox: "sandbox",
        generation: 7,
        home: &home,
        boot: &boot,
    };
    use ReopenConstruction::*;
    use ReopenConstructionStep::*;
    for (input, expected) in [
        (Claim(claim, receiver, 2), DeriveKey),
        (Claim(claim, receiver, lease.lease_until_ms), InvalidClaim),
        (
            Key(1, Some("origin"), "origin", 7),
            ReadRoster {
                key: "origin",
                write_fence: 7,
                originating_fence: 1,
            },
        ),
        (Key(0, Some("origin"), "origin", 7), ChangedOrigin),
        (Key(1, None, "origin", 7), ChangedOrigin),
        (Key(1, Some("other"), "origin", 7), ChangedOrigin),
        (Tombstones(Ok(42u64)), Build(42)),
        (Tombstones(Err(5u8)), InvalidTombstones(5)),
    ] {
        assert_eq!(retained_reopen_construction(input), expected);
    }
}

#[test]
fn reopen_roster_keeps_every_agent_and_plan_in_order() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_reopen_roster, ReopenRosterRow, ReviveParticipant,
    };
    use cma_sandbox_domain::status::AgentStatus;
    let first = ReviveParticipant {
        id: "a",
        owner: "owner",
        workspace: "workspace",
        worktree: "tree",
        revision: 4,
        conversation: Some("conversation"),
        sequence: 2,
        generation: Some(1),
    };
    let second = ReviveParticipant {
        id: "b",
        sequence: 7,
        ..first
    };
    let a = ReopenRosterRow {
        parent: "sandbox",
        status: AgentStatus::Paused,
        position: first,
        planned: ("a", "conversation"),
        agent: 2u64,
        plan: 3u64,
    };
    let b = ReopenRosterRow {
        position: second,
        planned: ("b", "conversation"),
        agent: 5u64,
        plan: 6u64,
        ..a
    };
    let mut rows = [("b", b), ("a", a)];
    assert!(retained_reopen_roster("sandbox", &mut rows));
    assert_eq!(
        (
            rows[0].0,
            rows[0].1.agent,
            rows[0].1.plan,
            rows[0].1.position.sequence
        ),
        ("a", 2, 3, 2)
    );
    assert_eq!(
        (
            rows[1].0,
            rows[1].1.agent,
            rows[1].1.plan,
            rows[1].1.position.sequence
        ),
        ("b", 5, 6, 7)
    );
    assert!(!retained_reopen_roster(
        "sandbox",
        &mut [("a", a), ("a", a)]
    ));
    for wrong in [
        ReopenRosterRow {
            planned: ("a", "conversation"),
            ..b
        },
        ReopenRosterRow {
            parent: "foreign",
            ..b
        },
        ReopenRosterRow {
            status: AgentStatus::Ready,
            ..b
        },
        ReopenRosterRow {
            planned: ("b", "other"),
            ..b
        },
    ] {
        assert!(!retained_reopen_roster(
            "sandbox",
            &mut [("a", a), ("b", wrong)]
        ));
    }
    assert!(!retained_reopen_roster("sandbox", &mut [("b", a)]));
}

#[test]
fn reopen_tombstones_keep_distinct_incarnations_of_one_directory() {
    use cma_operation_runner::fenced_timeout::revive_rules::retained_reopen_tombstones;
    let entries = [
        ("/", "a", "home"),
        ("/", "a", "home"),
        ("/", "b", "home"),
        ("/new", "b", "home"),
    ];
    assert_eq!(
        retained_reopen_tombstones("home", &entries),
        Some(vec![0, 2, 3])
    );
    assert_eq!(retained_reopen_tombstones("home", &[]), Some(Vec::new()));
    for invalid in [
        ("/", "b", "other"),
        ("/", "", "home"),
        ("a", "a", "home"),
        ("", "a", "home"),
    ] {
        assert_eq!(
            retained_reopen_tombstones("home", &[entries[0], invalid]),
            None
        );
    }
}

#[test]
fn reopen_verification_preserves_custody_and_wire_refusals() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_reopen_verify, ReopenVerification, ReopenVerificationStep, RetainedReopenAttempt,
        RetainedReopenClaim, RetainedReopenRefusal, ReviveReceiverIdentity,
    };
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    let lease = ActiveOpLease::successor(
        None,
        "op".into(),
        MajorOpKind::ReviveSandbox,
        "member".into(),
        1,
    )
    .unwrap();
    let claim = RetainedReopenClaim {
        lease: &lease,
        owner_epoch: 3,
        attempt: RetainedReopenAttempt::Revive,
    };
    let receiver = ReviveReceiverIdentity {
        sandbox: "s",
        generation: 8,
        home: "home",
        boot: "boot",
    };
    let newer = lease.take_over("other".into(), 2).unwrap();
    let stale = RetainedReopenClaim {
        lease: &newer,
        ..claim
    };
    let custody = |observed, now_ms, recorded| ReopenVerification::<u8>::Custody {
        admitted: claim,
        observed,
        now_ms,
        identity: ((1, receiver), recorded),
    };
    assert_eq!(
        retained_reopen_verify(custody(claim, 2, Some((1, receiver)))),
        ReopenVerificationStep::CheckReceipt
    );
    assert_eq!(
        retained_reopen_verify(custody(claim, 2, None)),
        ReopenVerificationStep::Custody(RetainedReopenRefusal::LostAuthority)
    );
    assert_eq!(
        retained_reopen_verify(custody(stale, i64::MAX, None)),
        ReopenVerificationStep::Custody(RetainedReopenRefusal::StaleFence(newer.op_fence))
    );
    assert_eq!(
        retained_reopen_verify::<u8>(ReopenVerification::Receipt(Ok(()))),
        ReopenVerificationStep::Pair
    );
    assert_eq!(
        retained_reopen_verify(ReopenVerification::Receipt(Err(17u8))),
        ReopenVerificationStep::Receipt(17u8)
    );
}

#[test]
fn reopen_pairs_preserve_every_position_and_outcome() {
    use cma_operation_runner::fenced_timeout::revive_rules::retained_reopen_pairs;
    let positions = [3u64, 5];
    let receipts = [7u64, 9];
    assert_eq!(
        retained_reopen_pairs(&positions, &receipts),
        vec![(&3, &7), (&5, &9)]
    );
    assert_eq!(
        retained_reopen_pairs(&positions, &receipts[..1]),
        vec![(&3, &7)]
    );
    assert_eq!(
        retained_reopen_pairs(&positions[..1], &receipts),
        vec![(&3, &7)]
    );
    assert!(retained_reopen_pairs(&positions, &receipts[..0]).is_empty());
    assert!(retained_reopen_pairs(&positions[..0], &receipts).is_empty());
}

#[test]
fn reopen_paused_roster_keeps_only_paused_agents_in_order() {
    use cma_operation_runner::fenced_timeout::revive_rules::retained_reopen_paused;
    use cma_sandbox_domain::status::AgentStatus::{Failed, Paused, Ready};
    assert_eq!(
        retained_reopen_paused(&[Paused, Ready, Failed, Paused]),
        [0, 3]
    );
    assert!(retained_reopen_paused(&[Ready, Failed]).is_empty());
    assert!(retained_reopen_paused(&[]).is_empty());
}

#[test]
fn reopen_publication_checks_handle_receipt_and_entire_roster() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_reopen_publication, ReopenPublication, ReopenPublicationStep, ReviveParticipant,
    };
    let original = ReviveParticipant {
        id: "one",
        owner: "owner",
        workspace: "workspace",
        worktree: "tree",
        revision: 4,
        conversation: Some("conversation"),
        sequence: 2,
        generation: Some(1),
    };
    let matched = (original, Some(("sandbox", original)));
    let missing = (original, None);
    let advanced = (
        original,
        Some((
            "sandbox",
            ReviveParticipant {
                sequence: 3,
                ..original
            },
        )),
    );
    use ReopenPublication::*;
    use ReopenPublicationStep::*;
    let check = |input| retained_reopen_publication::<u64, u8>(input);
    assert_eq!(check(Handle("runtime", "runtime")), Verify);
    assert_eq!(check(Handle("runtime", "other")), ChangedHandle);
    assert_eq!(check(Verified(Err(7))), InvalidReceipt(7));
    assert_eq!(check(Verified(Ok(12))), CheckRoster(12));
    for (count, positions, expected) in [
        (1, &[matched][..], Publish(12)),
        (0, &[], Publish(12)),
        (2, &[matched], ChangedRoster),
        (2, &[matched, missing], ChangedRoster),
        (2, &[matched, advanced], ChangedRoster),
    ] {
        assert_eq!(
            check(Roster {
                sandbox: "sandbox",
                paused_count: count,
                positions,
                material: 12
            }),
            expected
        );
    }
}

#[test]
fn reopen_admission_keeps_confirmation_stop_and_send_in_order() {
    use cma_operation_runner::fenced_timeout::{
        revive_rules::{retained_reopen_admission, ReopenAdmission::*, ReopenAdmissionStep::*},
    };
    let check = retained_reopen_admission::<u8, u16, u32, u64>;
    assert_eq!(check(Receiver(Ok(1))), Encode(1));
    assert_eq!(check(Receiver(Err(2))), Refused(2));
    assert_eq!(check(Payload(Ok(3))), Confirm(3));
    assert_eq!(check(Payload(Err(4))), Refused(4));
    assert_eq!(check(Durable(Confirmed::Applied(()))), Stop);
    assert_eq!(check(Durable(Confirmed::Replayed(()))), Stop);
    assert_eq!(check(Durable(Confirmed::StaleFence)), Lost);
    assert_eq!(check(Durable(Confirmed::Superseded)), Lost);
    assert_eq!(check(Stopped(Err(5))), Refused(5));
    assert_eq!(check(Stopped(Ok(()))), Send);
    assert_eq!(check(Finished(None)), Lost);
    assert_eq!(check(Finished(Some(6))), Complete(6));
}

#[test]
fn reopen_delivery_preserves_preparation_and_receiver_refusals() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_reopen_delivery, ReopenDelivery::*, ReopenDeliveryStep::*,
    };
    let check = retained_reopen_delivery::<u8, u16, u32>;
    assert_eq!(check(Prepared(Ok(Some(1)))), Run(1));
    assert_eq!(check(Prepared(Ok(None))), Direct);
    assert_eq!(check(Prepared(Err(2))), Refused(2));
    assert_eq!(check(Completed(None)), Lost);
    assert_eq!(check(Completed(Some(3))), Complete(3));
    assert_eq!(check(Confirmed(Err(4))), Refused(4));
    assert_eq!(check(Confirmed(Ok(None))), Lost);
    assert_eq!(check(Confirmed(Ok(Some(Err(5))))), Refused(5));
    assert_eq!(check(Confirmed(Ok(Some(Ok(6))))), Return(6));
}

#[test]
fn reopen_send_checks_dispatch_receipt_and_status_in_order() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_reopen_send, ReopenSend::*, ReopenSendStep::*,
    };
    let check = retained_reopen_send::<u8, u16, u32, u64, i32>;
    assert_eq!(check(Encoded(Ok(1))), Compare(1));
    assert_eq!(check(Encoded(Err(2))), Refused(2));
    let admitted = ("runtime", "digest");
    assert_eq!(check(Dispatch(admitted, admitted)), ReadReceiver);
    assert_eq!(check(Dispatch(("other", "digest"), admitted)), ChangedDispatch);
    assert_eq!(check(Dispatch(("runtime", "other"), admitted)), ChangedDispatch);
    assert_eq!(check(Receiver(None)), MissingReceiver);
    assert_eq!(check(Receiver(Some(3))), Transmit(3));
    assert_eq!(check(Transmitted(Err(4))), Refused(4));
    assert_eq!(check(Transmitted(Ok(11))), CheckReceipt(11));
    assert_eq!(check(Receipt(Err(5))), Refused(5));
    assert_eq!(check(Receipt(Ok(None))), Fetch);
    assert_eq!(check(Receipt(Ok(Some(6)))), Observe(6));
    assert_eq!(check(Fetched(Err(7))), Refused(7));
    assert_eq!(check(Fetched(Ok(8))), UseFetched(8));
    assert_eq!(check(Validated(Err(9))), Refused(9));
    assert_eq!(check(Validated(Ok(10))), Complete(10));
}

#[test]
fn reopen_agent_postimage_preserves_transition_sequence_and_validation() {
    use cma_operation_runner::fenced_timeout::revive_rules::{
        retained_reopen_agent_postimage, ReopenAgentPostimage::*, ReopenAgentPostimageStep::*,
        ReviveAgentPublicationState,
    };
    use cma_sandbox_domain::status::AgentStatus::{Failed, Paused, Ready};
    let check = retained_reopen_agent_postimage::<u8, u16, u32, u64, i32>;
    let current = 1;
    let state = ReviveAgentPublicationState {
        status: Paused,
        active_turn: None,
        has_turn_timeout: false,
        generation: Some(7),
        revision: 11,
        sequence: 13,
    };
    let selected = |row, outcome| Selected {
        current: row,
        generation: 9,
        outcome,
        at: "time",
    };
    assert_eq!(check(selected(None, Ok(2))), Conflict);
    assert_eq!(check(selected(Some((&current, state)), Ok(2))), Open {
        current: &current,
        expected_revision: 11,
        at: "time",
        receipt: 2,
        generation: 9,
        sequence: Some(15),
        from: Paused,
        to: Ready,
    });
    assert_eq!(check(selected(Some((&current, state)), Err(3))), Fail {
        current: &current,
        expected_revision: 11,
        at: "time",
        receipt: 3,
        revision: 12,
        sequence: Some(14),
        from: Paused,
        to: Failed,
    });
    let exhausted = ReviveAgentPublicationState { revision: u64::MAX, ..state };
    assert_eq!(check(selected(Some((&current, exhausted)), Err(3))), Conflict);
    assert_eq!(check(Applied(Err(4), None)), Model(4));
    assert_eq!(check(Applied(Ok(5), None)), SequenceConflict);
    assert_eq!(check(Applied(Ok(5), Some(15))), SetSequence(5, 15));
    assert_eq!(check(Validated(Err(6), 7)), Model(6));
    assert_eq!(check(Validated(Ok(()), 7)), Publish(7));
}

#[test]
fn reopen_paused_lookup_uses_last_entry_and_counts_each_id_once() {
    use cma_operation_runner::fenced_timeout::revive_rules::retained_reopen_paused_lookup;
    let rows = ["a", "b", "a", "c", "b"];
    assert_eq!(
        retained_reopen_paused_lookup(&rows, &["b", "missing", "a", "b", "c"]),
        (3, vec![Some(4), None, Some(2), Some(4), Some(3)]),
    );
    assert_eq!(retained_reopen_paused_lookup(&rows, &[]), (3, vec![]));
    assert_eq!(retained_reopen_paused_lookup(&[], &["a"]), (0, vec![None]));
    assert_eq!(retained_reopen_paused_lookup(&["a", "a"], &["a"]), (1, vec![Some(1)]));
    assert_eq!(retained_reopen_paused_lookup(&[], &[]), (0, vec![]));
}

#[test]
fn reopen_origin_keeps_the_original_fence_and_refuses_zero() {
    use cma_operation_runner::fenced_timeout::revive_rules::retained_reopen_origin;
    assert_eq!(retained_reopen_origin(0), None);
    assert_eq!(retained_reopen_origin(1), Some(1));
    assert_eq!(retained_reopen_origin(7), Some(7));
    assert_eq!(retained_reopen_origin(u64::MAX), Some(u64::MAX));
}
