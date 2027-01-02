//! What the caller of an Agent control gets for a refused read or an unknown commit.
use layer2_core::sandbox::store::{AgentControlStoreError, SandboxStoreError};
use std::fmt::Display;

// formal: blocked — Keep a missing Agent and a corrupt record, and report every other refusal as unavailable. | Layer 2 store errors and Rust formatting | The verifier does not see either error; the test names every one. | agent_control_errors::every_store_error_has_its_control_error
pub fn store_error(error: SandboxStoreError) -> AgentControlStoreError {
    match error {
        SandboxStoreError::NotFound => AgentControlStoreError::NotFound,
        SandboxStoreError::Corrupt(detail) => AgentControlStoreError::Corrupt(detail),
        other => AgentControlStoreError::Unavailable(other.to_string()),
    }
}

/// Report the stored proof of a Stop to the caller of a Restart.
// formal: blocked — Keep a conflict, and report every other refusal as a store error. | Layer 2 store errors | The verifier does not see either error; the test names every one. | agent_control_errors::a_refused_stop_keeps_its_conflict
pub fn stop_error(error: SandboxStoreError) -> AgentControlStoreError {
    match error {
        SandboxStoreError::Conflict => AgentControlStoreError::Conflict,
        other => store_error(other),
    }
}

// formal: blocked — Report a driver error with its own text. | MongoDB driver error and Rust formatting | The text is copied unchanged. | agent_control_errors::a_driver_error_and_an_unknown_commit_keep_their_text
pub fn unavailable(error: mongodb::error::Error) -> AgentControlStoreError {
    AgentControlStoreError::Unavailable(error.to_string())
}

// formal: blocked — Report a control whose commit stays unknown with the reason. | Rust formatting | One fixed text stands before the reason. | agent_control_errors::a_driver_error_and_an_unknown_commit_keep_their_text
pub fn unknown_control(error: impl Display) -> AgentControlStoreError {
    AgentControlStoreError::Unavailable(format!("agent control commit remained unknown: {error}"))
}

/// Report the history of a control to a caller that waits for a store answer.
// formal: blocked — Keep a missing Agent, a corrupt record, an unanswered read and a restricted owner, and report every other refusal as a conflict. | Layer 2 control and store errors | The verifier does not see either error; the test names every one. | agent_control_errors::every_control_error_has_its_store_error
pub fn history_error(error: AgentControlStoreError) -> SandboxStoreError {
    match error {
        AgentControlStoreError::NotFound => SandboxStoreError::NotFound,
        AgentControlStoreError::Corrupt(detail) => SandboxStoreError::Corrupt(detail),
        AgentControlStoreError::Unavailable(detail) => SandboxStoreError::Unavailable(detail),
        AgentControlStoreError::CreditRestricted => SandboxStoreError::CreditRestricted,
        AgentControlStoreError::StatusConflict { .. }
        | AgentControlStoreError::WorkConflict { .. }
        | AgentControlStoreError::StopReasonConflict
        | AgentControlStoreError::Conflict
        | AgentControlStoreError::RestartEvidenceRequired
        | AgentControlStoreError::RestartTurnUnsettled
        | AgentControlStoreError::WorktreeRecoveryConflict
        | AgentControlStoreError::LimitReached { .. } => SandboxStoreError::Conflict,
    }
}
