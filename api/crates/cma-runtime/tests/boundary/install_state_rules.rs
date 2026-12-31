use cma_runtime::admission::{InstallPhase, SetupCommand};
use cma_runtime::install_state_rules::{
    install_byte_bound, install_command_matches, install_entry_bound, install_file_bound,
    install_filename, install_initial_allowed, install_outcome_matches, install_reconcile,
    install_record_matches, install_recovery, install_replacement_request, install_request_matches,
    install_staged_suffix, install_terminal, legacy_partial_decode, legacy_partial_discard,
    InstallFile, InstallOutcomeView, InstallReconcile, InstallRecordView, InstallRecovery,
    InstallRecoveryInput, InstallRequestView, STATE_FILE, TEMP_PREFIX, TEMP_SUFFIX,
};

#[test]
fn install_filename_contract() {
    assert_eq!(STATE_FILE, "install-v2.json");
    assert_eq!(TEMP_PREFIX, ".install-");
    assert_eq!(TEMP_SUFFIX, ".tmp");
    assert_eq!(
        install_filename(b"install-v2.json"),
        Some(InstallFile::Canonical)
    );
    assert_eq!(
        install_filename(b".install-B9.tmp"),
        Some(InstallFile::Temporary)
    );
    assert_eq!(
        install_filename(b".install-.tmp"),
        Some(InstallFile::Temporary)
    );
    assert_eq!(install_filename(b".install-x.TMP"), None);
    assert_eq!(install_filename(b".install-x_y.tmp"), None);
    assert_eq!(install_filename(b".install-x/y.tmp"), None);
    assert_eq!(install_filename(".install-é.tmp".as_bytes()), None);
    let last = format!(".install-{}.tmp", "a".repeat(115));
    assert_eq!(
        install_filename(last.as_bytes()),
        Some(InstallFile::Temporary)
    );
    let first_excess = format!(".install-{}.tmp", "a".repeat(116));
    assert_eq!(install_filename(first_excess.as_bytes()), None);
}

#[test]
fn install_bounds_contract() {
    assert!(install_entry_bound(31));
    assert!(!install_entry_bound(32));
    assert!(install_file_bound(true, 2_097_152));
    assert!(!install_file_bound(false, 0));
    assert!(!install_file_bound(true, 2_097_153));
    assert!(install_byte_bound(2_097_152));
    assert!(!install_byte_bound(2_097_153));
}

#[test]
fn install_staged_suffix_contract() {
    assert_eq!(install_staged_suffix(b"record", b""), Some(0));
    assert_eq!(install_staged_suffix(b"record", b"rec"), Some(3));
    assert_eq!(install_staged_suffix(b"record", b"record"), Some(6));
    assert_eq!(install_staged_suffix(b"record", b"record+"), None);
    assert_eq!(install_staged_suffix(b"record", b"Rec"), None);
}

#[test]
fn install_phases_contract() {
    assert!(install_initial_allowed(InstallPhase::Started));
    assert!(!install_terminal(InstallPhase::Started));
    for phase in [
        InstallPhase::Completed,
        InstallPhase::Failed,
        InstallPhase::Inherited,
        InstallPhase::Indeterminate,
    ] {
        assert!(!install_initial_allowed(phase));
        assert!(install_terminal(phase));
    }

    assert!(matches!(
        install_recovery::<&str, &str>(Some(InstallRecoveryInput::Started("intent"))),
        InstallRecovery::MarkIndeterminate("intent"),
    ));
    assert!(matches!(
        install_recovery::<&str, &str>(None),
        InstallRecovery::Absent,
    ));
    assert!(matches!(
        install_recovery::<&str, &str>(Some(InstallRecoveryInput::Inherited("proof"))),
        InstallRecovery::Inherited("proof"),
    ));
    assert!(matches!(
        install_recovery::<&str, &str>(Some(InstallRecoveryInput::Completed)),
        InstallRecovery::Completed,
    ));
    assert!(matches!(
        install_recovery::<&str, &str>(Some(InstallRecoveryInput::Failed)),
        InstallRecovery::Terminal,
    ));
    assert!(matches!(
        install_recovery::<&str, &str>(Some(InstallRecoveryInput::Indeterminate)),
        InstallRecovery::Terminal,
    ));
}

