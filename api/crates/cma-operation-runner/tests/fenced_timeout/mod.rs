use cma_operation_runner::fenced_timeout::*;

mod driver;
mod image_recovery;
mod prepared_create;
mod retained_pause;
mod retained_revive;
mod startup_open_ready;

#[test]
fn agent_reply_must_name_the_exact_pinned_fence() {
    use cma_runtime_wire::fenced::FencedReceipt;

    let target = QuiescenceTarget::AgentSlot {
        runtime_id: "runtime".into(),
        boot_id: "boot".into(),
        slot: "agent".into(),
        authority_fence: 9,
    };
    for (fence, expected) in [(8, None), (9, Some("agent")), (10, None), (u64::MAX, None)] {
        let reply = FencedReceipt::<_, ()>::new(fence, ());
        assert_eq!(agent_reply_slot(&target, reply.reply_evidence()), expected);
    }
    let other = QuiescenceTarget::RetainedRuntime {
        runtime_id: "runtime".into(),
        boot_id: "boot".into(),
        home_identity: "home".into(),
    };
    let reply = FencedReceipt::<_, ()>::new(9, ());
    assert_eq!(agent_reply_slot(&other, reply.reply_evidence()), None);
}

#[test]
fn purge_reply_must_acknowledge_the_dispatched_fence() {
    use cma_runtime_wire::fenced::{FencedReceipt, FencedRequest};

    let request = FencedRequest::<_, (), ()>::new(9, "purge");
    for (fence, matches) in [(8, false), (9, true), (10, false), (u64::MAX, false)] {
        let reply = FencedReceipt::<_, ()>::new(fence, "receipt");
        assert_eq!(
            reply_acknowledges_request_fence(request.request_identity(), reply.reply_evidence()),
            matches,
        );
    }
}

#[test]
fn startup_notice_reply_requires_the_dispatched_open_key_and_fence() {
    use cma_runtime_wire::fenced::{FencedReceipt, FencedRequest};
    use cma_runtime_wire::wire::v4::{
        OpenAgentSignInNotice, ReadOpenAgentNoticePayload, ReadOpenAgentNoticeReceipt,
    };
    use cma_runtime_wire::AgentSlot;

    let request = FencedRequest::<_, (), ()>::new(
        9,
        ReadOpenAgentNoticePayload {
            rt_op_id: "open".into(),
            slot: AgentSlot::new("agent"),
        },
    );
    for (fence, key, valid) in [
        (8, "open", false),
        (9, "open", true),
        (10, "open", false),
        (9, "foreign", false),
    ] {
        let reply = FencedReceipt::<_, ()>::new(
            fence,
            ReadOpenAgentNoticeReceipt {
                rt_op_id: key.into(),
                notice: None,
            },
        );
        assert_eq!(
            startup_notice_reply_matches(request.request_identity(), reply.reply_evidence()),
            valid
        );
    }
    let exact = FencedReceipt::<_, ()>::new(
        9,
        ReadOpenAgentNoticeReceipt {
            rt_op_id: "open".into(),
            notice: Some(OpenAgentSignInNotice {
                url: "https://login.example.test/device".into(),
                code: None,
                message: None,
            }),
        },
    );
    assert!(startup_notice_reply_matches(
        request.request_identity(),
        exact.reply_evidence()
    ));
}

