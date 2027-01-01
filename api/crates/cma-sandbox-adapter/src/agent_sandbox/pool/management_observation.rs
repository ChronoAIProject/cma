//! Observe or create an exact native pool resource.

use kube::{
    api::{DynamicObject, PostParams},
    Api, ResourceExt,
};

use super::{
    management_target_policy::pool_create_readback,
    model_verify::{verify, PoolVerificationError},
};

#[derive(Debug)]
pub enum PoolObservationError {
    Provider(kube::Error),
    Verification(PoolVerificationError),
}

// formal: blocked — Read or create the exact named definition. | Kubernetes GET and original object verification | Refuse a failed read or mismatched existing object before any POST. | pool_management_target::pool_observation_never_creates_after_a_failed_or_replaced_read
pub async fn ensure_pool_definition(
    api: &Api<DynamicObject>,
    desired: &DynamicObject,
) -> Result<DynamicObject, PoolObservationError> {
    match api
        .get_opt(&desired.name_any())
        .await
        .map_err(PoolObservationError::Provider)?
    {
        Some(actual) => {
            verify(&actual, desired).map_err(PoolObservationError::Verification)?;
            Ok(actual)
        }
        None => create_pool_definition(api, desired).await,
    }
}

// formal: blocked — Reconcile a single Create by reading the original name after a failed reply. | Kubernetes POST and GET and original object verification | Verify the returned object and preserve the original POST or GET error selected by the readback rule. | pool_management_target::pool_create_recovers_once_and_preserves_provider_error_order
pub async fn create_pool_definition(
    api: &Api<DynamicObject>,
    desired: &DynamicObject,
) -> Result<DynamicObject, PoolObservationError> {
    let actual = match api.create(&PostParams::default(), desired).await {
        Ok(actual) => actual,
        Err(error) => {
            // A transport error can leave the original write in flight at the API server.
            let observed = api.get_opt(&desired.name_any()).await;
            pool_create_readback(error, observed).map_err(PoolObservationError::Provider)?
        }
    };
    verify(&actual, desired).map_err(PoolObservationError::Verification)?;
    Ok(actual)
}
