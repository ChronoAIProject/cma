use crate::wire::WireFailure;
use crate::AdapterError;

pub(super) use cma_sandbox_adapter::hosted_reply::response_operation;
pub(super) use cma_sandbox_adapter::hosted_reply_policy::operation_name;
use cma_sandbox_adapter::hosted_reply_policy::{
    hosted_command_receipts_match, hosted_failure_class, hosted_git_revision_id_valid,
    HostedFailureClass,
};

// formal: blocked — Forward the actual Wire failure and original retry flag. | Layer 3 public error projection | Preserve the code, detail and retryable fields before resolving the Adapter class. | runtime_failure_retryability_survives_the_wire
pub(super) fn failure_error(failure: WireFailure) -> AdapterError {
    classify_failure(&failure.code, &failure.detail, failure.retryable, false)
}

// formal: blocked — Convert every proved reply class into the original Layer 3 error. | Layer 3 public AdapterError | Keep the original detail construction and typed Skill refusals. | classified_failure_preserves_exact_layer3_errors
pub(super) fn classify_failure(
    code: &str,
    detail: &str,
    retryable: bool,
    install_skill: bool,
) -> AdapterError {
    error_from_class(
        hosted_failure_class(code, detail, retryable, install_skill),
        code,
        detail,
    )
}

// formal: blocked — Convert the proved Hosted refusal category with its original details. | Layer 3 AdapterError | Preserve all original error variants and payloads. | hosted::reply::tests::classified_failure_preserves_exact_layer3_errors
pub(super) fn error_from_class(
    class: HostedFailureClass,
    code: &str,
    detail: &str,
) -> AdapterError {
    let message = format!("{code}: {detail}");
    use crate::AgentSkillUpgradeRefusal as Skill;
    use HostedFailureClass as Class;
    match class {
        Class::LedgerHold => AdapterError::RuntimeLedgerHold(message),
        Class::Unavailable => AdapterError::Unavailable(message),
        Class::IdentityConflict => AdapterError::OperationIdentityConflict(message),
        Class::SkillModified => AdapterError::SkillUpgradeRefused(Skill::Modified),
        Class::SkillPreviousUnavailable => {
            AdapterError::SkillUpgradeRefused(Skill::PreviousUnavailable)
        }
        Class::SkillRetentionFull => AdapterError::SkillUpgradeRefused(Skill::RetentionFull),
        Class::SkillRecoveryConflict => AdapterError::SkillUpgradeRefused(Skill::RecoveryConflict),
        Class::SkillPreparationExhausted => {
            AdapterError::SkillUpgradeRefused(Skill::PreparationExhausted)
        }
        Class::Capacity => AdapterError::AtCapacity(message),
        Class::Rejected => AdapterError::Rejected(message),
    }
}

// formal: blocked — Preserve the original Layer 3 rejection for a failed command receipt. | Layer 3 public AdapterError | The Adapter checks the actual receipt slice and required count before the bridge supplies the diagnostic. | invalid_command_receipts_keep_exact_rejection
pub(super) fn validate_command_receipts(
    receipts: &[crate::CommandReceipt],
    expected: usize,
) -> crate::Result<()> {
    if hosted_command_receipts_match(receipts, expected) {
        Ok(())
    } else {
        Err(AdapterError::Rejected(
            "runtime returned an invalid command receipt".into(),
        ))
    }
}

pub(super) use cma_runtime_wire::runtime_ledger_maintenance::valid_sha256;

// formal: blocked — Forward the original commit spelling to the Adapter validator. | Proved cross-crate Git name validation | Preserve the complete UTF-8 bytes. | hashes_and_commits_are_canonical
pub(super) fn valid_git_commit(value: &str) -> bool {
    hosted_git_revision_id_valid(value.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::WireOperation;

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
    fn classified_failure_preserves_exact_layer3_errors() {
        use crate::AgentSkillUpgradeRefusal as Skill;
        assert_eq!(
            classify_failure(
                "mutation_ledger_busy",
                "runtime mutation ledger worker capacity is exhausted",
                true,
                true,
            ),
            AdapterError::RuntimeLedgerHold(
                "mutation_ledger_busy: runtime mutation ledger worker capacity is exhausted".into()
            ),
        );
        for (code, detail, retryable, expected) in [
            (
                "try_again",
                "later",
                true,
                AdapterError::Unavailable("try_again: later".into()),
            ),
            (
                "attachment_upload_conflict",
                "original receipt",
                false,
                AdapterError::OperationIdentityConflict(
                    "attachment_upload_conflict: original receipt".into(),
                ),
            ),
            (
                "at_capacity",
                "occupied",
                false,
                AdapterError::AtCapacity("at_capacity: occupied".into()),
            ),
            (
                "unexpected",
                "exact detail",
                false,
                AdapterError::Rejected("unexpected: exact detail".into()),
            ),
        ] {
            assert_eq!(classify_failure(code, detail, retryable, true), expected);
        }
        for (code, expected) in [
            ("agent_skill_upgrade_modified", Skill::Modified),
            (
                "agent_skill_upgrade_previous_unavailable",
                Skill::PreviousUnavailable,
            ),
            ("agent_skill_upgrade_retention_full", Skill::RetentionFull),
            (
                "agent_skill_upgrade_recovery_conflict",
                Skill::RecoveryConflict,
            ),
            (
                "agent_skill_upgrade_preparation_exhausted",
                Skill::PreparationExhausted,
            ),
        ] {
            assert_eq!(
                classify_failure(code, "original", false, true),
                AdapterError::SkillUpgradeRefused(expected)
            );
        }
    }

    #[test]
    fn invalid_command_receipts_keep_exact_rejection() {
        let row = crate::CommandReceipt {
            index: 0,
            exit_code: 0,
            stdout_sha256: "a".repeat(64),
            stderr_sha256: "b".repeat(64),
        };
        assert_eq!(
            validate_command_receipts(std::slice::from_ref(&row), 1),
            Ok(())
        );
        let expected = AdapterError::Rejected("runtime returned an invalid command receipt".into());
        assert_eq!(validate_command_receipts(&[], 1), Err(expected.clone()));
        let invalid = crate::CommandReceipt {
            stderr_sha256: "B".repeat(64),
            ..row
        };
        assert_eq!(validate_command_receipts(&[invalid], 1), Err(expected));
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
