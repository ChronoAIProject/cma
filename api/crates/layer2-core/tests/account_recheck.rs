use layer2_core::account_deletion::{
    blocked_recheck, BlockedRecheck, ErasureBlock, ErasureFailureCode, RetirementObservation,
};

fn due(reason: &ErasureBlock) -> BlockedRecheck<'_> {
    blocked_recheck(
        Some(reason),
        true,
        true,
        Some(1000),
        Some(1001),
        1900,
        RetirementObservation::Unread,
    )
}

#[test]
fn blocked_recheck_respects_persisted_state_and_reason() {
    for reason in [
        ErasureBlock::BillingSettlementPending,
        ErasureBlock::HomeNotFinal {
            sandbox_id: "fixture".into(),
        },
        ErasureBlock::RetirementArchiveHold {
            sandbox_id: "fixture".into(),
        },
        ErasureBlock::ObjectStoreRefused {
            reason: ErasureFailureCode::Unavailable,
        },
        ErasureBlock::ObjectStoreRefused {
            reason: ErasureFailureCode::RateLimited,
        },
    ] {
        assert!(matches!(due(&reason), BlockedRecheck::Rearm), "{reason:?}");
    }
    for reason in [
        ErasureBlock::ObjectStoreRefused {
            reason: ErasureFailureCode::Unsupported,
        },
        ErasureBlock::ObjectStoreRefused {
            reason: ErasureFailureCode::PermissionDenied,
        },
        ErasureBlock::ObjectStoreRefused {
            reason: ErasureFailureCode::InvalidResponse,
        },
        ErasureBlock::CapacityExceeded {
            class: "fixture".into(),
            limit: 9,
        },
        ErasureBlock::CorruptRecord {
            collection: "fixture".into(),
        },
        ErasureBlock::OwnerAuthorityUnavailable,
        ErasureBlock::RetainedReferencePending {
            collection: "fixture".into(),
        },
        ErasureBlock::IdentityRedactionPending {
            collection: "fixture".into(),
        },
        ErasureBlock::UnsupportedResidue {
            collection: "fixture".into(),
        },
        ErasureBlock::ResidueFound {
            classes: vec!["fixture".into()],
        },
        ErasureBlock::CohortInterventionRequired {
            reason: "fixture".into(),
        },
    ] {
        assert!(
            matches!(due(&reason), BlockedRecheck::KeepBlocked),
            "{reason:?}"
        );
    }
    let failed = ErasureBlock::SandboxRetirementFailed {
        sandbox_id: "expected".into(),
    };
    assert!(matches!(
        due(&failed),
        BlockedRecheck::ObserveRetirement("expected")
    ));
    assert!(matches!(
        blocked_recheck(
            Some(&failed),
            true,
            true,
            Some(1000),
            Some(1001),
            1900,
            RetirementObservation::StillBlocked
        ),
        BlockedRecheck::Defer,
    ));
    assert!(matches!(
        blocked_recheck(
            Some(&failed),
            true,
            true,
            Some(1000),
            Some(1001),
            1900,
            RetirementObservation::Retired
        ),
        BlockedRecheck::Rearm,
    ));
    let bill = ErasureBlock::BillingSettlementPending;
    for (blocked, no_lease, blocked_at, ready_at, now) in [
        (true, true, Some(1000), Some(1000), 1899),
        (false, true, Some(1000), Some(1000), 1900),
        (true, false, Some(1000), Some(1000), 1900),
        (true, true, None, Some(1000), 1900),
        (true, true, Some(1000), None, 1900),
        (true, true, Some(1000), Some(1901), 1900),
        (true, true, Some(u64::MAX), Some(0), 1),
    ] {
        assert!(matches!(
            blocked_recheck(
                Some(&bill),
                blocked,
                no_lease,
                blocked_at,
                ready_at,
                now,
                RetirementObservation::Unread
            ),
            BlockedRecheck::KeepBlocked,
        ));
    }
}