#[test]
fn startup_notice_read_selects_only_the_exact_notice() {
    use cma_runtime_wire::fenced::{FencedReceipt, FencedRequest};
    use cma_runtime_wire::wire::v4::{
        OpenAgentSignInNotice, ReadOpenAgentNoticePayload, ReadOpenAgentNoticeReceipt,
    };
    use cma_runtime_wire::AgentSlot;

    let request = FencedRequest::<_, (), ()>::new(
        9,
        ReadOpenAgentNoticePayload {
            rt_op_id: "open".into(),
            slot: AgentSlot::new("agent"),
        },
    );
    let notice = OpenAgentSignInNotice {
        url: "https://login.example.test/device".into(),
        code: Some("sign-in code".into()),
        message: Some("original notice message".into()),
    };
    let cases = [
        (9, "open", None, StartupNoticeRead::Pending),
        (
            9,
            "open",
            Some(notice.clone()),
            StartupNoticeRead::Publish(notice.clone()),
        ),
        (8, "open", None, StartupNoticeRead::InvalidReply),
        (10, "open", Some(notice.clone()), StartupNoticeRead::InvalidReply),
        (9, "foreign", Some(notice), StartupNoticeRead::InvalidReply),
    ];
    for (fence, key, notice, expected) in cases {
        let reply = FencedReceipt::<_, ()>::new(
            fence,
            ReadOpenAgentNoticeReceipt {
                rt_op_id: key.into(),
                notice,
            },
        );
        assert_eq!(
            startup_notice_read(request.request_identity(), reply),
            expected
        );
    }
}

#[test]
fn startup_custody_plan_distinguishes_new_and_resumed_rollback() {
    use cma_sandbox_domain::lease::OpExecPhase;

    assert_eq!(
        startup_custody_plan(OpExecPhase::Executing),
        StartupCustodyPlan {
            read: StartupCustodyRead::Recovery,
            reject_missing_lineage: true,
            refresh_watch_on_rollback: true,
        },
    );
    assert_eq!(
        startup_custody_plan(OpExecPhase::FencingRollback),
        StartupCustodyPlan {
            read: StartupCustodyRead::ConfirmedRollback,
            reject_missing_lineage: false,
            refresh_watch_on_rollback: false,
        },
    );
}

#[test]
fn startup_custody_only_rejects_missing_execution_lineage() {
    use cma_sandbox_domain::lease::OpExecPhase;

    let lease = String::from("original startup lease");
    for (phase, missing) in [
        (OpExecPhase::Executing, StartupCustodyDisposition::CheckMissingLineage),
        (OpExecPhase::FencingRollback, StartupCustodyDisposition::StaleFence),
    ] {
        assert_eq!(
            startup_custody_disposition(phase, Some(&lease)),
            StartupCustodyDisposition::Track(&lease),
        );
        assert_eq!(startup_custody_disposition(phase, None::<&String>), missing);
    }
    assert_eq!(startup_lineage_rejection_outcome(false), Outcome::StaleFence);
    assert_eq!(startup_lineage_rejection_outcome(true), Outcome::Published);
}

#[test]
fn startup_rollback_requires_a_successfully_tracked_watch() {
    let watch = String::from("original rollback watch");
    assert_eq!(startup_rollback_watch(Some(Ok::<_, &str>(watch.clone()))), Ok(watch));
    assert_eq!(startup_rollback_watch::<String, &str>(None), Err(Outcome::StaleFence));
    assert_eq!(
        startup_rollback_watch(Some(Err::<String, _>("watch registration refused"))),
        Err(Outcome::StaleFence),
    );
}

#[test]
fn startup_watch_uses_rollback_and_respects_stop() {
    let executing = String::from("executing watch");
    let rollback = String::from("rollback watch");
    assert!(std::ptr::eq(startup_active_watch(&executing, None), &executing));
    assert!(std::ptr::eq(
        startup_active_watch(&executing, Some(&rollback)),
        &rollback,
    ));
    assert!(startup_watch_allows_effect(None::<Outcome>, true));
    assert!(!startup_watch_allows_effect(None::<Outcome>, false));
    for live in [true, false] {
        assert!(!startup_watch_allows_effect(Some(Outcome::StaleFence), live));
    }
}

