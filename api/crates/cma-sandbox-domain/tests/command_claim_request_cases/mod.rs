use cma_sandbox_domain::budget_error::BudgetError;
use cma_sandbox_domain::command_claim_request::CommandClaimRequest;
use cma_sandbox_domain::command_ledger_error::CommandLedgerError;
use cma_types::AgentId;

#[test]
fn a_command_claim_uses_exact_utc_seconds_and_holder_bytes() {
    let request = CommandClaimRequest {
        agent_id: AgentId("agt_fixture".into()),
        holder: " worker ".into(),
        now: "2026-12-30T09:00:00Z".into(),
        expires_at: "2026-12-30T09:01:00Z".into(),
    };
    assert_eq!(request.validate(), Ok(()));
    let check_holder = |holder| {
        CommandClaimRequest {
            holder,
            ..request.clone()
        }
        .validate()
    };
    let check_expiry = |expires_at: &str| {
        CommandClaimRequest {
            expires_at: expires_at.into(),
            ..request.clone()
        }
        .validate()
    };
    assert_eq!(check_holder("é".repeat(128)), Ok(()));
    assert_eq!(
        check_holder("é".repeat(129)),
        Err(CommandLedgerError::Invalid)
    );
    assert_eq!(
        check_holder(" \u{2003} ".into()),
        Err(CommandLedgerError::Invalid)
    );
    assert_eq!(
        check_holder("w\u{0085}k".into()),
        Err(CommandLedgerError::Invalid)
    );
    assert_eq!(check_expiry("2026-12-30T09:00:01Z"), Ok(()));
    for expires_at in [
        "2026-12-30T09:00:00Z",
        "2026-12-30T08:59:59Z",
        "2026-12-30T09:01:01Z",
        "2026-12-30T09:01:00+00:00",
    ] {
        assert_eq!(check_expiry(expires_at), Err(CommandLedgerError::Invalid));
    }
    let invalid_start = CommandClaimRequest {
        now: String::new(),
        ..request
    };
    assert_eq!(invalid_start.validate(), Err(CommandLedgerError::Invalid));
}

#[test]
fn command_ledger_refusals_keep_their_codes() {
    use CommandLedgerError::*;

    for (error, code) in [
        (
            Budget(BudgetError::OwnerExhausted),
            "owner_budget_exhausted",
        ),
        (Budget(BudgetError::TurnExhausted), "turn_budget_exhausted"),
        (Budget(BudgetError::Unavailable), "budget_unavailable"),
        (Budget(BudgetError::InvalidPolicy), "budget_unavailable"),
        (
            Budget(BudgetError::PlatformExhausted),
            "platform_budget_exhausted",
        ),
        (
            OwnerBudgetExhausted { reset_at: 42 },
            "owner_budget_exhausted",
        ),
        (AdmissionPaused, "admission_paused"),
        (SessionCapacityUnavailable, "session_capacity_unavailable"),
        (
            ApprovalRequiresExternalCaller,
            "approval_requires_external_caller",
        ),
        (Invalid, "invalid_agent_command"),
        (NotFound, "agent_not_found"),
        (IdempotencyConflict, "agent_command_key_conflict"),
        (Conflict, "agent_command_admission_conflict"),
        (ControlBusy, "response_control_busy"),
        (KnownAborted, "agent_command_admission_conflict"),
        (StaleClaim, "agent_command_claim_stale"),
        (NotAdmissible, "agent_command_not_admissible"),
        (QueueFull, "agent_command_queue_full"),
        (Corrupt, "agent_command_ledger_corrupt"),
        (Unavailable, "agent_command_ledger_unavailable"),
    ] {
        assert_eq!(error.code(), code);
    }
    assert_eq!(
        KnownAborted.to_string(),
        "Agent admission reservation was conclusively aborted"
    );
    assert_eq!(
        Budget(BudgetError::InvalidPolicy).to_string(),
        "budget policy is invalid"
    );
}
