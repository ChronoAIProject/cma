use super::SubscriptionError;
use crate::connections::subscription_store::SubscriptionOperation;
use crate::rules::{admitted_error, owned_payload};
use layer3_adapter::ingress_budget::{
    AdmissionRefusal, AdmittedError, IngressOwnershipPolicy, OwnedWork, SharedOwned,
};
use std::borrow::Borrow;

pub(super) struct Retained<T>(pub(super) SharedOwned<T>);

impl<T> Borrow<T> for Retained<T> {
    // formal: no decision — Borrow the original retained payload.
    fn borrow(&self) -> &T {
        &self.0
    }
}
impl<T> Clone for Retained<T> {
    // formal: no decision — Clone the existing shared handle and retain its custody.
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

// formal: no decision — Construct the fixed custody failure.
pub(super) fn invalid() -> AdmittedError {
    AdmissionRefusal::InvalidPlan {
        phase: "subscription refresh custody",
    }
    .into()
}

// formal: blocked — SharedOwned provides the root and attachment custody observation. | matching_envelopes_do_not_certify_nested_records_or_caches
pub(super) fn check<T>(
    value: &SharedOwned<T>,
    policy: &IngressOwnershipPolicy,
) -> Result<(), AdmittedError> {
    owned_payload(value.shares_custody_domain(policy), ()).ok_or_else(invalid)
}

// formal: blocked — AdmittedError and the adapter payload expose the error's domain. | dynamic_error_custody_is_checked_for_immediate_and_polled_failures
pub(super) fn error(error: AdmittedError, policy: &IngressOwnershipPolicy) -> AdmittedError {
    let adapter_local = match &error {
        AdmittedError::Adapter(payload) => Some(payload.shares_custody_domain(policy)),
        _ => None,
    };
    admitted_error(adapter_local, error).unwrap_or_else(invalid)
}

// formal: blocked — AdmittedOperation polls and OwnedWork supplies the post-poll domain observation. | all_source_operations_refuse_wrong_domain_before_polling
pub(super) async fn source<T>(
    operation: Result<SubscriptionOperation<'_, T>, AdmittedError>,
    policy: &IngressOwnershipPolicy,
) -> Result<OwnedWork<Result<T, SubscriptionError>>, AdmittedError> {
    let operation = operation.map_err(|e| error(e, policy))?;
    let operation =
        owned_payload(operation.shares_custody_domain(policy), operation).ok_or_else(invalid)?;
    let result = operation.await.map_err(|e| error(e, policy))?;
    owned_payload(result.shares_custody_domain(policy), result).ok_or_else(invalid)
}