#[test]
fn start_agent_deadline_reserves_inline_rollback() {
    use cma_sandbox_domain::lease::MajorOpKind;

    assert_eq!(START_AGENT_ROLLBACK_HEADROOM_MS, 3_000);
    let start = effect_deadline(MajorOpKind::StartAgent, 10_000);
    assert_eq!(start, 7_000);
    let restart = effect_deadline(MajorOpKind::RestartAgent, 10_000);
    assert_eq!(restart, 10_000);
    assert_eq!(effect_deadline(MajorOpKind::StartAgent, i64::MIN + 2_999), i64::MIN);
    assert_eq!(effect_deadline(MajorOpKind::StartAgent, i64::MIN + 3_001), i64::MIN + 1);
    for (deadline, action) in [(start, PhaseBAction::Deadline), (restart, PhaseBAction::Publish(7))] {
        assert_eq!(phase_b_action::<u8, u16, u32>(Some(Ok(7)), 8_000, deadline, Some(1)), action);
    }
}

#[test]
fn phase_b_timer_uses_only_positive_signed_budget() {
    assert_eq!(phase_b_budget_ms(6_999, 7_000), Some(1));
    assert_eq!(phase_b_budget_ms(7_000, 7_000), None);
    assert_eq!(phase_b_budget_ms(7_001, 7_000), None);
    assert_eq!(phase_b_budget_ms(i64::MIN, i64::MAX), Some(i64::MAX as u64));
    assert_eq!(phase_b_budget_ms(i64::MAX, i64::MIN), None);
}

#[test]
fn wall_budget_ends_at_equality() {
    assert!(wall_budget_open(9, 10));
    assert!(!wall_budget_open(10, 10));
    assert!(!wall_budget_open(11, 10));
    assert!(wall_budget_open(i64::MIN, i64::MAX));
}

#[test]
fn custody_loss_outranks_a_spent_budget() {
    for now in [9, 10] {
        assert_eq!(
            phase_b_action::<u8, u16, u32>(Some(Err(PhaseBError::CustodyLost)), now, 10, Some(1)),
            PhaseBAction::Superseded
        );
    }

    for observed in [
        None,
        Some(Ok(7)),
        Some(Err(PhaseBError::Fatal)),
        Some(Err(PhaseBError::CreateCredentialExpiry)),
        Some(Err(PhaseBError::RetainedRuntimeUnverified)),
        Some(Err(PhaseBError::RetryAfter(15))),
        Some(Err(PhaseBError::RetryNativeHomeAt {
            ready_at: 99,
            class: Some("plain"),
        })),
    ] {
        assert_eq!(phase_b_action(observed, 10, 10, Some(1)), PhaseBAction::Deadline);
    }

    assert_eq!(
        phase_b_action::<u8, u16, u32>(Some(Ok(7)), 9, 10, Some(0)),
        PhaseBAction::Deadline,
    );
    assert_eq!(
        phase_b_action::<u8, u16, u32>(Some(Ok(7)), 9, 10, None),
        PhaseBAction::Deadline,
    );

    for (observed, action) in [
        (None, PhaseBAction::Deadline),
        (Some(Ok(7)), PhaseBAction::Publish(7)),
        (Some(Err(PhaseBError::Fatal)), PhaseBAction::EffectRefused),
        (
            Some(Err(PhaseBError::CreateCredentialExpiry)),
            PhaseBAction::CreateCredentialExpiry,
        ),
        (
            Some(Err(PhaseBError::RetainedRuntimeUnverified)),
            PhaseBAction::RetainedRuntimeUnverified,
        ),
        (
            Some(Err(PhaseBError::RetryAfter(15))),
            PhaseBAction::RetryAfter(15),
        ),
        (
            Some(Err(PhaseBError::RetryNativeHomeAt {
                ready_at: 99,
                class: Some("plain"),
            })),
            PhaseBAction::RetryNativeHomeAt {
                ready_at: 99,
                class: Some("plain"),
            },
        ),
    ] {
        assert_eq!(phase_b_action(observed, 9, 10, Some(1)), action);
    }
}

