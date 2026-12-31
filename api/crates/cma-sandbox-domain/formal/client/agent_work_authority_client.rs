use cma_sandbox_domain::agent_operation_error::{
    funding_operation_error, AgentOperationError, FundingError,
};
use cma_sandbox_domain::agent_work_authority::AgentWorkAuthority;
use cma_sandbox_domain::SandboxCredentialPrerequisiteError;
use vstd::prelude::*;

verus! {

pub fn check_work_authority(holder: String) {
    let result = AgentWorkAuthority::new(holder, 0);
    let ghost invalid = match &result {
        Err(AgentOperationError::InvalidRequest(detail)) =>
            detail@ == "agent work authority is invalid"@,
        _ => false,
    };
    assert(invalid); // checks agent_work_authority_rule with agent_work_authority_client::check_work_authority in agent_work_authority::authority_keeps_the_exact_holder_and_fence
}

pub fn check_operation_code() {
    let code = AgentOperationError::StaleWorkAuthority.code();
    assert(code@ == "agent_work_authority_stale"@); // checks agent_operation_code_rule with agent_work_authority_client::check_operation_code in agent_work_authority::errors_keep_the_existing_codes_and_details
}

pub fn check_funding_error() {
    let refused = funding_operation_error(FundingError::Unsupported);
    let unavailable = funding_operation_error(FundingError::Unavailable);
    assert(refused is ModelFundingUnsupported && unavailable is ModelFunding); // checks funding_operation_error_rule with agent_work_authority_client::check_funding_error in agent_work_authority::errors_keep_the_existing_codes_and_details
}

pub fn check_credential_error() {
    let code = SandboxCredentialPrerequisiteError::SetupRequired.code();
    assert(code@ == "sandbox_credential_setup_required"@); // checks credential_prerequisite_error_rule with agent_work_authority_client::check_credential_error in agent_work_authority::errors_keep_the_existing_codes_and_details
}

}
