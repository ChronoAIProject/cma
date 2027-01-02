use cma_core_store::outbox_debt_state::{GuardResolution, RetireLink};
use cma_core_store::outbox_settlement_rules::*;
use cma_types::operation_keys::{CompensationDebtKind, OutboxStatus};

#[test]
fn reference_requires_the_original_settlement_evidence() {
    use ReferenceSettlementAction as Action;
    use ReferenceSettlementStage as Stage;

    let decide = reference_settlement_action::<u64>;
    assert!(matches!(
        decide(Stage::Phase(OutboxStatus::Pending)),
        Action::Pending
    ));
    assert!(matches!(
        decide(Stage::Phase(OutboxStatus::Settled)),
        Action::ValidateState
    ));
    assert!(matches!(decide(Stage::StateValid(false)), Action::Pending));
    assert!(matches!(
        decide(Stage::StateValid(true)),
        Action::ReadSourceKey
    ));
    assert!(matches!(
        decide(Stage::SourceKey(Some("original-source"))),
        Action::ReadSource("original-source")
    ));
    assert!(matches!(
        decide(Stage::SourceKey(None)),
        Action::ReadResolution
    ));
    assert!(matches!(decide(Stage::SourceLinked(None)), Action::Pending));
    assert!(matches!(
        decide(Stage::SourceLinked(Some(false))),
        Action::Pending
    ));
    assert!(matches!(
        decide(Stage::SourceLinked(Some(true))),
        Action::ReadResolution
    ));
    assert!(matches!(
        decide(Stage::Resolution(None)),
        Action::ReadExternalReceipt
    ));
    assert!(matches!(
        decide(Stage::Resolution(Some(
            &GuardResolution::GuardClearedOnSuccess
        ))),
        Action::ReadSuccessfulSuccessor
    ));
    assert!(matches!(
        decide(Stage::Resolution(Some(&GuardResolution::RollbackActivated))),
        Action::ReadExternalReceipt
    ));
    assert!(matches!(
        decide(Stage::SuccessfulSuccessor(None)),
        Action::Pending
    ));
    assert!(matches!(
        decide(Stage::SuccessfulSuccessor(Some(17))),
        Action::DecodeSuccessfulSuccessor(17)
    ));
    assert!(matches!(
        decide(Stage::TransferredSuccessor(None)),
        Action::Pending
    ));
    assert!(matches!(
        decide(Stage::TransferredSuccessor(Some(19))),
        Action::DecodeTransferredSuccessor(19)
    ));
    assert!(matches!(
        decide(Stage::TransferredSourceLinked(false)),
        Action::Pending
    ));
    assert!(matches!(
        decide(Stage::TransferredSourceLinked(true)),
        Action::ReadExternalReceipt
    ));
    let transfer = GuardResolution::TransferredTo {
        retirement: RetireLink {
            op_id: "retire".into(),
            fence: 9,
        },
        successor_key: "destination".into(),
    };
    assert!(
        matches!(decide(Stage::Resolution(Some(&transfer))), Action::ReadTransferred(link, "destination") if link.fence == 9 && link.op_id == "retire")
    );
    let never = GuardResolution::DispatchNeverReserved { retirement: None };
    assert!(matches!(
        decide(Stage::Resolution(Some(&never))),
        Action::ReadNeverReservedPayload(None)
    ));
    assert!(matches!(
        decide(Stage::NeverReservedKind(
            CompensationDebtKind::PoolClaimCleanup
        )),
        Action::Pending
    ));
    assert!(matches!(
        decide(Stage::NeverReservedKind(
            CompensationDebtKind::CredentialRevoke
        )),
        Action::VerifyNeverReservedMint
    ));
    assert!(matches!(
        decide(Stage::NeverReservedMint(false)),
        Action::Pending
    ));
    assert!(matches!(
        decide(Stage::NeverReservedMint(true)),
        Action::ReadNeverReservedPrepared
    ));
    assert!(matches!(
        decide(Stage::NeverReservedPrepared(true, None)),
        Action::Pending
    ));
    assert!(matches!(
        decide(Stage::NeverReservedPrepared(false, None)),
        Action::Settled
    ));
    let recorded = RetireLink {
        op_id: "retire".into(),
        fence: 9,
    };
    assert!(
        matches!(decide(Stage::NeverReservedPrepared(false, Some(&recorded))), Action::VerifyNeverReservedLink(link) if std::ptr::eq(link, &recorded))
    );
    let other = RetireLink {
        op_id: "other".into(),
        fence: 9,
    };
    let outcome = |original_fence, operation_valid, requested| {
        decide(Stage::NeverReservedLink {
            original_fence,
            recorded: &recorded,
            operation_valid,
            requested,
        })
    };
    assert!(matches!(outcome(8, true, Some(&recorded)), Action::Settled));
    assert!(matches!(outcome(8, true, None), Action::Settled));
    assert!(matches!(outcome(9, true, Some(&recorded)), Action::Pending));
    assert!(matches!(
        outcome(8, false, Some(&recorded)),
        Action::Pending
    ));
    assert!(matches!(outcome(8, true, Some(&other)), Action::Pending));
}

#[test]
fn transferred_reference_requires_exact_scoped_destination() {
    let link = RetireLink {
        op_id: "retire".into(),
        fence: 9,
    };
    let to = SettlementAuthority {
        op_id: "retire",
        fence: 9,
        owner_id: "owner",
        sandbox_id: "sandbox",
    };
    assert!(transferred_debt_authority(Some(to), &link, None));
    assert!(transferred_debt_authority(
        Some(to),
        &link,
        Some((to, true))
    ));
    assert!(!transferred_debt_authority(
        Some(to),
        &link,
        Some((to, false))
    ));
    assert!(!transferred_debt_authority(None, &link, None));
    let wrong = SettlementAuthority { fence: 8, ..to };
    assert!(!transferred_debt_authority(Some(wrong), &link, None));
    for wrong in [
        SettlementAuthority {
            op_id: "other",
            ..to
        },
        SettlementAuthority { fence: 10, ..to },
        SettlementAuthority {
            owner_id: "other",
            ..to
        },
        SettlementAuthority {
            sandbox_id: "other",
            ..to
        },
    ] {
        assert!(!transferred_debt_authority(
            Some(to),
            &link,
            Some((wrong, true))
        ));
    }
}

#[test]
fn pool_cursor_checks_every_row_until_first_pending_or_failure() {
    use PoolDebtCursorAction as Action;
    use PoolDebtCursorObservation as Observation;

    let decide = retirement_pool_debt_cursor::<&str, &str>;
    assert!(matches!(
        decide(Observation::Next(Ok(Some("settled-row")))),
        Action::Check("settled-row")
    ));
    assert!(matches!(
        decide(Observation::Checked(Ok(true))),
        Action::ReadNext
    ));
    assert!(matches!(
        decide(Observation::Next(Ok(Some("later-row")))),
        Action::Check("later-row")
    ));
    assert!(matches!(
        decide(Observation::Checked(Ok(false))),
        Action::Pending
    ));
    assert!(matches!(decide(Observation::Next(Ok(None))), Action::Clear));
    assert!(matches!(
        decide(Observation::Next(Err("cursor read"))),
        Action::Refused("cursor read")
    ));
    assert!(matches!(
        decide(Observation::Checked(Err("invalid settlement"))),
        Action::Refused("invalid settlement")
    ));
}