#[test]
fn retry_time_stays_on_the_original_wall_clock() {
    assert_eq!(retry_timestamp(50, 15, 0, 60), 60);
    assert_eq!(retry_timestamp(50, 10, 0, 60), 60);
    assert_eq!(retry_timestamp(50, 9, 0, 60), 59);
    assert_eq!(retry_timestamp(50, 0, 15, 60), 35);
    assert_eq!(retry_timestamp(i64::MAX - 1, 10, 3, i64::MAX), i64::MAX - 3);
    assert_eq!(retry_timestamp(i64::MIN + 1, 0, 10, i64::MAX), i64::MIN);
}

#[test]
fn wall_time_caps_the_span_before_advancing() {
    assert_eq!(advance_wall_time_ms(i64::MIN, 0), i64::MIN);
    assert_eq!(advance_wall_time_ms(-75, 76), 1);
    assert_eq!(advance_wall_time_ms(51, 20), 71);
    assert_eq!(advance_wall_time_ms(i64::MIN, u128::MAX), -1);
    assert_eq!(advance_wall_time_ms(i64::MIN, i64::MAX as u128), -1);
    assert_eq!(advance_wall_time_ms(i64::MAX - 1, 2), i64::MAX);
}

#[test]
fn credential_expiry_requires_a_sandbox_create() {
    use cma_sandbox_domain::lease::MajorOpKind;

    let credential = RollbackCauseKind::CreateCredentialExpiry;
    assert!(rollback_cause_applies(credential, RollbackResource::Sandbox, MajorOpKind::ProvisionSandbox));
    assert!(rollback_cause_applies(credential, RollbackResource::Sandbox, MajorOpKind::ClaimPreparedSandbox));
    assert!(!rollback_cause_applies(credential, RollbackResource::Agent, MajorOpKind::ProvisionSandbox));
    assert!(!rollback_cause_applies(credential, RollbackResource::Sandbox, MajorOpKind::PauseSandbox));
    assert!(rollback_cause_applies(RollbackCauseKind::Deadline, RollbackResource::Workspace, MajorOpKind::CreateWorkspace));
}

#[test]
fn rollback_phase_admits_fencing_only() {
    use cma_sandbox_domain::lease::OpExecPhase;
    assert!(rollback_phase(OpExecPhase::FencingRollback));
    assert!(!rollback_phase(OpExecPhase::Executing));
}

#[test]
fn rollback_proof_requires_the_exact_current_authority() {
    let expected = RollbackAuthority {
        action_key: "fence",
        runtime_generation: 4,
        owner_member: "member-a",
        owner_epoch: 3,
    };
    use cma_sandbox_domain::lease::OpExecPhase;

    assert!(rollback_authority_matches(OpExecPhase::FencingRollback, Some(expected), expected));
    assert!(!rollback_authority_matches(OpExecPhase::FencingRollback, None, expected));
    assert!(!rollback_authority_matches(OpExecPhase::Executing, Some(expected), expected));
    for observed in [
        RollbackAuthority {
            action_key: "other",
            ..expected
        },
        RollbackAuthority {
            runtime_generation: 5,
            ..expected
        },
        RollbackAuthority {
            owner_member: "member-b",
            ..expected
        },
        RollbackAuthority {
            owner_epoch: 2,
            ..expected
        },
    ] {
        assert!(!rollback_authority_matches(OpExecPhase::FencingRollback, Some(expected), observed));
    }
}

