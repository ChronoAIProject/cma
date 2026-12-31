use cma_runtime_wire::wire::WireOperation;
use cma_sandbox_adapter::hosted_reply_policy::*;

#[test]
fn ledger_hold_accepts_only_exact_retained_pairs() {
    use cma_sandbox_adapter::hosted_reply_policy::hosted_ledger_hold;
    let busy = "runtime mutation ledger worker capacity is exhausted";
    assert!(hosted_ledger_hold("mutation_ledger_busy", busy));
    assert!(!hosted_ledger_hold("at_capacity", busy));
    assert!(!hosted_ledger_hold("mutation_ledger_busy", "corruption"));
    assert!(hosted_ledger_hold(
        "mutation_authority_corrupt",
        "mutation authority contains too many records"
    ));
    assert!(hosted_ledger_hold(
        "mutation_authority_corrupt",
        "runtime mutation authority contains too many records"
    ));
    assert!(!hosted_ledger_hold(
        "mutation_ledger_storage_hold",
        "runtime mutation ledger storage requires verification."
    ));
}

#[test]
fn hosted_failure_class_preserves_hold_retry_and_terminal_priority() {
    use cma_sandbox_adapter::hosted_reply_policy::{hosted_failure_class, HostedFailureClass};
    use HostedFailureClass as Class;
    assert_eq!(
        hosted_failure_class(
            "mutation_ledger_busy",
            "runtime mutation ledger worker capacity is exhausted",
            true,
            false
        ),
        Class::LedgerHold
    );
    assert_eq!(
        hosted_failure_class("agent_skill_upgrade_conflict", "", true, true),
        Class::Unavailable
    );
    assert_eq!(
        hosted_failure_class("attachment_upload_conflict", "", false, false),
        Class::IdentityConflict
    );
    assert_eq!(
        hosted_failure_class("agent_skill_upgrade_modified", "", false, true),
        Class::SkillModified
    );
    assert_eq!(
        hosted_failure_class("agent_skill_upgrade_modified", "", false, false),
        Class::Rejected
    );
    assert_eq!(
        hosted_failure_class("at_capacity", "", false, false),
        Class::Capacity
    );
    assert_eq!(
        hosted_failure_class("at_capacity", "", true, false),
        Class::Unavailable
    );
}

#[test]
fn command_receipt_requires_capped_index_and_success() {
    use cma_sandbox_adapter::hosted_reply_policy::hosted_command_receipt_status_matches;
    assert!(hosted_command_receipt_status_matches(0, 0, 0));
    assert!(hosted_command_receipt_status_matches(
        usize::MAX,
        u32::MAX,
        0
    ));
    assert!(!hosted_command_receipt_status_matches(
        usize::MAX,
        u32::MAX - 1,
        0
    ));
    assert!(!hosted_command_receipt_status_matches(4, 5, 0));
    assert!(!hosted_command_receipt_status_matches(4, 4, -1));
    assert!(!hosted_command_receipt_status_matches(4, 4, 1));
}

#[test]
fn command_receipt_list_requires_every_successful_row() {
    use cma_runtime_wire::runtime::CommandReceipt;
    use cma_sandbox_adapter::hosted_reply_policy::hosted_command_receipts_match;

    let first = CommandReceipt {
        index: 0,
        exit_code: 0,
        stdout_sha256: "a".repeat(64),
        stderr_sha256: "b".repeat(64),
    };
    let second = CommandReceipt {
        index: 1,
        ..first.clone()
    };
    assert!(hosted_command_receipts_match(&[], 0));
    assert!(hosted_command_receipts_match(
        &[first.clone(), second.clone()],
        2
    ));
    assert!(!hosted_command_receipts_match(
        std::slice::from_ref(&first),
        2
    ));
    assert!(!hosted_command_receipts_match(
        &[second.clone(), first.clone()],
        2
    ));
    for invalid in [
        CommandReceipt {
            exit_code: -1,
            ..second.clone()
        },
        CommandReceipt {
            stdout_sha256: "A".repeat(64),
            ..second.clone()
        },
        CommandReceipt {
            stderr_sha256: "b".repeat(63),
            ..second
        },
    ] {
        assert!(!hosted_command_receipts_match(&[first.clone(), invalid], 2));
    }
}

#[test]
fn git_revision_matches_canonical_lengths() {
    for length in [40, 64] {
        assert!(hosted_git_revision_id_valid(&vec![b'f'; length]));
        assert!(!hosted_git_revision_id_valid(&vec![b'A'; length]));
    }
    for length in [0, 39, 41, 63, 65] {
        assert!(!hosted_git_revision_id_valid(&vec![b'a'; length]));
    }
}

#[test]
fn operation_names_preserve_all_original_labels() {
    use WireOperation::*;
    for (operation, label) in [
        (Browser, "observe agent browser"),
        (BrowserControl, "control agent browser"),
        (UploadAgentAttachment, "upload agent attachment"),
        (ListAgentFiles, "list agent files"),
        (ReadAgentFile, "read agent file"),
        (WriteAgentFile, "write agent file"),
        (DeleteAgentFile, "delete agent file"),
        (RenameAgentFile, "rename agent file"),
        (CacheSkillArchive, "cache skill archive"),
        (RuntimeStatus, "runtime status"),
        (PreparedAgentStatus, "prepared agent status"),
        (ToolProxyStatus, "runtime tool endpoint status"),
        (Resources, "resources"),
    ] {
        assert_eq!(operation_name(operation), label);
    }
}
