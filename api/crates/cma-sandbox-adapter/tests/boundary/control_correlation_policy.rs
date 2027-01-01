
#[test]
fn file_read_binding_margins_and_legacy_schema() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::file_read_receipt_matches;
    assert!(file_read_receipt_matches("file", "file", 10, 10));
    assert!(!file_read_receipt_matches("file", "file", 10, 11));
    assert!(!file_read_receipt_matches("file", "other", 10, 10));
}

#[test]
fn credential_route_and_mutation_receipt_require_exact_authority() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::hosted_mutation_receipt_matches;
    assert!(hosted_mutation_receipt_matches(31, "rotate", 31, "rotate"));
    assert!(!hosted_mutation_receipt_matches(31, "rotate", 32, "rotate"));
    assert!(!hosted_mutation_receipt_matches(31, "rotate", 31, "other"));
}

#[test]
fn prepared_slot_resources_require_the_retained_workspace_and_slot() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::prepared_slot_workspace_matches;
    assert!(prepared_slot_workspace_matches("workspace", "workspace"));
    assert!(!prepared_slot_workspace_matches("workspace", "other"));
}

#[test]
fn hosted_reopen_reply_requires_a_requested_slot_and_exact_conversation_or_fault() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::{
        hosted_reopen_outcome_matches, HostedReopenOutcome::*,
    };
    assert!(hosted_reopen_outcome_matches(Some("one"), Reopened("one")));
    assert!(hosted_reopen_outcome_matches(Some("one"), Fault("process_unavailable")));
    assert!(!hosted_reopen_outcome_matches(Some("one"), Reopened("two")));
    assert!(!hosted_reopen_outcome_matches(Some("one"), Fault("")));
    assert!(!hosted_reopen_outcome_matches(None, Reopened("one")));
    assert!(!hosted_reopen_outcome_matches(None, Fault("process_unavailable")));
}

#[test]
fn stop_receipt_requires_exact_slot_and_zero_processes() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::hosted_stop_receipt_matches;

    assert!(hosted_stop_receipt_matches("agent-1", "agent-1", 0));
    assert!(!hosted_stop_receipt_matches("agent-1", "Agent-1", 0));
    assert!(!hosted_stop_receipt_matches("agent-1", "agent-10", 0));
    assert!(!hosted_stop_receipt_matches("agent-1", "agent-1", 1));
    assert!(!hosted_stop_receipt_matches("agent-1", "agent-1", u32::MAX));
}

#[test]
fn reopen_receipt_preserves_slot_and_outcome_evidence() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::{
        hosted_reopen_receipt_matches,
        HostedReopenOutcome::{Fault, Reopened},
    };

    assert!(hosted_reopen_receipt_matches("a", "a", "c", Reopened("c")));
    assert!(hosted_reopen_receipt_matches("a", "a", "c", Fault("gone")));
    assert!(!hosted_reopen_receipt_matches("a", "b", "c", Reopened("c")));
    assert!(!hosted_reopen_receipt_matches("a", "b", "c", Fault("gone")));
    assert!(!hosted_reopen_receipt_matches("a", "a", "c", Reopened("other")));
    assert!(!hosted_reopen_receipt_matches("a", "a", "c", Fault("")));
}

#[test]
fn transport_workspace_receipt_echoes_identity() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::hosted_transport_workspace_identity_matches;
    assert!(hosted_transport_workspace_identity_matches("ws", "main", "ws", "main"));
    assert!(!hosted_transport_workspace_identity_matches("ws", "main", "other", "main"));
    assert!(!hosted_transport_workspace_identity_matches("ws", "main", "ws", "Main"));
}

#[test]
fn transport_workspace_source_preserves_snapshot_echo() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::{
        hosted_transport_workspace_source_matches,
        HostedWorkspaceSource::{PublicSnapshot, Snapshot},
    };
    assert!(hosted_transport_workspace_source_matches(PublicSnapshot("echo-only"), Some("echo-only")));
    assert!(!hosted_transport_workspace_source_matches(PublicSnapshot("ref"), Some("other")));
    assert!(!hosted_transport_workspace_source_matches(PublicSnapshot("ref"), None));
    assert!(hosted_transport_workspace_source_matches(Snapshot, Some(&"a".repeat(40))));
    assert!(!hosted_transport_workspace_source_matches(Snapshot, Some(&"A".repeat(40))));
    assert!(!hosted_transport_workspace_source_matches(Snapshot, None));
}

