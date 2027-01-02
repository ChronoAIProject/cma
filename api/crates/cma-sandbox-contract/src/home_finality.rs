use cma_runtime_wire::home_request_equality::same_volume_request;
use cma_runtime_wire::home_volume::HomeVolumeRequest;
use cma_runtime_wire::provider_finality::{digest, identifier};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_provision_spec.rs");

use serde::{Deserialize, Serialize};

/// This receipt makes no claim about a CSI backing volume or physical disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HomeCleanupScope {
    NamespacedClaim,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HomeAttachmentRefusal<E> {
    Receipt(E),
    ForeignSandbox,
}

/// Rule — Preserve the allocation receipt refusal before comparing the original Sandbox identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_attachment_validation_result(receipt, original, sandbox, result)))]
pub fn home_attachment_validation<E>(
    receipt: Result<(), E>,
    original: &str,
    sandbox: &str,
) -> Result<(), HomeAttachmentRefusal<E>> {
    match receipt {
        Err(error) => Err(HomeAttachmentRefusal::Receipt(error)),
        Ok(()) if original != sandbox => Err(HomeAttachmentRefusal::ForeignSandbox),
        Ok(()) => Ok(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeProvisionObservation<'a, E> {
    Scope(Result<(), E>),
    Attachment(Result<(), E>),
    Identity {
        provider_scope: &'a str,
        request_scope: Option<&'a str>,
        operation: &'a str,
        resource_version: &'a str,
        response_digest: &'a str,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HomeProvisionAction<E> {
    ReadAttachment,
    ReadIdentity,
    Refuse(E),
    ForeignScope,
    InvalidIdentity,
    Ready,
}

/// Rule — Validate provider scope and Home before refusing foreign scope or invalid creation acknowledgement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_provision_validation_result(observed, result)))]
pub fn home_provision_validation<E>(
    observed: HomeProvisionObservation<'_, E>,
) -> HomeProvisionAction<E> {
    use HomeProvisionAction as Action;
    use HomeProvisionObservation as Observation;
    match observed {
        Observation::Scope(Ok(())) => Action::ReadAttachment,
        Observation::Attachment(Ok(())) => Action::ReadIdentity,
        Observation::Scope(Err(error)) | Observation::Attachment(Err(error)) => {
            Action::Refuse(error)
        }
        Observation::Identity {
            provider_scope,
            request_scope,
            operation,
            resource_version,
            response_digest,
        } => {
            if matches!(request_scope, Some(scope) if scope != provider_scope) {
                Action::ForeignScope
            } else if !identifier(operation)
                || !identifier(resource_version)
                || !digest(response_digest)
            {
                Action::InvalidIdentity
            } else {
                Action::Ready
            }
        }
    }
}

/// Rule — A valid original creation acknowledgement must match the operation, full request and legacy provider scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_provision_original_result(validation, operation, original, requested, native, provider_scope, result)))]
pub fn home_provision_original<E>(
    validation: Result<(), E>,
    operation: (&str, &str),
    original: &HomeVolumeRequest,
    requested: &HomeVolumeRequest,
    native: bool,
    provider_scope: &str,
) -> bool {
    if validation.is_err()
        || operation.0 != operation.1
        || !same_volume_request(original, requested)
        || native
    {
        return false;
    }
    match &requested.scope {
        Some(scope) => scope.as_str() == provider_scope,
        None => false,
    }
}
