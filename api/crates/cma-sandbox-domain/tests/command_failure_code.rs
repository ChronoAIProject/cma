use cma_sandbox_domain::budget_error::BudgetError;
use cma_sandbox_domain::command_failure_code::{
    command_failure_from_ordinal, command_failure_wire_form, CommandFailureCode,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename = "CommandFailureCode", rename_all = "snake_case")]
enum LegacyCommandFailureCode {
    QueueTimeout,
    SandboxReviveTimeout,
    AuthorityRevoked,
    AuthorityUnavailable,
    CredentialSetupRequired,
    ConnectionsRequired,
    AgentUnavailable,
    TargetTurnChanged,
    RuntimeUnavailable,
    RuntimeLost,
    ExecutionFailed,
    OwnerBudgetExhausted,
    TurnBudgetExhausted,
    BudgetUnavailable,
    PlatformBudgetExhausted,
    SessionCapacityUnavailable,
}

#[test]
fn stored_command_failure_forms_match_the_legacy_codec() {
    for (ordinal, (code, legacy, tag)) in [
        (
            CommandFailureCode::QueueTimeout,
            LegacyCommandFailureCode::QueueTimeout,
            "queue_timeout",
        ),
        (
            CommandFailureCode::SandboxReviveTimeout,
            LegacyCommandFailureCode::SandboxReviveTimeout,
            "sandbox_revive_timeout",
        ),
        (
            CommandFailureCode::AuthorityRevoked,
            LegacyCommandFailureCode::AuthorityRevoked,
            "authority_revoked",
        ),
        (
            CommandFailureCode::AuthorityUnavailable,
            LegacyCommandFailureCode::AuthorityUnavailable,
            "authority_unavailable",
        ),
        (
            CommandFailureCode::CredentialSetupRequired,
            LegacyCommandFailureCode::CredentialSetupRequired,
            "credential_setup_required",
        ),
        (
            CommandFailureCode::ConnectionsRequired,
            LegacyCommandFailureCode::ConnectionsRequired,
            "connections_required",
        ),
        (
            CommandFailureCode::AgentUnavailable,
            LegacyCommandFailureCode::AgentUnavailable,
            "agent_unavailable",
        ),
        (
            CommandFailureCode::TargetTurnChanged,
            LegacyCommandFailureCode::TargetTurnChanged,
            "target_turn_changed",
        ),
        (
            CommandFailureCode::RuntimeUnavailable,
            LegacyCommandFailureCode::RuntimeUnavailable,
            "runtime_unavailable",
        ),
        (
            CommandFailureCode::RuntimeLost,
            LegacyCommandFailureCode::RuntimeLost,
            "runtime_lost",
        ),
        (
            CommandFailureCode::ExecutionFailed,
            LegacyCommandFailureCode::ExecutionFailed,
            "execution_failed",
        ),
        (
            CommandFailureCode::OwnerBudgetExhausted,
            LegacyCommandFailureCode::OwnerBudgetExhausted,
            "owner_budget_exhausted",
        ),
        (
            CommandFailureCode::TurnBudgetExhausted,
            LegacyCommandFailureCode::TurnBudgetExhausted,
            "turn_budget_exhausted",
        ),
        (
            CommandFailureCode::BudgetUnavailable,
            LegacyCommandFailureCode::BudgetUnavailable,
            "budget_unavailable",
        ),
        (
            CommandFailureCode::PlatformBudgetExhausted,
            LegacyCommandFailureCode::PlatformBudgetExhausted,
            "platform_budget_exhausted",
        ),
        (
            CommandFailureCode::SessionCapacityUnavailable,
            LegacyCommandFailureCode::SessionCapacityUnavailable,
            "session_capacity_unavailable",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let text = serde_json::to_string(&code).unwrap();
        assert_eq!(text, format!("\"{tag}\""));
        assert_eq!(text, serde_json::to_string(&legacy).unwrap());
        assert_eq!(
            serde_json::from_str::<CommandFailureCode>(&text).unwrap(),
            code
        );
        assert_eq!(command_failure_wire_form(code), (ordinal as u32, tag));
        assert_eq!(command_failure_from_ordinal(ordinal as u32), Some(code));
    }
    assert_eq!(command_failure_from_ordinal(16), None);
    assert_eq!(command_failure_from_ordinal(u32::MAX), None);
    for text in [
        "\"execution_failed\"",
        "{\"queue_timeout\":null}",
        "{\"queue_timeout\":1}",
        "\"QueueTimeout\"",
        "\"future_unknown\"",
        "\"\"",
        "null",
        "0",
        "true",
        "[]",
        "{}",
        "[\"runtime_lost\"]",
        "{\"runtime_lost\":null,\"other\":null}",
        "",
        "\"queue_timeout",
    ] {
        let old = serde_json::from_str::<LegacyCommandFailureCode>(text)
            .map(|code| format!("{code:?}"))
            .map_err(|error| error.to_string());
        let new = serde_json::from_str::<CommandFailureCode>(text)
            .map(|code| format!("{code:?}"))
            .map_err(|error| error.to_string());
        assert_eq!(old, new, "{text}");
    }
}

#[test]
fn command_failures_keep_exact_budget_and_legacy_projections() {
    use CommandFailureCode::*;
    for (budget, code, projected) in [
        (
            BudgetError::OwnerExhausted,
            OwnerBudgetExhausted,
            BudgetError::OwnerExhausted,
        ),
        (
            BudgetError::TurnExhausted,
            TurnBudgetExhausted,
            BudgetError::TurnExhausted,
        ),
        (
            BudgetError::Unavailable,
            BudgetUnavailable,
            BudgetError::Unavailable,
        ),
        (
            BudgetError::InvalidPolicy,
            BudgetUnavailable,
            BudgetError::Unavailable,
        ),
        (
            BudgetError::PlatformExhausted,
            PlatformBudgetExhausted,
            BudgetError::PlatformExhausted,
        ),
    ] {
        assert_eq!(CommandFailureCode::from_budget(budget), code);
        assert_eq!(code.budget_error(), Some(projected));
        assert_eq!(code.legacy_code(), ExecutionFailed);
    }
    for code in [
        CredentialSetupRequired,
        ConnectionsRequired,
        SessionCapacityUnavailable,
    ] {
        assert_eq!(code.budget_error(), None);
        assert_eq!(code.legacy_code(), ExecutionFailed);
    }
    for code in [
        QueueTimeout,
        SandboxReviveTimeout,
        AuthorityRevoked,
        AuthorityUnavailable,
        AgentUnavailable,
        TargetTurnChanged,
        RuntimeUnavailable,
        RuntimeLost,
        ExecutionFailed,
    ] {
        assert_eq!(code.budget_error(), None);
        assert_eq!(code.legacy_code(), code);
    }
}
