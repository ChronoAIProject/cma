use cma_sandbox_domain::agent_operation_error::{
    AgentOperationError, AgentRuntimeError, FundingError,
};
use cma_sandbox_domain::agent_work_authority::AgentWorkAuthority;
use cma_sandbox_domain::budget_error::BudgetError;
use cma_sandbox_domain::SandboxCredentialPrerequisiteError;

#[test]
fn authority_keeps_the_exact_holder_and_fence() {
    for holder in ["", " \t\n", "\u{2003}\u{a0}"] {
        assert_eq!(
            AgentWorkAuthority::new(holder.into(), 1),
            Err(AgentOperationError::InvalidRequest(
                "agent work authority is invalid".into()
            ))
        );
    }
    assert_eq!(
        AgentWorkAuthority::new("worker".into(), 0),
        Err(AgentOperationError::InvalidRequest(
            "agent work authority is invalid".into()
        ))
    );
    for (holder, fence) in [(" \u{2003}worker\n ", 1), ("\u{200b}", u64::MAX)] {
        assert_eq!(
            AgentWorkAuthority::new(holder.into(), fence),
            Ok(AgentWorkAuthority {
                holder: holder.into(),
                fence,
            })
        );
    }
}

#[test]
fn errors_keep_the_existing_codes_and_details() {
    let invalid = AgentOperationError::from(
        cma_conversation_types::ConversationValueError::InvalidRequest("bad value".into()),
    );
    assert_eq!(invalid.code(), "invalid_agent_operation");
    assert_eq!(invalid.to_string(), "agent request is invalid: bad value");
    let stale = AgentOperationError::StaleWorkAuthority;
    assert_eq!(stale.code(), "agent_work_authority_stale");
    assert_eq!(stale.to_string(), "agent lifecycle authority is stale");
    assert_eq!(
        AgentOperationError::from(FundingError::Unsupported),
        AgentOperationError::ModelFundingUnsupported,
    );
    let funding = AgentOperationError::from(FundingError::Unavailable);
    assert_eq!(
        funding,
        AgentOperationError::ModelFunding(FundingError::Unavailable)
    );
    assert_eq!(funding.code(), "model_funding_refused");
    assert_eq!(
        funding.to_string(),
        "model funding is temporarily unavailable"
    );
    let credential = AgentOperationError::from(SandboxCredentialPrerequisiteError::SetupRequired);
    assert_eq!(credential.code(), "sandbox_credential_setup_required");
    assert_eq!(
        credential.to_string(),
        "renewable Sandbox credential setup is required"
    );
    let budget = AgentOperationError::Budget(BudgetError::OwnerExhausted);
    assert_eq!(budget.code(), "owner_budget_exhausted");
    let attachment =
        AgentOperationError::RuntimeAttachmentUnavailable(AgentRuntimeError::StaleGeneration);
    assert_eq!(attachment.code(), "agent_runtime_unavailable");
    assert_eq!(
        attachment.to_string(),
        "agent runtime attachment is unavailable: agent runtime generation is stale",
    );
}