#[test]
fn resource_receipt_matches_slot_operation_and_base() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::{
        hosted_resource_base_matches, hosted_resource_operation_matches, hosted_resource_slot_matches,
    };

    assert!(hosted_resource_slot_matches("agent-1", "agent-1"));
    assert!(!hosted_resource_slot_matches("agent-1", "agent-2"));
    assert!(hosted_resource_operation_matches(None, Some("original")));
    assert!(hosted_resource_operation_matches(Some("original"), Some("original")));
    assert!(!hosted_resource_operation_matches(None, None));
    assert!(!hosted_resource_operation_matches(Some("original"), Some("foreign")));

    let original = "a".repeat(40);
    let other = "b".repeat(64);
    assert!(hosted_resource_base_matches(&original, &original));
    assert!(hosted_resource_base_matches("HEAD", &other));
    assert!(!hosted_resource_base_matches(&original, &other));
    assert!(!hosted_resource_base_matches("HEAD", "HEAD"));
}

#[test]
fn file_mutation_receipt_echoes_supplied_paths() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::hosted_file_mutation_paths_match;
    assert!(hosted_file_mutation_paths_match("old", "old", None));
    assert!(hosted_file_mutation_paths_match("old", "old", Some(("new", "new"))));
    assert!(!hosted_file_mutation_paths_match("old", "other", None));
    assert!(!hosted_file_mutation_paths_match("old", "other", Some(("new", "new"))));
    assert!(!hosted_file_mutation_paths_match("old", "old", Some(("new", "other"))));
}

#[test]
fn file_list_receipt_keeps_directory_and_limit() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::hosted_file_list_receipt_matches;

    assert!(hosted_file_list_receipt_matches("", "", 0, 10_000));
    assert!(hosted_file_list_receipt_matches("dir", "dir", 10_000, 10_000));
    assert!(!hosted_file_list_receipt_matches("dir", "dir", 10_001, 10_000));
    assert!(!hosted_file_list_receipt_matches("dir", "other", 0, 10_000));
}

#[test]
fn file_list_entry_binds_original_parent_and_single_name() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::hosted_file_list_entry_matches;

    assert!(hosted_file_list_entry_matches(b"", b"note", b"note"));
    assert!(hosted_file_list_entry_matches(b"dir", "文".as_bytes(), "dir/文".as_bytes()));
    assert!(!hosted_file_list_entry_matches(b"dir", b"note", b"other/note"));
    assert!(!hosted_file_list_entry_matches(b"dir", b"note", b"dir//note"));
    assert!(!hosted_file_list_entry_matches(b"dir", b"nested/note", b"dir/nested/note"));
    assert!(!hosted_file_list_entry_matches(b"dir", b"..", b"dir/.."));
    assert!(!hosted_file_list_entry_matches(b"", b".", b"."));
    assert!(!hosted_file_list_entry_matches(b"", b"", b""));
}

#[test]
fn file_write_evidence_echoes_exact_size_and_digest() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::{
        hosted_receipt_digest_matches, hosted_file_write_size_matches,
    };
    assert!(hosted_file_write_size_matches(0, 0));
    assert!(hosted_file_write_size_matches(u64::MAX, u64::MAX));
    assert!(!hosted_file_write_size_matches(1, 2));
    assert!(!hosted_file_write_size_matches(1, 0));
    assert!(hosted_receipt_digest_matches("value", "value"));
    assert!(!hosted_receipt_digest_matches("value", "Value"));
}

#[test]
fn browser_receipts_keep_receiver_and_context() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::{
        hosted_browser_control_refs_match, hosted_browser_observation_context_matches,
        hosted_browser_receiver_matches,
    };
    use cma_runtime_wire::browser::BrowserState;

    assert!(hosted_browser_receiver_matches("agent", "boot", "agent", "boot"));
    assert!(!hosted_browser_receiver_matches("agent", "boot", "other", "boot"));
    assert!(!hosted_browser_receiver_matches("agent", "boot", "agent", "other"));
    assert!(hosted_browser_control_refs_match(None, "ctx", None, None));
    assert!(hosted_browser_control_refs_match(Some("ctx"), "ctx", Some("op"), Some("op")));
    assert!(!hosted_browser_control_refs_match(Some("ctx"), "other", None, None));
    assert!(!hosted_browser_control_refs_match(None, "ctx", None, Some("op")));

    for state in [BrowserState::Paused, BrowserState::NotEnabled, BrowserState::Unsupported] {
        assert!(hosted_browser_observation_context_matches(Some("ctx"), None, state, false));
        assert!(!hosted_browser_observation_context_matches(Some("ctx"), None, state, true));
    }
    for state in [BrowserState::Ready, BrowserState::Live, BrowserState::Loading, BrowserState::Disconnected] {
        assert!(hosted_browser_observation_context_matches(Some("ctx"), Some("ctx"), state, true));
        assert!(!hosted_browser_observation_context_matches(Some("ctx"), None, state, false));
    }
}

