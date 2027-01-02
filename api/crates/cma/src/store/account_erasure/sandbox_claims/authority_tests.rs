use super::authority::{
    claim_receipt_matches, claim_request, claim_write_action, ClaimReceipt, ClaimRequest,
    ClaimWriteAction,
};

#[test]
fn claim_route_holds_a_retained_claim_when_disabled() {
    assert!(matches!(
        claim_request(None, &[true, false]),
        ClaimRequest::Wait
    ));
    assert!(matches!(
        claim_request(None, &[false, true]),
        ClaimRequest::Wait
    ));
    assert!(matches!(
        claim_request(None, &[false, false]),
        ClaimRequest::Skip
    ));
    assert!(matches!(claim_request(None, &[]), ClaimRequest::Skip));
    assert!(matches!(
        claim_request(Some(None), &[false, true]),
        ClaimRequest::Missing
    ));
    assert!(matches!(
        claim_request(Some(Some("acd_expected")), &[true]),
        ClaimRequest::Read("acd_expected")
    ));
}

#[test]
fn only_the_exact_running_records_receipt_can_claim() {
    let expected = ClaimReceipt {
        deletion: "acd_expected",
        subject: Some("owner"),
        running: true,
        erasing_records: true,
    };
    assert!(claim_receipt_matches(
        "acd_expected",
        "owner",
        Some(expected)
    ));
    for refused in [
        None,
        Some(ClaimReceipt {
            deletion: "acd_other",
            ..expected
        }),
        Some(ClaimReceipt {
            subject: Some("other"),
            ..expected
        }),
        Some(ClaimReceipt {
            subject: None,
            ..expected
        }),
        Some(ClaimReceipt {
            running: false,
            ..expected
        }),
        Some(ClaimReceipt {
            erasing_records: false,
            ..expected
        }),
    ] {
        assert!(!claim_receipt_matches("acd_expected", "owner", refused));
    }
}

#[test]
fn exact_match_and_readback_are_both_required() {
    use ClaimWriteAction::{Confirmed, ReadBack, Wait};

    assert!(matches!(claim_write_action(1, None), ReadBack));
    assert!(matches!(claim_write_action(1, Some(false)), Wait));
    assert!(matches!(claim_write_action(1, Some(true)), Confirmed));
    for count in [0, 2, u64::MAX] {
        assert!(matches!(claim_write_action(count, None), Wait));
        assert!(matches!(claim_write_action(count, Some(true)), Wait));
    }
}

#[test]
fn each_quota_signal_requires_the_actual_release_receipt() {
    use super::authority::{sandbox_quota_stage, QuotaEvidence, SandboxDeleteStage};
    let evidence = || QuotaEvidence {
        retirement_lease: false,
        slot_released: false,
        receipt_present: false,
        origin_present: false,
    };
    assert!(matches!(
        sandbox_quota_stage(&evidence(), None),
        SandboxDeleteStage::CheckOwner
    ));
    for signal in [
        QuotaEvidence {
            retirement_lease: true,
            ..evidence()
        },
        QuotaEvidence {
            slot_released: true,
            ..evidence()
        },
        QuotaEvidence {
            receipt_present: true,
            ..evidence()
        },
        QuotaEvidence {
            origin_present: true,
            ..evidence()
        },
    ] {
        assert!(matches!(
            sandbox_quota_stage(&signal, None),
            SandboxDeleteStage::ReadQuotaReceipt
        ));
        assert!(matches!(
            sandbox_quota_stage(&signal, Some(true)),
            SandboxDeleteStage::CheckOwner
        ));
        assert!(matches!(
            sandbox_quota_stage(&signal, Some(false)),
            SandboxDeleteStage::Hold
        ));
    }
}

#[test]
fn the_first_sandbox_requires_owner_debts_to_be_closed() {
    use super::authority::{sandbox_owner_debt_stage, OwnerDebtStage};
    assert!(matches!(
        sandbox_owner_debt_stage(true, None),
        OwnerDebtStage::Read
    ));
    assert!(matches!(
        sandbox_owner_debt_stage(true, Some(false)),
        OwnerDebtStage::Hold
    ));
    assert!(matches!(
        sandbox_owner_debt_stage(true, Some(true)),
        OwnerDebtStage::Qualify
    ));
    assert!(matches!(
        sandbox_owner_debt_stage(false, None),
        OwnerDebtStage::Qualify
    ));
}

#[test]
fn a_deferred_sandbox_keeps_its_debt_commit_but_releases_no_delete_count() {
    use super::authority::{sandbox_page_end, SandboxPage, SandboxPageEnd};
    assert!(matches!(
        sandbox_page_end::<u8>(Ok(SandboxPage::Deferred)),
        SandboxPageEnd::Commit(0)
    ));
    assert!(matches!(
        sandbox_page_end::<u8>(Ok(SandboxPage::Removed(4))),
        SandboxPageEnd::Commit(4)
    ));
    assert!(matches!(
        sandbox_page_end::<u8>(Ok(SandboxPage::Blocked)),
        SandboxPageEnd::Abort(Ok(0))
    ));
    assert!(matches!(
        sandbox_page_end(Err(7)),
        SandboxPageEnd::Abort(Err(7))
    ));
}
