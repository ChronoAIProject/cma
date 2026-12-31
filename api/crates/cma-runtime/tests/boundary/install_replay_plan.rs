use cma_runtime::install_replay_plan::*;
use cma_runtime::install_state_rules::InstallRequestView;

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
fn installation_request_digest_contract() {
    assert!(install_request_digest_matches(b"same", b"same"));
    assert!(!install_request_digest_matches(b"same", b"same\0"));
    assert!(!install_request_digest_matches(b"same", b"Same"));
}

#[test]
fn installation_dispatch_contract() {
    use cma_runtime::admission::{InstallAction, InstallPhase};
    let request = InstallRequestView {
        operation: b"op", digest: b"d", commands: &[], timeout: 2, total_timeout: 5, output_limit: 8,
    };
    let altered = InstallRequestView { output_limit: 9, ..request };
    assert!(matches!(install_begin::<u8>(None), InstallBegin::Claim));
    assert!(matches!(install_begin(Some(7)), InstallBegin::Replay(7)));
    assert_eq!(ordinary_install_replay(InstallPhase::Completed, Some(request), request), InstallAction::ReturnReceipt);
    assert_eq!(ordinary_install_replay(InstallPhase::Failed, Some(altered), request), InstallAction::Mismatch);
    assert_eq!(ordinary_install_replay(InstallPhase::Inherited, None, request), InstallAction::ModeConflict);
    assert!(matches!(install_execution::<u8, u8>(Ok(17)), InstallExecution::Completed(17)));
    assert!(matches!(install_execution::<u8, u8>(Err((19, false))), InstallExecution::Failed(19)));
    assert!(matches!(install_execution::<u8, u8>(Err((21, true))), InstallExecution::Indeterminate));
}

#[test]
fn installation_setup_contract() {
    use cma_runtime::filesystem_rules::PathPart;
    let checkout = [PathPart::Normal(b"checkout")];
    let other = [PathPart::Normal(b"other")];
    let operation = [b'a'; 64];
    assert!(setup_checkout_scope(&operation, Some(&checkout), &checkout, Some(b"workspace")));
    assert!(!setup_checkout_scope(&operation, Some(&other), &checkout, Some(b"workspace")));
    assert!(!setup_checkout_scope(&operation, None, &checkout, Some(b"workspace")));
    assert!(!setup_checkout_scope(&operation, Some(&checkout), &checkout, Some(b".hidden")));
    assert!(!setup_checkout_scope(&[b'A'; 64], Some(&checkout), &checkout, Some(b"workspace")));
    assert!(matches!(setup_finish(SetupResult::Completed, true, Some(7)), SetupFinish::CheckSiblingProcesses(7)));
    assert!(matches!(setup_finish(SetupResult::Completed, false, Some(7)), SetupFinish::RemoveActive));
    assert!(matches!(setup_finish(SetupResult::TerminalFailure, true, Some(7)), SetupFinish::WaitForExplicitJoin));
    assert_eq!(setup_worker_finality(Err((7, false))), Ok(()));
    assert_eq!(setup_worker_finality(Err((7, true))), Err(7));
    assert!(detached_setup_join(1));
    assert!(!detached_setup_join(2));
    assert!(!setup_snapshot_needed(0));
    assert!(setup_snapshot_needed(1));
    assert!(setup_registry_admits::<u8>(None));
    assert!(!setup_registry_admits(Some(3u8)));
    assert_eq!(setup_process_snapshot::<u8, u8>(Err(7), 0), (0, Some(7)));
    assert_eq!(setup_namespace_inputs(true, 7, 9), Some((7, 9)));
    assert_eq!(setup_namespace_inputs(false, 7, 9), None);
}

#[test]
fn installation_hash_contract() {
    let fields = install_hash_header(5, 13, 2048, usize::MAX);
    assert!(matches!(fields[0], InstallHashField::Domain(b"chrono.install.request.v2\0")));
    assert!(matches!(fields[1], InstallHashField::Long(5)));
    assert!(matches!(fields[2], InstallHashField::Long(13)));
    assert!(matches!(fields[3], InstallHashField::Short(2048)));
    assert!(matches!(fields[4], InstallHashField::Short(u32::MAX)));
}