#[test]
fn skill_archive_and_resource_receipts_keep_original_evidence() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::{
        hosted_resource_stall_valid, hosted_receipt_digest_matches,
    };
    assert!(hosted_receipt_digest_matches("original", "original"));
    assert!(!hosted_receipt_digest_matches("original", "Original"));
    assert!(hosted_resource_stall_valid(None));
    assert!(hosted_resource_stall_valid(Some(0)));
    assert!(hosted_resource_stall_valid(Some(1_000)));
    assert!(!hosted_resource_stall_valid(Some(1_001)));
    assert!(!hosted_resource_stall_valid(Some(u16::MAX)));
}

#[test]
fn reopen_batch_keeps_unique_positions_and_complete_outcomes() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::{hosted_reopen_batch_matches, HostedReopenOutcome};
    use HostedReopenOutcome::{Fault, Reopened};

    let plans = [("a", "c"), ("b", "d")];
    let exact = [("a", Reopened("c")), ("b", Fault("gone"))];
    assert!(hosted_reopen_batch_matches(&plans, &exact));
    assert!(hosted_reopen_batch_matches(&[], &[]));
    assert!(!hosted_reopen_batch_matches(&plans, &exact[..1]));
    assert!(!hosted_reopen_batch_matches(&plans, &[exact[1], exact[0]]));
    assert!(!hosted_reopen_batch_matches(
        &[("a", "c"), ("a", "d")],
        &[("a", Reopened("c")), ("a", Reopened("d"))],
    ));
    assert!(!hosted_reopen_batch_matches(&plans, &[("a", Reopened("d")), exact[1]]));
    assert!(!hosted_reopen_batch_matches(&plans, &[exact[0], ("b", Fault(""))]));
}

#[test]
fn prepared_session_keeps_conversation_and_non_nil_stream() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::hosted_prepared_session_matches;

    let stream = *uuid::Uuid::from_u128(1).as_bytes();
    assert!(hosted_prepared_session_matches("session", "session", &stream));
    assert!(!hosted_prepared_session_matches("session", "other", &stream));
    assert!(!hosted_prepared_session_matches("", "", &stream));
    assert!(!hosted_prepared_session_matches("a\nb", "a\nb", &stream));
    assert!(!hosted_prepared_session_matches("session", "session", &[0; 16]));
}

#[test]
fn workspace_receipt_requires_all_original_observations() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::{hosted_workspace_receipt_admission, HostedWorkspaceSource, WorkspaceReceiptView};
    let commit = [b'a'; 40];
    let receipt = WorkspaceReceiptView { id: "ws", name: "main", resolved_commit: &commit, source_commit: Some("retained"), absolute_path: true };
    let accepted = |receipt| hosted_workspace_receipt_admission("ws", "main", HostedWorkspaceSource::PublicSnapshot("retained"), receipt);
    assert!(accepted(receipt));
    assert!(!accepted(WorkspaceReceiptView { id: "other", ..receipt }));
    assert!(!accepted(WorkspaceReceiptView { name: "other", ..receipt }));
    assert!(!accepted(WorkspaceReceiptView { absolute_path: false, ..receipt }));
    assert!(!accepted(WorkspaceReceiptView { source_commit: Some("other"), ..receipt }));
    assert!(!accepted(WorkspaceReceiptView { resolved_commit: b"bad", ..receipt }));
}

#[test]
fn resource_receipt_keeps_all_scope_observations() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::{hosted_resource_receipt_admission, HostedResourceReceiptFacts::*, HostedResourceReceiptPlan::*};
    let base = "a".repeat(40);
    let plan = |facts| hosted_resource_receipt_admission("slot", "slot", Some("operation"), &base, &base, facts);
    assert_eq!(hosted_resource_receipt_admission("slot", "foreign", None, &base, &base, InspectShape), Refuse);
    assert_eq!(plan(InspectShape), ReadShape);
    assert_eq!(plan(PathShape { worktree_absolute: true, home_absolute: false }), Refuse);
    assert_eq!(plan(PathShape { worktree_absolute: false, home_absolute: true }), Refuse);
    assert_eq!(plan(PathShape { worktree_absolute: true, home_absolute: true }), ReadBranch);
    assert_eq!(plan(LookupBranch(None)), Refuse);
    assert_eq!(hosted_resource_receipt_admission("slot", "slot", Some("operation"), &base, "wrong", LookupBranch(Some("operation"))), Refuse);
    assert_eq!(plan(LookupBranch(Some("operation"))), ReadWorktreeSuffix);
    assert_eq!(plan(InspectWorktreeSuffix(false)), Refuse);
    assert_eq!(plan(InspectWorktreeSuffix(true)), ReadHomeSuffix);
    assert_eq!(plan(InspectHomeSuffix(false)), Refuse);
    assert_eq!(plan(InspectHomeSuffix(true)), Accept);
}