#[test]
fn quiescence_binds_target_and_requires_finality() {
    let allocation = RollbackAllocation {
        allocation_id: "allocation",
        claim: Some(("claim", "7")),
        controller: Some(("controller", "8")),
    };
    let evidence = |observed, fenced, complete, pods| RollbackFinality::Allocation {
        expected: allocation,
        observed,
        late_requests_fenced: fenced,
        inventory_complete: complete,
        surviving_pods: pods,
    };
    assert!(rollback_target_is_quiescent(evidence(
        allocation, true, true, 0
    )));
    assert!(!rollback_target_is_quiescent(evidence(
        allocation, false, true, 0
    )));
    assert!(!rollback_target_is_quiescent(evidence(
        allocation, true, false, 0
    )));
    assert!(!rollback_target_is_quiescent(evidence(
        allocation, true, true, 1
    )));
    for changed in [
        RollbackAllocation {
            allocation_id: "other",
            ..allocation
        },
        RollbackAllocation {
            claim: Some(("claim", "9")),
            ..allocation
        },
        RollbackAllocation {
            claim: None,
            ..allocation
        },
        RollbackAllocation {
            controller: Some(("other", "8")),
            ..allocation
        },
        RollbackAllocation {
            controller: None,
            ..allocation
        },
    ] {
        assert!(!rollback_target_is_quiescent(evidence(
            changed, true, true, 0
        )));
    }
    for invalid in [
        RollbackAllocation {
            allocation_id: "",
            ..allocation
        },
        RollbackAllocation {
            claim: Some(("", "7")),
            ..allocation
        },
        RollbackAllocation {
            controller: Some(("controller", "")),
            ..allocation
        },
    ] {
        assert!(!rollback_target_is_quiescent(
            RollbackFinality::Allocation {
                expected: invalid,
                observed: invalid,
                late_requests_fenced: true,
                inventory_complete: true,
                surviving_pods: 0,
            }
        ));
    }
    let receiver = RollbackReceiver {
        runtime_id: "runtime",
        boot_id: "boot",
        scope_id: "slot",
    };
    let slot = |observed, new_fence, surviving_processes| RollbackFinality::AgentSlot {
        expected: receiver,
        observed,
        old_fence: 3,
        new_fence,
        surviving_processes,
    };
    assert!(rollback_target_is_quiescent(slot(receiver, 4, 0)));
    assert!(!rollback_target_is_quiescent(slot(receiver, 3, 0)));
    assert!(!rollback_target_is_quiescent(slot(receiver, 4, 1)));
    for changed in [
        RollbackReceiver {
            runtime_id: "other",
            ..receiver
        },
        RollbackReceiver {
            boot_id: "other",
            ..receiver
        },
        RollbackReceiver {
            scope_id: "other",
            ..receiver
        },
    ] {
        assert!(!rollback_target_is_quiescent(slot(changed, 4, 0)));
    }
    use cma_sandbox_domain::lease::MajorOpKind;

    let retained = |resource, operation, closed, ready| RollbackFinality::RetainedRuntime {
        expected: receiver,
        observed: receiver,
        resource,
        operation,
        suspend_dispatch_closed: closed,
        original_runtime_ready: ready,
    };
    let pause = MajorOpKind::PauseSandbox;
    assert!(rollback_target_is_quiescent(retained(RollbackResource::Sandbox, pause, true, true)));
    assert!(!rollback_target_is_quiescent(retained(RollbackResource::Agent, pause, true, true)));
    assert!(!rollback_target_is_quiescent(retained(RollbackResource::Sandbox, MajorOpKind::ReviveSandbox, true, true)));
    assert!(!rollback_target_is_quiescent(retained(RollbackResource::Sandbox, pause, false, true)));
    assert!(!rollback_target_is_quiescent(retained(RollbackResource::Sandbox, pause, true, false)));
}

