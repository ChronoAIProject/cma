//! Definitions that move to `cma-operation-runner`.

use super::*;

pub(crate) fn persisted_sandbox_status(
    kind: MajorOpKind,
) -> Result<OperationStatus, SandboxStoreError> {
    Ok(match kind {
        MajorOpKind::ClaimPreparedSandbox | MajorOpKind::ProvisionSandbox => {
            OperationStatus::Provisioning
        }
        MajorOpKind::PauseSandbox => OperationStatus::Pausing,
        MajorOpKind::ReviveSandbox => OperationStatus::Reviving,
        MajorOpKind::UpdateSandboxImage => OperationStatus::Rotating,
        MajorOpKind::RetireSandbox => OperationStatus::Retiring,
        _ => {
            return Err(SandboxStoreError::InvalidTransaction(
                "Sandbox worker received a child operation",
            ));
        }
    })
}
