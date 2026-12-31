pub use cma_sandbox_domain::agent_operation_error::AgentOperationError;

pub fn operation_store_error(error: super::store::SandboxStoreError) -> AgentOperationError {
    use super::store::SandboxStoreError;

    match error {
        SandboxStoreError::NotFound => AgentOperationError::NotFound,
        SandboxStoreError::Budget(reason) => AgentOperationError::Budget(reason),
        SandboxStoreError::AdmissionPaused => AgentOperationError::AdmissionPaused,
        SandboxStoreError::SessionCapacityUnavailable => {
            AgentOperationError::SessionCapacityUnavailable
        }
        SandboxStoreError::Conflict => AgentOperationError::Conflict,
        SandboxStoreError::AuthorityEnded => AgentOperationError::Forbidden,
        SandboxStoreError::CheckpointInProgress => AgentOperationError::CheckpointInProgress,
        SandboxStoreError::SequenceConflict => {
            AgentOperationError::Corrupt("agent log sequence is inconsistent".into())
        }
        SandboxStoreError::AgentLogCapacityExceeded => AgentOperationError::LogCapacityExceeded,
        SandboxStoreError::Corrupt(detail) => AgentOperationError::Corrupt(detail),
        other => AgentOperationError::Unavailable(other.to_string()),
    }
}
