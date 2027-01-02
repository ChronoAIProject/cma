//! Route the credential step of an admitted Cold or Prepared Sandbox create.

use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_types::SandboxId;

use super::OperationContext;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_credential_dispatch_spec.rs");

/// The stored credential source variant used by the create dispatcher.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreateCredentialSource {
    Managed,
    ManagedConnection,
    Provided,
    Binding,
}

/// The original values available at each step of create credential issuance.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreateCredentialObservation<'a, Pending, Material, StoreError, Validation, Time> {
    Admission(&'a SandboxId, &'a OperationContext),
    Validated(Result<(), Validation>),
    Source(CreateCredentialSource, &'a SandboxId, u64),
    Managed(Option<&'a Pending>, u64, &'a OperationContext, Time),
    Supplied(Result<Option<Material>, StoreError>),
}

/// The next effect or exact refusal for create credential issuance.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreateCredentialAction<'a, Material, StoreError, Time> {
    Validate,
    ReadSource,
    CheckManaged,
    ReadSupplied(&'a SandboxId, u64),
    QualifySupplied(Material),
    IssueManaged(&'a OperationContext, u64, Time),
    InvalidAdmission,
    Uncertain,
    StoreFailure(StoreError),
}

/// Rule — Validate the admitted create before reading credential state, then use saved custody or issue the first managed generation under the original grant.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures create_credential_dispatch_result(observed, action)))]
pub fn create_credential_dispatch<'a, Pending, Material, StoreError, Validation, Time>(
    observed: CreateCredentialObservation<'a, Pending, Material, StoreError, Validation, Time>,
) -> CreateCredentialAction<'a, Material, StoreError, Time> {
    use CreateCredentialAction as Action;
    use CreateCredentialObservation as Observation;
    use CreateCredentialSource as Source;

    match observed {
        Observation::Admission(sandbox, operation) => {
            if sandbox.as_str() != operation.sandbox_id.as_str() {
                return Action::InvalidAdmission;
            }
            let lease = operation.lease.observe();
            if matches!(
                lease.kind,
                MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
            ) && matches!(lease.phase, OpExecPhase::Executing)
            {
                Action::Validate
            } else {
                Action::InvalidAdmission
            }
        }
        Observation::Validated(Ok(())) => Action::ReadSource,
        Observation::Validated(Err(_)) => Action::InvalidAdmission,
        Observation::Source(Source::Managed | Source::ManagedConnection, _, _) => {
            Action::CheckManaged
        }
        Observation::Source(Source::Provided | Source::Binding, sandbox, generation) => {
            Action::ReadSupplied(sandbox, generation)
        }
        Observation::Managed(pending, generation, operation, sampled_at) => {
            if pending.is_some() || generation.checked_add(1) != Some(1) {
                Action::Uncertain
            } else {
                Action::IssueManaged(operation, 1, sampled_at)
            }
        }
        Observation::Supplied(Ok(Some(material))) => Action::QualifySupplied(material),
        Observation::Supplied(Ok(None)) => Action::Uncertain,
        Observation::Supplied(Err(error)) => Action::StoreFailure(error),
    }
}
