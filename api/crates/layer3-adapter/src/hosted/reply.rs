use crate::wire::{ResponseFrame, WireFailure, WireOperation};
use crate::AdapterError;

struct ReceivedControlOperation(Option<WireOperation>);

impl PartialEq<WireOperation> for ReceivedControlOperation {
    fn eq(&self, expected: &WireOperation) -> bool {
        self.0.as_ref() == Some(expected)
    }
}

pub(super) fn response_operation(response: &ResponseFrame) -> impl PartialEq<WireOperation> {
    let operation = match response {
        ResponseFrame::Browser(_) => WireOperation::Browser,
        ResponseFrame::BrowserControl(_) => WireOperation::BrowserControl,
        ResponseFrame::UploadAgentAttachment(_) => WireOperation::UploadAgentAttachment,
        ResponseFrame::ListAgentFiles(_) => WireOperation::ListAgentFiles,
        ResponseFrame::ReadAgentFile(_) => WireOperation::ReadAgentFile,
        ResponseFrame::WriteAgentFile(_) => WireOperation::WriteAgentFile,
        ResponseFrame::DeleteAgentFile(_) => WireOperation::DeleteAgentFile,
        ResponseFrame::RenameAgentFile(_) => WireOperation::RenameAgentFile,
        ResponseFrame::CacheSkillArchive { .. } => WireOperation::CacheSkillArchive,
        ResponseFrame::RuntimeStatus(_) => WireOperation::RuntimeStatus,
        ResponseFrame::PreparedAgentStatus(_) => WireOperation::PreparedAgentStatus,
        ResponseFrame::ToolProxyStatus(_) => WireOperation::ToolProxyStatus,
        ResponseFrame::Resources(_) => WireOperation::Resources,
        ResponseFrame::Failure(failure) => failure.operation,
        // Reject legacy responses while A1 removes their wire declarations.
        #[allow(unreachable_patterns)]
        _ => return ReceivedControlOperation(None),
    };
    ReceivedControlOperation(Some(operation))
}

pub(super) fn failure_error(failure: WireFailure) -> AdapterError {
    classify_failure(&failure.code, &failure.detail, failure.retryable, false)
}

pub(super) fn classify_failure(
    code: &str,
    detail: &str,
    retryable: bool,
    install_skill: bool,
) -> AdapterError {
    let message = format!("{code}: {detail}");
    if ledger_hold(code, detail) {
        AdapterError::RuntimeLedgerHold(message)
    } else if retryable {
        AdapterError::Unavailable(message)
    } else if matches!(
        code,
        "attachment_upload_conflict" | "agent_skill_upgrade_conflict"
    ) {
        AdapterError::OperationIdentityConflict(message)
    } else if install_skill
        && matches!(
            code,
            "agent_skill_upgrade_modified"
                | "agent_skill_upgrade_previous_unavailable"
                | "agent_skill_upgrade_retention_full"
                | "agent_skill_upgrade_recovery_conflict"
                | "agent_skill_upgrade_preparation_exhausted"
        )
    {
        use crate::AgentSkillUpgradeRefusal as Refusal;
        AdapterError::SkillUpgradeRefused(match code {
            "agent_skill_upgrade_modified" => Refusal::Modified,
            "agent_skill_upgrade_previous_unavailable" => Refusal::PreviousUnavailable,
            "agent_skill_upgrade_retention_full" => Refusal::RetentionFull,
            "agent_skill_upgrade_recovery_conflict" => Refusal::RecoveryConflict,
            _ => Refusal::PreparationExhausted,
        })
    } else if code == "at_capacity" {
        AdapterError::AtCapacity(message)
    } else {
        AdapterError::Rejected(message)
    }
}

// Only exact code/detail pairs prove a capacity, storage or format hold.
// Do not normalize, trim or search details, or mask other corruption as a hold.
fn ledger_hold(code: &str, detail: &str) -> bool {
    match code {
        "mutation_ledger_storage_hold" => {
            detail == "runtime mutation ledger storage requires verification"
        }
        "mutation_ledger_busy" => detail == "runtime mutation ledger worker capacity is exhausted",
        "mutation_ledger_writer_held" => detail == "runtime mutation ledger has another writer",
        "mutation_ledger_format_hold" => {
            detail == "runtime mutation ledger format requires verification"
        }
        "mutation_ledger_import_held" => {
            detail == "imported runtime mutation ledger requires reviewed release authority"
        }
        "mutation_authority_corrupt" => matches!(
            detail,
            "runtime mutation authority contains too many records"
                | "mutation authority contains too many records"
        ),
        "mutation_journal_corrupt" => {
            detail == "runtime mutation journal contains too many entries"
        }
        _ => false,
    }
}

pub(super) const fn operation_name(operation: WireOperation) -> &'static str {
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
        #[allow(unreachable_patterns)]
        _ => "unsupported runtime control",
    }
}

pub(super) fn validate_command_receipts(
    receipts: &[crate::CommandReceipt],
    expected: usize,
) -> crate::Result<()> {
    if receipts.len() != expected
        || receipts.iter().enumerate().any(|(index, receipt)| {
            receipt.index != u32::try_from(index).unwrap_or(u32::MAX)
                || receipt.exit_code != 0
                || !valid_sha256(&receipt.stdout_sha256)
                || !valid_sha256(&receipt.stderr_sha256)
        })
    {
        return Err(AdapterError::Rejected(
            "runtime returned an invalid command receipt".into(),
        ));
    }
    Ok(())
}

pub(super) fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(lower_hex)
}

pub(super) fn valid_git_commit(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(lower_hex)
}

fn lower_hex(byte: u8) -> bool {
    byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_failure_retryability_survives_the_wire() {
        let retryable = failure_error(WireFailure {
            operation: WireOperation::Resources,
            code: "install_in_progress".into(),
            detail: "the first request is still running".into(),
            retryable: true,
        });
        assert!(matches!(retryable, AdapterError::Unavailable(_)));

        let terminal = failure_error(WireFailure {
            operation: WireOperation::Resources,
            code: "install_replay_mismatch".into(),
            detail: "the request identity changed".into(),
            retryable: false,
        });
        assert!(matches!(terminal, AdapterError::Rejected(_)));
    }

    #[test]
    fn skill_upgrade_refusals_are_typed_only_for_terminal_skill_operations() {
        for reason in [
            crate::AgentSkillUpgradeRefusal::Modified,
            crate::AgentSkillUpgradeRefusal::PreviousUnavailable,
            crate::AgentSkillUpgradeRefusal::RetentionFull,
            crate::AgentSkillUpgradeRefusal::RecoveryConflict,
            crate::AgentSkillUpgradeRefusal::PreparationExhausted,
        ] {
            let detail = "owner action required";
            assert_eq!(
                classify_failure(reason.code(), detail, false, true),
                AdapterError::SkillUpgradeRefused(reason)
            );
            assert!(matches!(
                classify_failure(reason.code(), detail, true, true),
                AdapterError::Unavailable(_)
            ));
            assert!(matches!(
                classify_failure(reason.code(), detail, false, false),
                AdapterError::Rejected(_)
            ));
        }
    }

    #[test]
    fn hashes_and_commits_are_canonical() {
        let sha256 = "a".repeat(64);
        assert!(valid_sha256(&sha256));
        assert!(!valid_sha256(&"A".repeat(64)));
        assert!(valid_git_commit(&"b".repeat(40)));
        assert!(valid_git_commit(&"b".repeat(64)));
        assert!(!valid_git_commit(&"B".repeat(40)));
    }
}