#[test]
fn prepared_install_requires_digest_and_complete_commands() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::hosted_prepared_install_evidence;
    use cma_runtime_wire::runtime::CommandReceipt;
    let digest = "a".repeat(64);
    let receipt = CommandReceipt { index: 0, exit_code: 0, stdout_sha256: digest.clone(), stderr_sha256: digest };
    assert!(hosted_prepared_install_evidence("original", "original", &[], 0));
    assert!(hosted_prepared_install_evidence("original", "original", &[receipt.clone()], 1));
    assert!(!hosted_prepared_install_evidence("original", "other", &[receipt.clone()], 1));
    assert!(!hosted_prepared_install_evidence("original", "original", &[], 1));
    assert!(!hosted_prepared_install_evidence("original", "original", &[CommandReceipt { exit_code: 7, ..receipt }], 1));
}

#[test]
fn install_request_frames_every_original_field() {
    use cma_runtime_wire::wire::v4::CommandPlan;
    use cma_sandbox_adapter::hosted_control_correlation::prepared_install_sha256;
    use sha2::{Digest, Sha256};

    for commands in [vec![], vec!["".into(), "été".into(), "echo hi".into()]] {
        let plan = CommandPlan {
            commands,
            timeout_seconds: 17,
            total_timeout_seconds: 29,
            output_limit_bytes: 33,
        };
        let mut original = Sha256::new();
        original.update(b"chrono.install.request.v2\0");
        original.update(plan.timeout_seconds.to_be_bytes());
        original.update(plan.total_timeout_seconds.to_be_bytes());
        original.update(plan.output_limit_bytes.to_be_bytes());
        original.update((plan.commands.len() as u32).to_be_bytes());
        for command in &plan.commands {
            original.update((command.len() as u32).to_be_bytes());
            original.update(command.as_bytes());
        }
        assert_eq!(prepared_install_sha256(&plan), format!("{:x}", original.finalize()));
    }
}

#[test]
fn mutation_admission_preserves_lazy_authority_order() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::hosted_mutation_admission;
    assert!(!hosted_mutation_admission(1, "current", 2, "current", || panic!("stale fence must not inspect the receipt")));
    assert!(!hosted_mutation_admission(1, "current", 1, "foreign", || panic!("foreign operation must not inspect the receipt")));
    assert!(!hosted_mutation_admission(1, "current", 1, "current", || false));
    assert!(hosted_mutation_admission(1, "current", 1, "current", || true));
}

#[test]
fn mutation_home_requires_the_original_resource_receipt() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::{hosted_mutation_home_admission, HostedMutationHomeFacts::*, HostedMutationHomePlan::*};
    assert_eq!(hosted_mutation_home_admission(false, BeforeHome), Accepted);
    assert_eq!(hosted_mutation_home_admission(true, BeforeHome), ReadHome);
    assert_eq!(hosted_mutation_home_admission(true, Home { configured: Some(""), fixture: Some("fixture") }), InspectReceipt(""));
    assert_eq!(hosted_mutation_home_admission(true, Home { configured: None, fixture: Some("fixture") }), InspectReceipt("fixture"));
    assert_eq!(hosted_mutation_home_admission(true, Home { configured: None, fixture: None }), MissingHome);
    assert_eq!(hosted_mutation_home_admission(true, Receipt(false)), Mismatch);
    assert_eq!(hosted_mutation_home_admission(true, Receipt(true)), Accepted);
}

#[test]
fn receipt_evidence_requires_every_selected_observation() {
    use cma_sandbox_adapter::hosted_control_correlation_policy::*;
    assert!(!hosted_mutation_evidence_admission(HostedMutationEvidence::Bootstrap { workspace: true, commands: false }));
    assert!(!hosted_mutation_evidence_admission(HostedMutationEvidence::OpenComplete { resources: false, session: true }));
    assert!(hosted_mutation_evidence_admission(HostedMutationEvidence::PrepareResources { resources: true, session: true }));
    assert!(!hosted_mutation_evidence_admission(HostedMutationEvidence::Mismatched));
    assert!(!hosted_reply_admission(HostedReplyEvidence::BrowserControl { receiver: true, references: false, context_id: true, control: true }));
    assert!(!hosted_reply_admission(HostedReplyEvidence::WriteAgentFile { receipt: true, digest_shape: true, decoded: true, size: false, digest: true }));
    assert!(!hosted_reply_admission(HostedReplyEvidence::Failure(false)));
    assert!(hosted_reply_admission(HostedReplyEvidence::ListAgentFiles { header: true, entries: true }));

    let entries = [("first", "dir/first"), ("second", "dir/second")];
    assert!(hosted_file_entries_admission("dir", &entries, |_| true));
    assert!(!hosted_file_entries_admission("dir", &entries, |path| path != "dir/second"));
    assert!(!hosted_file_entries_admission("dir", &[("first", "dir/foreign")], |_| true));
    assert!(hosted_file_entries_admission("dir", &[], |_| panic!("empty list must not inspect a path")));
}
