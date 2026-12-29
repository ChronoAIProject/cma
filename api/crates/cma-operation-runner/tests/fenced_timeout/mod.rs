use cma_operation_runner::fenced_timeout::*;
#[test]
fn custody_loss_outranks_a_spent_budget() {
    for within_budget in [false, true] {
        assert_eq!(
            phase_b_action::<u8, u16, u32>(Some(Err(PhaseBError::CustodyLost)), within_budget),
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
        assert_eq!(phase_b_action(observed, false), PhaseBAction::Deadline);
    }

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
        assert_eq!(phase_b_action(observed, true), action);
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
fn credential_expiry_requires_a_sandbox_create() {
    assert!(rollback_cause_applies(true, RollbackScope::SandboxCreate));
    assert!(!rollback_cause_applies(true, RollbackScope::Other));
    assert!(rollback_cause_applies(false, RollbackScope::Other));
}

#[test]
fn rollback_proof_requires_the_exact_current_authority() {
    let expected = RollbackAuthority {
        action_key: "fence",
        runtime_generation: 4,
        owner_member: "member-a",
        owner_epoch: 3,
    };
    assert!(rollback_authority_matches(Some(expected), expected));
    assert!(!rollback_authority_matches(None, expected));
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
        assert!(!rollback_authority_matches(Some(expected), observed));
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
    let retained = |pause, closed, ready| RollbackFinality::RetainedRuntime {
        expected: receiver,
        observed: receiver,
        is_sandbox_pause: pause,
        suspend_dispatch_closed: closed,
        original_runtime_ready: ready,
    };
    assert!(rollback_target_is_quiescent(retained(true, true, true)));
    assert!(!rollback_target_is_quiescent(retained(false, true, true)));
    assert!(!rollback_target_is_quiescent(retained(true, false, true)));
    assert!(!rollback_target_is_quiescent(retained(true, true, false)));
}
