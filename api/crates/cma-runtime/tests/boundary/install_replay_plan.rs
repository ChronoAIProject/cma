use cma_runtime::install_replay_plan::*;
use cma_runtime::install_state_rules::{
    InstallFile, InstallOutcomeView, InstallRecordView, InstallRequestView,
};

#[test]
fn installation_header_contract() {
    use cma_runtime::install_state_rules::InstallRecoveryInput;
    assert_eq!(
        install_partial_request::<&str, &str>(InstallRecoveryInput::Started("request")),
        Some("request"),
    );
    assert_eq!(install_partial_request::<&str, &str>(InstallRecoveryInput::Failed), None);
    assert_eq!(install_partial_request::<&str, &str>(InstallRecoveryInput::Completed), None);
}

#[test]
fn installation_layout_contract() {
    use InstallFile::{Canonical, Temporary};
    assert_eq!(install_journal_layout(&[]), InstallJournalLayout::Empty);
    assert_eq!(
        install_journal_layout(&[Temporary]),
        InstallJournalLayout::MissingCanonical
    );
    assert_eq!(
        install_journal_layout(&[Canonical]),
        InstallJournalLayout::Canonical(0)
    );
    assert_eq!(
        install_journal_layout(&[Temporary, Canonical, Temporary, Temporary]),
        InstallJournalLayout::Replacement {
            canonical: 1,
            latest: 3
        }
    );
    assert_eq!(
        install_journal_layout(&[Temporary, Canonical, Temporary, Canonical]),
        InstallJournalLayout::DuplicateCanonical
    );
    assert!(stale_install_entry(0, 1, 3));
    assert!(!stale_install_entry(1, 1, 3));
    assert!(!stale_install_entry(3, 1, 3));
}

#[test]
fn installation_reconcile_contract() {
    let request = InstallRequestView {
        operation: b"op",
        digest: b"d",
        commands: &[],
        timeout: 2,
        total_timeout: 3,
        output_limit: 8,
    };
    let canonical = InstallRecordView {
        version: 2,
        sandbox: b"sandbox",
        request: Some(request),
        outcome: InstallOutcomeView::Started,
    };
    let terminal = InstallRecordView {
        outcome: InstallOutcomeView::Indeterminate,
        ..canonical
    };
    let conflict = InstallRecordView {
        outcome: InstallOutcomeView::Failed {
            code: b"test",
            detail: b"failure",
            retryable: false,
        },
        ..canonical
    };
    let foreign = InstallRecordView {
        request: Some(InstallRequestView {
            operation: b"another",
            ..request
        }),
        ..terminal
    };
    assert!(install_candidate_allowed(&canonical, &terminal));
    assert!(!install_candidate_allowed(&canonical, &canonical));
    assert!(!install_candidate_allowed(&canonical, &foreign));
    assert!(!install_candidates_allowed(
        &[canonical, terminal, foreign],
        0
    ));
    assert!(install_candidates_allowed(
        &[canonical, terminal, conflict],
        0
    ));
    assert!(install_candidates_agree(
        &[terminal, canonical, terminal],
        1,
        2
    ));
    assert!(!install_candidates_agree(
        &[canonical, terminal, conflict],
        0,
        2
    ));
    assert_eq!(
        installation_replay(&[terminal, canonical, terminal], 1, 2),
        InstallationReplay::Promote { from: 2, keep: 2 }
    );
    assert_eq!(
        installation_replay(&[terminal, terminal], 1, 0),
        InstallationReplay::DiscardDuplicate { remove: 0, keep: 1 }
    );
    assert_eq!(
        installation_replay(&[canonical, terminal, foreign], 0, 2),
        InstallationReplay::MismatchedRequest
    );
    assert_eq!(
        installation_replay(&[canonical, terminal, conflict], 0, 2),
        InstallationReplay::ConflictingReplacements
    );
    assert_eq!(
        installation_replay(&[terminal, conflict], 0, 1),
        InstallationReplay::ConflictingCanonical
    );
}

#[test]
fn installation_publication_contract() {
    assert!(matches!(
        initial_install_publication::<u8>(InstallLink::Created),
        InitialInstallPublication::RemoveStage { published: true },
    ));
    assert!(matches!(
        initial_install_publication::<u8>(InstallLink::Occupied),
        InitialInstallPublication::RemoveStage { published: false },
    ));
    assert!(matches!(
        initial_install_publication(InstallLink::Failed(13u8)),
        InitialInstallPublication::Report(13),
    ));
    assert!(matches!(
        replacement_install_publication::<u8>(InstallLink::Created),
        ReplacementInstallPublication::Rename,
    ));
    assert!(matches!(
        replacement_install_publication::<u8>(InstallLink::Occupied),
        ReplacementInstallPublication::VerifyRetainedStage,
    ));
    assert!(matches!(
        replacement_install_publication(InstallLink::Failed(13u8)),
        ReplacementInstallPublication::Report(13),
    ));

    const LEDGER: &[u8] = b"mutation-ledger-v2.required.json";
    const RETIREMENT: &[u8] = b"mutation-retirement-v1.required.json";
    assert!(matches!(install_scan_file(LEDGER, LEDGER, RETIREMENT), InstallScanFile::LedgerMarker));
    assert!(matches!(
        install_scan_file(RETIREMENT, LEDGER, RETIREMENT),
        InstallScanFile::RetirementMarker,
    ));
    assert!(matches!(
        install_scan_file(b"install-v2.json", LEDGER, RETIREMENT),
        InstallScanFile::State(InstallFile::Canonical),
    ));
    assert!(matches!(
        install_scan_file(b"install.json", LEDGER, RETIREMENT),
        InstallScanFile::Unknown,
    ));
    assert!(matches!(
        install_inspection(InstallFile::Canonical, "receipt"),
        InstallInspection::Published("receipt"),
    ));
    assert!(matches!(
        install_inspection(InstallFile::Temporary, "receipt"),
        InstallInspection::RecoveryPending,
    ));
    assert!(install_directory_allowed(Some((true, false))));
    assert!(!install_directory_allowed(Some((false, true))));
    assert!(!install_directory_allowed(None));
}

#[test]
fn installation_operation_id_contract() {
    assert!(install_operation_id_allowed("install:v2"));
    assert!(install_operation_id_allowed(&"α".repeat(128)));
    assert!(!install_operation_id_allowed(&"α".repeat(129)));
    assert!(!install_operation_id_allowed("\u{2002}\u{202f}"));
    assert!(!install_operation_id_allowed("install\u{0085}v2"));
    assert!(install_operation_id_allowed("install\u{00a0}v2"));
    for scalar in (0..=0x10ffff).filter_map(char::from_u32) {
        let mut buffer = [0; 4];
        assert_eq!(
            install_operation_id_allowed(scalar.encode_utf8(&mut buffer)),
            !scalar.is_whitespace() && !scalar.is_control(),
            "U+{:04X}",
            u32::from(scalar),
        );
    }
}

#[test]
fn installation_inherited_receipt_contract() {
    let request = b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let restore = b"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    assert!(install_inherited_receipt_allowed("install:v2", request, restore, true));
    assert!(!install_inherited_receipt_allowed("install:v2", request, restore, false));
    assert!(!install_inherited_receipt_allowed("install:v2", request, &restore[..63], true));
    assert!(!install_inherited_receipt_allowed("\u{202f}", request, restore, true));
}

#[test]
fn installation_request_digest_contract() {
    assert!(install_request_digest_matches(b"same", b"same"));
    assert!(!install_request_digest_matches(b"same", b"same\0"));
    assert!(!install_request_digest_matches(b"same", b"Same"));
}
