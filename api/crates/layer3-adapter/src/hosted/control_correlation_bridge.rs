//! Bind unchanged Layer 3 refusal and fixture behavior to lower receipt checks.
use cma_sandbox_adapter::hosted_control_correlation as correlation;

pub(super) use correlation::{prepared_install_evidence_matches, prepared_install_sha256};
use super::{HostedMutation, HostedMutationReceipt};
use crate::wire::{RequestFrame, ResponseFrame};
#[cfg(test)]
use crate::wire::v4;

pub(super) fn validate_mutation_home(
    handle: &crate::RuntimeHandle,
    request: &HostedMutation,
    receipt: &HostedMutationReceipt,
) -> crate::Result<()> {
    #[cfg(test)]
    let fixture_home = Some("/home");
    #[cfg(not(test))]
    let fixture_home = None;
    correlation::validate_mutation_home(handle, fixture_home, request, receipt).map_err(Into::into)
}

pub(super) fn validate_mutation(
    request: &HostedMutation,
    receipt: &HostedMutationReceipt,
) -> crate::Result<()> {
    correlation::validate_mutation(request, receipt).map_err(Into::into)
}

pub(super) fn validate(request: &RequestFrame, response: &ResponseFrame) -> crate::Result<()> {
    correlation::validate(request, response).map_err(Into::into)
}

#[cfg(test)]
#[path = "control_correlation_tests.rs"]
mod tests;