#[test]
fn operation_context_preserves_identity_custody_and_target_encoding() {
    use cma_operation_runner::receiver::{ReceiverQuiescence, ReceiverResource};
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    use cma_types::{operation_keys::DeterministicKeyTree, SandboxId};
    use serde_json::{json, to_value};

    let allocation = QuiescenceTarget::Allocation {
        allocation_id: "allocation".into(),
        claim: Some(ProviderObjectVersion {
            uid: "claim-uid".into(),
            resource_version: "claim-version".into(),
        }),
        controller: None,
    };
    let agent_slot = QuiescenceTarget::AgentSlot {
        runtime_id: "runtime".into(),
        boot_id: "boot".into(),
        slot: "slot".into(),
        authority_fence: 13,
    };
    let retained = QuiescenceTarget::RetainedRuntime {
        runtime_id: "runtime".into(),
        boot_id: "boot".into(),
        home_identity: "home".into(),
    };
    for (target, encoded, action) in [
        (
            &allocation,
            json!({"kind":"allocation","allocation_id":"allocation","claim":{"uid":"claim-uid","resource_version":"claim-version"},"controller":null}),
            "rollback.fence_allocation",
        ),
        (
            &agent_slot,
            json!({"kind":"agent_slot","runtime_id":"runtime","boot_id":"boot","slot":"slot","authority_fence":13}),
            "rollback.fence_agent_slot",
        ),
        (
            &retained,
            json!({"kind":"retained_runtime","runtime_id":"runtime","boot_id":"boot","home_identity":"home"}),
            "rollback.fence_runtime_transition",
        ),
    ] {
        assert_eq!(to_value(target).unwrap(), encoded);
        assert_eq!(
            serde_json::from_value::<QuiescenceTarget>(encoded).unwrap(),
            *target
        );
        assert_eq!(target.rollback_action(), action);
    }
    assert_eq!(
        serde_json::from_value::<QuiescenceTarget>(json!({
            "kind": "allocation", "allocation_id": "missing-optional-fields"
        }))
        .unwrap(),
        QuiescenceTarget::Allocation {
            allocation_id: "missing-optional-fields".into(),
            claim: None,
            controller: None,
        }
    );

    let lease = ActiveOpLease::successor(
        None,
        "create".into(),
        MajorOpKind::ProvisionSandbox,
        "old".into(),
        100,
    )
    .unwrap();
    let context = OperationContext {
        sandbox_id: SandboxId("sandbox".into()),
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch: 3,
        runtime_generation: 5,
        attempt: 7,
        quiescence_target: allocation,
    };
    assert_eq!(context.resource_id(), "sandbox");
    assert_eq!(context.rollback_resource(), RollbackResource::Sandbox);
    let receiver = context.receiver_claim();
    assert_eq!(
        (
            receiver.sandbox,
            receiver.epoch,
            receiver.generation,
            receiver.attempt
        ),
        ("sandbox", 3, 5, 7)
    );
    assert!(matches!(receiver.resource, ReceiverResource::Sandbox));
    assert!(matches!(
        receiver.target,
        ReceiverQuiescence::Allocation {
            id: "allocation",
            claim: Some(("claim-uid", "claim-version")),
            controller: None
        }
    ));
    assert_eq!(receiver.lease, &context.lease);
    let renewed = OperationContext {
        lease: context.lease.renew(101).unwrap(),
        ..context.clone()
    };
    assert!(renewed.renews_receiver_operation(&context));
    assert!(!context.renews_receiver_operation(&renewed));
    let moved = OperationContext {
        quiescence_target: retained,
        ..renewed.clone()
    };
    assert!(!moved.renews_receiver_operation(&context));

    let successor = OperationContext {
        lease: context.lease.take_over("new".into(), 102).unwrap(),
        ..context.clone()
    };
    let allocated = DeterministicKeyTree::new("sandbox", "create", 1);
    assert_eq!(successor.lease.op_fence, 2);
    assert_eq!(successor.lease.originating_fence(), 1);
    assert_eq!(
        successor.keys().pool_claim_lease_key(),
        allocated.pool_claim_lease_key()
    );
    assert_eq!(
        successor.quiescence_key(),
        allocated.supervisor_operation_key("rollback.fence_allocation")
    );
    assert!(!successor.renews_receiver_operation(&context));

    let child = OperationContext {
        resource: OperationResource::Workspace("same-child-id".into()),
        quiescence_target: agent_slot,
        ..context
    };
    assert_eq!(child.resource_id(), "same-child-id");
    assert_eq!(child.rollback_resource(), RollbackResource::Workspace);
    let agent = OperationContext {
        resource: OperationResource::Agent("same-child-id".into()),
        ..child.clone()
    };
    assert_eq!(agent.resource_id(), "same-child-id");
    assert_eq!(agent.rollback_resource(), RollbackResource::Agent);
    assert!(!agent.renews_receiver_operation(&child));
}