#[test]
fn legacy_install_partial_contract() {
    assert!(legacy_partial_decode(true, InstallFile::Temporary, true));
    assert!(!legacy_partial_decode(false, InstallFile::Temporary, true));
    assert!(!legacy_partial_decode(true, InstallFile::Canonical, true));
    assert!(!legacy_partial_decode(true, InstallFile::Temporary, false));
    assert!(legacy_partial_discard(
        InstallPhase::Started,
        b"staged",
        b"staged"
    ));
    assert!(!legacy_partial_discard(
        InstallPhase::Started,
        b"other",
        b"staged"
    ));
    assert!(!legacy_partial_discard(
        InstallPhase::Completed,
        b"staged",
        b"staged"
    ));
}

#[test]
fn install_request_match_contract() {
    let commands = ["first".into(), "second".into()];
    let reordered = ["second".into(), "first".into()];
    let request = InstallRequestView {
        operation: b"install",
        digest: b"d123",
        commands: &commands,
        timeout: 2,
        total_timeout: 5,
        output_limit: 8,
    };
    assert!(install_request_matches(request, request));
    for other in [
        InstallRequestView {
            operation: b"other",
            ..request
        },
        InstallRequestView {
            digest: b"d124",
            ..request
        },
        InstallRequestView {
            commands: &reordered,
            ..request
        },
        InstallRequestView {
            commands: &commands[..1],
            ..request
        },
        InstallRequestView {
            timeout: 3,
            ..request
        },
        InstallRequestView {
            total_timeout: 6,
            ..request
        },
        InstallRequestView {
            output_limit: 9,
            ..request
        },
    ] {
        assert!(!install_request_matches(request, other));
        assert!(!install_replacement_request(
            Some(request),
            Some(other),
            InstallPhase::Completed,
        ));
    }
    assert!(!install_replacement_request(
        None,
        Some(request),
        InstallPhase::Completed
    ));
    assert!(!install_replacement_request(
        Some(request),
        None,
        InstallPhase::Inherited
    ));
    assert!(!install_replacement_request(
        Some(request),
        Some(request),
        InstallPhase::Started
    ));
    assert!(install_replacement_request(
        Some(request),
        Some(request),
        InstallPhase::Completed
    ));
}

#[test]
fn install_record_match_contract() {
    let row = SetupCommand {
        index: 0,
        exit_code: 0,
        stdout: b"stdout",
        stderr: b"stderr",
    };
    assert!(install_command_matches(&[row], &[row]));
    assert!(!install_command_matches(&[row], &[]));
    for other in [
        SetupCommand { index: 1, ..row },
        SetupCommand {
            exit_code: 1,
            ..row
        },
        SetupCommand {
            stdout: b"stderr",
            ..row
        },
        SetupCommand {
            stderr: b"stdout",
            ..row
        },
    ] {
        assert!(!install_command_matches(&[row], &[other]));
    }

    let failure = || InstallOutcomeView::Failed {
        code: b"command_failed",
        detail: b"exited",
        retryable: false,
    };
    let different_failure = || InstallOutcomeView::Failed {
        code: b"command_failed",
        detail: b"timed out",
        retryable: false,
    };
    assert!(install_outcome_matches(failure(), failure()));
    assert!(!install_outcome_matches(failure(), different_failure()));
    assert!(!install_outcome_matches(
        InstallOutcomeView::Started,
        InstallOutcomeView::Indeterminate
    ));

    let record = |outcome| InstallRecordView {
        version: 2,
        sandbox: b"s",
        request: None,
        outcome,
    };
    assert!(install_record_matches(record(failure()), record(failure())));
    assert!(!install_record_matches(
        record(failure()),
        InstallRecordView {
            version: 1,
            ..record(failure())
        },
    ));
    assert!(!install_record_matches(
        record(failure()),
        InstallRecordView {
            sandbox: b"other",
            ..record(failure())
        },
    ));
    assert_eq!(
        install_reconcile(record(InstallOutcomeView::Started), record(failure())),
        InstallReconcile::Promote
    );
    assert_eq!(
        install_reconcile(record(failure()), record(failure())),
        InstallReconcile::DiscardDuplicate
    );
    assert_eq!(
        install_reconcile(record(failure()), record(different_failure())),
        InstallReconcile::Conflict
    );
}
