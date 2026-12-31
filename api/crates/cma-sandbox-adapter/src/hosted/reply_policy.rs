use cma_runtime_wire::runtime::CommandReceipt;
use cma_runtime_wire::runtime_ledger_maintenance::valid_sha256 as wire_sha256_valid;
use cma_runtime_wire::wire::WireOperation;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reply_policy_spec.rs");

// Rule — Indexed ledger holds require an exact wire code and its exact retained diagnostic.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures hosted_ledger_hold_rule(code, detail, held)))]
pub fn hosted_ledger_hold(code: &str, detail: &str) -> bool {
    (code == "mutation_ledger_storage_hold"
        && detail == "runtime mutation ledger storage requires verification")
        || (code == "mutation_ledger_busy"
            && detail == "runtime mutation ledger worker capacity is exhausted")
        || (code == "mutation_ledger_writer_held"
            && detail == "runtime mutation ledger has another writer")
        || (code == "mutation_ledger_format_hold"
            && detail == "runtime mutation ledger format requires verification")
        || (code == "mutation_ledger_import_held"
            && detail == "imported runtime mutation ledger requires reviewed release authority")
        || (code == "mutation_authority_corrupt"
            && (detail == "runtime mutation authority contains too many records"
                || detail == "mutation authority contains too many records"))
        || (code == "mutation_journal_corrupt"
            && detail == "runtime mutation journal contains too many entries")
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostedFailureClass {
    LedgerHold,
    Unavailable,
    IdentityConflict,
    SkillModified,
    SkillPreviousUnavailable,
    SkillRetentionFull,
    SkillRecoveryConflict,
    SkillPreparationExhausted,
    Capacity,
    Rejected,
}

// Rule — Exact ledger holds take precedence over retryability and terminal failure categories.
#[cfg_attr(verus_keep_ghost, verus_spec(class => ensures hosted_failure_class_rule(code, detail, retryable, install_skill, class)))]
pub fn hosted_failure_class(
    code: &str,
    detail: &str,
    retryable: bool,
    install_skill: bool,
) -> HostedFailureClass {
    if hosted_ledger_hold(code, detail) {
        return HostedFailureClass::LedgerHold;
    }
    if retryable {
        return HostedFailureClass::Unavailable;
    }
    if code == "attachment_upload_conflict" || code == "agent_skill_upgrade_conflict" {
        return HostedFailureClass::IdentityConflict;
    }
    if install_skill {
        if code == "agent_skill_upgrade_modified" {
            return HostedFailureClass::SkillModified;
        }
        if code == "agent_skill_upgrade_previous_unavailable" {
            return HostedFailureClass::SkillPreviousUnavailable;
        }
        if code == "agent_skill_upgrade_retention_full" {
            return HostedFailureClass::SkillRetentionFull;
        }
        if code == "agent_skill_upgrade_recovery_conflict" {
            return HostedFailureClass::SkillRecoveryConflict;
        }
        if code == "agent_skill_upgrade_preparation_exhausted" {
            return HostedFailureClass::SkillPreparationExhausted;
        }
    }
    if code == "at_capacity" {
        HostedFailureClass::Capacity
    } else {
        HostedFailureClass::Rejected
    }
}

// Rule — A completed command has its exact position capped at u32::MAX and exits successfully.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_command_receipt_status_rule(position, index, exit, valid)))]
pub fn hosted_command_receipt_status_matches(position: usize, index: u32, exit: i32) -> bool {
    let expected = if position > u32::MAX as usize {
        u32::MAX
    } else {
        position as u32
    };
    index == expected && exit == 0
}

// Rule — Every command reports successful completion and both canonical digests in order.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_command_receipts_rule(receipts@, expected, valid)))]
pub fn hosted_command_receipts_match(receipts: &[CommandReceipt], expected: usize) -> bool {
    if receipts.len() != expected {
        return false;
    }
    let mut position = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant position <= receipts.len(), receipts.len() == expected,
            forall|i: int| 0 <= i < position ==> hosted_completed_command_rule(i, #[trigger] receipts@[i]),
        decreases receipts.len() - position,
    ))]
    while position < receipts.len() {
        let receipt = &receipts[position];
        if !hosted_command_receipt_status_matches(position, receipt.index, receipt.exit_code)
            || !wire_sha256_valid(&receipt.stdout_sha256)
            || !wire_sha256_valid(&receipt.stderr_sha256)
        {
            return false;
        }
        position += 1;
    }
    true
}

// Rule — The Git object name is exactly 40 or 64 lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures hosted_git_revision_id_rule(bytes@, valid)))]
pub fn hosted_git_revision_id_valid(bytes: &[u8]) -> bool {
    matches!(bytes.len(), 40 | 64)
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool => ensures valid == hosted_git_revision_byte(*byte)))]
            |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
        )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hosted_operation_name_rule(operation, result)))]
pub const fn operation_name(operation: WireOperation) -> &'static str {
    match operation {
        WireOperation::Browser => "observe agent browser",
        WireOperation::BrowserControl => "control agent browser",
        WireOperation::UploadAgentAttachment => "upload agent attachment",
        WireOperation::ListAgentFiles => "list agent files",
        WireOperation::ReadAgentFile => "read agent file",
        WireOperation::WriteAgentFile => "write agent file",
        WireOperation::DeleteAgentFile => "delete agent file",
        WireOperation::RenameAgentFile => "rename agent file",
        WireOperation::CacheSkillArchive => "cache skill archive",
        WireOperation::RuntimeStatus => "runtime status",
        WireOperation::PreparedAgentStatus => "prepared agent status",
        WireOperation::ToolProxyStatus => "runtime tool endpoint status",
        WireOperation::Resources => "resources",
    }
}
