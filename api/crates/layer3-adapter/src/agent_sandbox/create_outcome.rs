use std::error::Error as StdError;

use cma_sandbox_adapter::{create_disposition, CreateDisposition, CreateEvidence, CreatePolicy};

/// Translate the pinned Kubernetes client's own response and error evidence.
// formal: core — Translate kube API status or the legacy client's connection phase. | cma_sandbox_adapter::create_disposition
pub(super) fn outcome<T>(policy: CreatePolicy, result: &kube::Result<T>) -> CreateDisposition {
    let evidence = match result {
        Ok(_) => CreateEvidence::Applied,
        Err(kube::Error::Api(status)) => CreateEvidence::Status {
            code: status.code,
            reason: &status.reason,
        },
        Err(error) => {
            // The outer legacy error is the phase of this HTTP request. Errors
            // from writing or reading the response do not prove non-delivery.
            let legacy =
                std::iter::successors(Some(error as &(dyn StdError + 'static)), |&cause| {
                    cause.source()
                })
                .find_map(|cause| cause.downcast_ref::<hyper_util::client::legacy::Error>());
            if legacy.is_some_and(hyper_util::client::legacy::Error::is_connect) {
                CreateEvidence::FailedConnect
            } else {
                CreateEvidence::OtherFailure
            }
        }
    };
    create_disposition(policy, evidence)
}

#[cfg(test)]
#[path = "create_outcome/tests.rs"]
mod tests;
