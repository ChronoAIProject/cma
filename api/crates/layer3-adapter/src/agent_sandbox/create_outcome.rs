use std::error::Error as StdError;

use cma_sandbox_adapter::{create_disposition, CreateDisposition, CreateEvidence, CreatePolicy};
use hyper_util::client::legacy::Error as ClientError;
use kube::client::AuthError;

use super::connection::MetadataPreDispatchError;

/// Translate the pinned Kubernetes client's own response and error evidence.
// formal: core — Translate API status and typed failures before request dispatch. | cma_sandbox_adapter::create_disposition
pub(super) fn outcome<T>(policy: CreatePolicy, result: &kube::Result<T>) -> CreateDisposition {
    let evidence = match result {
        Ok(_) => CreateEvidence::Applied,
        Err(kube::Error::Api(status)) => CreateEvidence::Status {
            code: status.code,
            reason: &status.reason,
        },
        Err(error) => std::iter::successors(Some(error as &(dyn StdError + 'static)), |&cause| {
            cause.source()
        })
        .find_map(|cause| {
            if cause.is::<MetadataPreDispatchError>() || cause.is::<AuthError>() {
                // Both credential layers return these errors before calling the cluster client.
                Some(CreateEvidence::FailedBeforeDispatch)
            } else {
                // The outer legacy error describes the phase of this HTTP request.
                cause.downcast_ref::<ClientError>().map(|client| {
                    if client.is_connect() {
                        CreateEvidence::FailedConnect
                    } else {
                        CreateEvidence::OtherFailure
                    }
                })
            }
        })
        .unwrap_or(CreateEvidence::OtherFailure),
    };
    create_disposition(policy, evidence)
}

#[cfg(test)]
#[path = "create_outcome/tests.rs"]
mod tests;
