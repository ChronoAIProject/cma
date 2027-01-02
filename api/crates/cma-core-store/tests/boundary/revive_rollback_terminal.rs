use cma_core_store::retained_provider_readback::revive_rollback_terminal::*;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationResource};
use cma_sandbox_domain::{OpExecPhase, lease::MajorOpKind};

#[test]
fn rollback_start_and_reads_preserve_the_exact_order() {
    assert!(revive_rollback_start(
        &OperationResource::Sandbox,
        MajorOpKind::ReviveSandbox,
        OpExecPhase::FencingRollback,
    ));
    assert!(!revive_rollback_start(
        &OperationResource::Sandbox,
        MajorOpKind::ReviveSandbox,
        OpExecPhase::Executing,
    ));
    assert!(!revive_rollback_start(
        &OperationResource::Sandbox,
        MajorOpKind::PauseSandbox,
        OpExecPhase::FencingRollback,
    ));

    use ReviveRollbackAction as Action;
    use ReviveRollbackObservation as Seen;
    assert!(matches!(
        revive_rollback_action::<u64>(Seen::Fence(ReviveRollbackFence::Current)),
        Action::ReadCurrent
    ));
    assert!(matches!(
        revive_rollback_action::<u64>(Seen::Fence(ReviveRollbackFence::Stale)),
        Action::Return(Confirmed::StaleFence)
    ));
    assert!(matches!(
        revive_rollback_action::<u64>(Seen::Fence(ReviveRollbackFence::Superseded)),
        Action::Return(Confirmed::Superseded)
    ));
    assert!(matches!(
        revive_rollback_action(Seen::Phase(Some(17u64))),
        Action::Current(17)
    ));
    assert!(matches!(
        revive_rollback_action::<u64>(Seen::Phase(None)),
        Action::ReadReplay
    ));
    assert!(matches!(
        revive_rollback_action::<u64>(Seen::RestorePin(true)),
        Action::Return(Confirmed::Superseded)
    ));
    assert!(matches!(
        revive_rollback_action::<u64>(Seen::RestorePin(false)),
        Action::Prepare
    ));
    assert!(matches!(
        revive_rollback_action::<u64>(Seen::Renewal(Some(29))),
        Action::ReadIssuance(29)
    ));
    assert!(matches!(
        revive_rollback_action::<u64>(Seen::Renewal(None)),
        Action::ReadUnpausedAgent
    ));
    assert!(matches!(
        revive_rollback_action(Seen::UnpausedAgent(Some(4u64))),
        Action::Conflict
    ));
    assert!(matches!(
        revive_rollback_action::<u64>(Seen::UnpausedAgent(None)),
        Action::ReadPausedRoster
    ));
}

#[test]
fn rollback_replay_requires_both_scalar_fields() {
    let expected = ReviveRollbackEvidence {
        cause: Some("deadline"),
        proof_sha256: Some("original-proof"),
    };
    assert_eq!(
        revive_rollback_replay(expected, Some(expected)),
        Confirmed::Replayed(())
    );
    for observed in [
        None,
        Some(ReviveRollbackEvidence {
            cause: None,
            ..expected
        }),
        Some(ReviveRollbackEvidence {
            proof_sha256: None,
            ..expected
        }),
        Some(ReviveRollbackEvidence {
            cause: Some("effect_refused"),
            ..expected
        }),
        Some(ReviveRollbackEvidence {
            proof_sha256: Some("another-proof"),
            ..expected
        }),
    ] {
        assert_eq!(
            revive_rollback_replay(expected, observed),
            Confirmed::Superseded
        );
    }
}

#[test]
fn revocation_preserves_identity_and_generation() {
    assert_eq!(
        revive_rollback_revocation(7, ReviveIssuanceDisposition::NoDispatch),
        None
    );
    assert_eq!(
        revive_rollback_revocation(
            7,
            ReviveIssuanceDisposition::Accepted {
                provider_identity: "issuer".into(),
                provider_key_id: "key".into(),
            }
        ),
        Some((
            7,
            ReviveRollbackRevocation::Key {
                provider_identity: "issuer".into(),
                provider_key_id: "key".into(),
            }
        )),
    );
    assert_eq!(
        revive_rollback_revocation(
            8,
            ReviveIssuanceDisposition::Unknown {
                mint_op_id: "mint".into(),
                provider_identity: "issuer".into(),
                request_digest: "request".into(),
            }
        ),
        Some((
            8,
            ReviveRollbackRevocation::Mint {
                mint_op_id: "mint".into(),
                provider_identity: "issuer".into(),
                request_digest: "request".into(),
            }
        )),
    );
}

#[test]
fn applied_rollback_keeps_order_and_every_agent() {
    use ReviveRollbackCompanion as Write;

    let agents = ["agent-a", "agent-b", "agent-c"];
    let plan =
        revive_rollback_companions(Confirmed::Applied(()), Some("debt"), &agents, "event").unwrap();
    assert!(matches!(
        &plan[..],
        [
            Write::Revoke("debt"),
            Write::SettleTrigger,
            Write::SettleAgent(&"agent-a"),
            Write::SettleAgent(&"agent-b"),
            Write::SettleAgent(&"agent-c"),
            Write::RecordUsage,
            Write::AppendEvent("event")
        ]
    ));
    let empty = revive_rollback_companions(
        Confirmed::Applied(()),
        None::<&str>,
        &[] as &[&str],
        "event",
    )
    .unwrap();
    assert!(matches!(
        &empty[..],
        [
            Write::SettleTrigger,
            Write::RecordUsage,
            Write::AppendEvent("event")
        ]
    ));
    for refused in [
        Confirmed::StaleFence,
        Confirmed::Superseded,
        Confirmed::Replayed(()),
    ] {
        assert!(
            matches!(revive_rollback_companions(refused, Some("debt"), &agents, "event"), Err(outcome) if outcome == refused)
        );
    }
}
