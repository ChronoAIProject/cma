use cma_core_store::outbox_debt_state::{GuardResolution, RetireLink};
use cma_core_store::outbox_settlement_rules::*;
use cma_types::operation_keys::{CompensationDebtKind, OutboxStatus};

#[test]
fn reference_requires_the_original_settlement_evidence() {
    use ReferenceSettlementAction as Action;
    use ReferenceSettlementStage as Stage;

    let decide = reference_settlement_action::<u64, &str>;
    assert!(matches!(
        decide(Stage::Phase(OutboxStatus::Pending)),
        Action::Pending
    ));
    assert!(matches!(
        decide(Stage::Phase(OutboxStatus::Settled)),
        Action::ValidateState
    ));
    assert!(matches!(
        decide(Stage::State(Err("invalid state"))),
        Action::Pending
    ));
    assert!(matches!(
        decide(Stage::State(Ok(()))),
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
    assert!(matches!(
        decide(Stage::SourceRead(Ok(None))),
        Action::Pending
    ));
    assert!(matches!(
        decide(Stage::SourceLinked(Ok(false))),
        Action::Pending
    ));
    assert!(matches!(
        decide(Stage::SourceLinked(Ok(true))),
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
        decide(Stage::TransferredSuccessor(Ok(None))),
        Action::Pending
    ));
    assert!(matches!(
        decide(Stage::TransferredSuccessor(Ok(Some(19)))),
        Action::DecodeTransferredSuccessor(19)
    ));
    assert!(matches!(
        decide(Stage::TransferredSourceLinked(Ok(false))),
        Action::Pending
    ));
    assert!(matches!(
        decide(Stage::TransferredSourceLinked(Ok(true))),
        Action::ReadExternalReceipt
    ));
    assert!(matches!(
        decide(Stage::SourceRead(Err("read refused"))),
        Action::ReadFailed("read refused")
    ));
    assert!(matches!(
        decide(Stage::SourceLinked(Err("invalid link"))),
        Action::Pending
    ));
    assert!(matches!(
        decide(Stage::TransferredSuccessor(Err("successor read refused"))),
        Action::ReadFailed("successor read refused")
    ));
    assert!(matches!(
        decide(Stage::TransferredSourceLinked(Err("invalid reverse link"))),
        Action::Pending
    ));
    assert!(matches!(
        decide(Stage::NeverReservedMint(None)),
        Action::Pending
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
        decide(Stage::NeverReservedMint(Some(None))),
        Action::Pending
    ));
    assert!(matches!(
        decide(Stage::NeverReservedMint(Some(Some("mint")))),
        Action::ReadNeverReservedPrepared
    ));
    assert!(matches!(
        decide(Stage::NeverReservedPrepared(Some(99), None)),
        Action::Pending
    ));
    assert!(matches!(
        decide(Stage::NeverReservedPrepared(None, None)),
        Action::Settled
    ));
    let recorded = RetireLink {
        op_id: "retire".into(),
        fence: 9,
    };
    assert!(
        matches!(decide(Stage::NeverReservedPrepared(None, Some(&recorded))), Action::VerifyNeverReservedLink(link) if std::ptr::eq(link, &recorded))
    );
    let other = RetireLink {
        op_id: "other".into(),
        fence: 9,
    };
    let outcome = |original_fence, recorded: &RetireLink, requested: Option<&RetireLink>| {
        matches!(
            decide(Stage::NeverReservedLink {
                original_fence,
                recorded: (recorded.fence, recorded.op_id.as_str()),
                requested: requested.map(|link| (link.fence, link.op_id.as_str())),
            }),
            Action::Settled
        )
    };
    let blank = RetireLink {
        op_id: "\u{2003}".into(),
        fence: 9,
    };
    let control = RetireLink {
        op_id: "id\u{85}".into(),
        fence: 9,
    };
    let spaces = RetireLink {
        op_id: " id ".into(),
        fence: 9,
    };
    assert!(outcome(8, &recorded, Some(&recorded)));
    assert!(outcome(8, &recorded, None));
    assert!(outcome(8, &spaces, None));
    assert!(!outcome(9, &recorded, Some(&recorded)));
    assert!(!outcome(8, &blank, None));
    assert!(!outcome(8, &control, None));
    assert!(!outcome(8, &recorded, Some(&other)));
}

#[test]
fn transferred_reference_requires_exact_scoped_destination() {
    let link = RetireLink {
        op_id: "retire".into(),
        fence: 9,
    };
    let to = SettlementAuthority {
        resource: SettlementResource::Sandbox("same-id"),
        op_id: "retire",
        fence: 9,
        owner_id: "owner",
        sandbox_id: "sandbox",
    };
    assert!(transferred_debt_authority(Some(to), &link, None));
    assert!(transferred_debt_authority(Some(to), &link, Some(to)));
    let different_kind = SettlementAuthority {
        resource: SettlementResource::Agent("same-id"),
        ..to
    };
    let different_id = SettlementAuthority {
        resource: SettlementResource::Sandbox("other-id"),
        ..to
    };
    assert!(!transferred_debt_authority(
        Some(to),
        &link,
        Some(different_kind)
    ));
    assert!(!transferred_debt_authority(
        Some(to),
        &link,
        Some(different_id)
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
        assert!(!transferred_debt_authority(Some(to), &link, Some(wrong)));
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

#[test]
fn mint_key_retains_the_exact_original_sandbox_issuance() {
    let sandbox = SettlementResource::Sandbox("same-id");
    let agent = SettlementResource::Agent("same-id");
    let matching = Ok::<_, u8>("issued");
    assert_eq!(
        outbox_mint_guard_key(sandbox, 1, matching, "issued"),
        Some("issued")
    );
    assert_eq!(outbox_mint_guard_key(agent, 1, matching, "issued"), None);
    assert_eq!(outbox_mint_guard_key(sandbox, 2, matching, "issued"), None);
    assert_eq!(
        outbox_mint_guard_key(sandbox, 1, Ok::<_, u8>("another"), "issued"),
        None
    );
    assert_eq!(outbox_mint_guard_key(sandbox, 1, Err(1u8), "issued"), None);
    assert_eq!(outbox_mint_guard_key(sandbox, 1, Err(2u8), "issued"), None);
}
