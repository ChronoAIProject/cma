//! Observe or create an exact native pool resource.

use kube::{
    api::{DeleteParams, DynamicObject, PostParams, Preconditions},
    Api, ResourceExt,
};

use crate::{create_outcome, CreatePolicy};

use super::super::connection::MetadataPreDispatchError;
use super::{
    management_status::native_pool_target,
    management_target::pool_retirement_markers,
    management_target_policy::{
        bound_pool_read_result, bound_pool_spec_result, bound_surviving_pool_allowed,
        bound_zero_live_pair, cached_pool_delete_result, named_pool_delete_requires_write,
        named_pool_delete_result, pool_create_readback, pool_definition_observation,
        pool_reconcile_create_reply, pool_removal_observation, pool_target_uid_matches,
        BoundPoolSpecError, CachedPoolDelete, NamedPoolDeleteError, PoolDefinitionObservation,
        PoolReconcileCreate, PoolRemovalStatus,
    },
    model_verify::{verify, verify_identity, verify_spec, PoolVerificationError},
    retiring_pod::{foreground_delete_params, RetiringPodError},
    v2_trace::{PoolReconcileTrace, ProviderWrite},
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

// formal: blocked — Check the original template and pool specifications in order. | Kubernetes spec comparison and annotation reads | Read retirement markers only when a spec failed and preserve the original error priority. | pool_management_target::bound_pool_spec_verification_keeps_template_and_retirement_error_priority
pub fn verify_pool_spec_pair(
    template: &DynamicObject,
    desired_template: &DynamicObject,
    pool: &DynamicObject,
    desired_pool: &DynamicObject,
) -> Result<(), BoundPoolSpecError<PoolVerificationError>> {
    let specs =
        verify_spec(template, desired_template).and_then(|()| verify_spec(pool, desired_pool));
    let (retiring, cold_retiring) = if specs.is_err() {
        pool_retirement_markers(pool)
    } else {
        (false, false)
    };
    bound_pool_spec_result(specs, retiring, cold_retiring)
}

#[derive(Debug)]
pub enum BoundPoolReadError<E> {
    Provider(kube::Error),
    Replaced,
    Verification(PoolVerificationError),
    InvalidTarget,
    Retiring,
    Render(E),
}

pub struct BoundPoolDefinitions {
    pub template: Option<DynamicObject>,
    pub pool: Option<(DynamicObject, DynamicObject)>,
}

// formal: blocked — Read the two original Kubernetes definitions in parallel. | Kubernetes GET, typed identity comparison and rendered pool definition | Prefer the qualified template outcome. Check the retained pool UID and identity before examining the retirement markers if the template is missing. | pool_management_target::bound_pool_read_checks_original_identity_and_error_order
pub async fn read_bound_pool_definitions<E>(
    templates: &Api<DynamicObject>,
    pools: &Api<DynamicObject>,
    template: (&str, &str),
    pool: (&str, &str),
    desired_template: &DynamicObject,
    render_pool: impl FnOnce(&DynamicObject, u32) -> Result<DynamicObject, E>,
) -> Result<BoundPoolDefinitions, BoundPoolReadError<E>> {
    let (observed_template, observed_pool) =
        tokio::join!(templates.get_opt(template.0), pools.get_opt(pool.0));

    let observed_template = observed_template
        .map_err(BoundPoolReadError::Provider)
        .and_then(|observed| {
            if let Some(actual) = &observed {
                if !pool_target_uid_matches(Some(template.1), actual.metadata.uid.as_deref()) {
                    return Err(BoundPoolReadError::Replaced);
                }
                verify_identity(actual, desired_template)
                    .map_err(BoundPoolReadError::Verification)?;
            }
            Ok(observed)
        });
    let (observed_template, observed_pool) = bound_pool_read_result(
        observed_template,
        observed_pool.map_err(BoundPoolReadError::Provider),
    )?;

    let pool = match observed_pool {
        None => None,
        Some(actual) => {
            if !pool_target_uid_matches(Some(pool.1), actual.metadata.uid.as_deref()) {
                return Err(BoundPoolReadError::Replaced);
            }
            // A retained UID can reconstruct an expected identity when its template is absent.
            let mut expected_template = desired_template.clone();
            expected_template.metadata.uid = Some(template.1.to_owned());
            let target = native_pool_target(&actual).ok_or(BoundPoolReadError::InvalidTarget)?;
            let desired =
                render_pool(&expected_template, target).map_err(BoundPoolReadError::Render)?;
            verify_identity(&actual, &desired).map_err(BoundPoolReadError::Verification)?;
            if !bound_surviving_pool_allowed(
                observed_template.is_some(),
                pool_retirement_markers(&actual),
            ) {
                return Err(BoundPoolReadError::Retiring);
            }
            Some((actual, desired))
        }
    };
    Ok(BoundPoolDefinitions {
        template: observed_template,
        pool,
    })
}

// formal: blocked — Read the two named objects before confirming bound zero. | Kubernetes named GET via tokio::try_join, retaining the original provider error | Pass through both original reply objects only while both are present and live. | pool_management_target::pool_management_zero::bound_zero_reads_keep_the_original_objects_and_provider_error
pub async fn read_live_pool_pair(
    pools: &Api<DynamicObject>,
    templates: &Api<DynamicObject>,
    pool_name: &str,
    template_name: &str,
) -> Result<Option<(DynamicObject, DynamicObject)>, kube::Error> {
    let (pool, template) =
        tokio::try_join!(pools.get_opt(pool_name), templates.get_opt(template_name))?;
    Ok(bound_zero_live_pair(
        pool.map(|pool| {
            let deleting = pool.metadata.deletion_timestamp.is_some();
            (pool, deleting)
        }),
        template.map(|template| {
            let deleting = template.metadata.deletion_timestamp.is_some();
            (template, deleting)
        }),
    ))
}

// formal: blocked — Retire the exact already-qualified named definition with a foreground UID and version guard. | Kubernetes deletion timestamp, precondition construction and DELETE reply | A deleting object stays pending without another write. Apply the original named DELETE reply rule and preserve provider failures. | pool_management_target::pool_management_fenced::named_pool_delete_checks_preconditions_and_original_reply
pub async fn delete_live_pool_definition(
    api: &Api<DynamicObject>,
    name: &str,
    qualified: &DynamicObject,
) -> Result<bool, NamedPoolDeleteError<RetiringPodError>> {
    if !named_pool_delete_requires_write(qualified.metadata.deletion_timestamp.as_ref()) {
        return Ok(true);
    }
    let params = foreground_delete_params(qualified).map_err(NamedPoolDeleteError::Failure)?;
    let reply = delete_pool_definition(api, name, &params)
        .await
        .map_err(|(status, error)| (status, RetiringPodError::Kubernetes(error)));
    named_pool_delete_result(reply)
}

// formal: blocked — Confirm the named pool and template after the Watch lags. | Kubernetes named GET via tokio::join | Wait for both original replies and give pool error or presence priority. | pool_management_target::pool_management_finality::retirement_readback_requires_both_names_and_pool_first_results
pub async fn confirm_pool_removal(
    pools: &Api<DynamicObject>,
    templates: &Api<DynamicObject>,
    pool_name: &str,
    template_name: &str,
) -> Result<PoolRemovalStatus, kube::Error> {
    let (pool, template) = tokio::join!(pools.get_opt(pool_name), templates.get_opt(template_name));
    pool_removal_observation(pool, template)
}

// formal: blocked — Send a foreground DELETE with the UID qualified from the Watch. | Kubernetes UID-only precondition and DELETE response | Report pending, absence or the exact need for a live read, preserving other provider errors. | pool_management_target::pool_management_cached_retire::cached_delete_uses_only_the_original_uid_and_preserves_provider_replies
pub async fn delete_cached_pool_definition(
    api: &Api<DynamicObject>,
    name: &str,
    uid: &str,
) -> Result<CachedPoolDelete, kube::Error> {
    let params = DeleteParams {
        preconditions: Some(Preconditions {
            uid: Some(uid.to_owned()),
            resource_version: None,
        }),
        ..DeleteParams::foreground()
    };
    cached_pool_delete_result(delete_pool_definition(api, name, &params).await)
}

// formal: blocked — Extract the exact Kubernetes API status while carrying its original error. | Kubernetes DELETE and typed provider error | On transport error leave status absent, and on an acknowledgment drop only the response payload. | pool_management_target::pool_management_cached_retire::cached_delete_uses_only_the_original_uid_and_preserves_provider_replies
async fn delete_pool_definition(
    api: &Api<DynamicObject>,
    name: &str,
    params: &DeleteParams,
) -> Result<(), (Option<u16>, kube::Error)> {
    api.delete(name, params).await.map(|_| ()).map_err(|error| {
        let status = match &error {
            kube::Error::Api(status) => Some(status.code),
            _ => None,
        };
        (status, error)
    })
}

// formal: blocked — Read the original named pool or template when the Watch cannot answer. | Kubernetes named GET and optional synchronized Watch result | Preserve a cached object or cached absence and tag only the synchronized result as cached. | pool_management_target::pool_management_reconcile::named_definition_observation_preserves_the_synchronized_absence
pub async fn observe_reconcile_pool_definition(
    api: &Api<DynamicObject>,
    name: &str,
    cached: Option<Option<DynamicObject>>,
) -> Result<(Option<DynamicObject>, bool), kube::Error> {
    match pool_definition_observation(cached) {
        PoolDefinitionObservation::Cached(cached) => Ok((cached, true)),
        PoolDefinitionObservation::ReadLive => {
            api.get_opt(name).await.map(|observed| (observed, false))
        }
    }
}

// formal: blocked — Record the original template or pool Create and reconcile a failed reply once. | Kubernetes POST and named GET, typed Create evidence, and trace recording | Record the attempt before POST and classify its reply before any GET. Preserve the original acknowledgment, readback object or selected provider error. | pool_management_target::pool_management_reconcile::reconcile_create_retains_reply_kind_error_order_and_unanswered_write
pub async fn reconcile_create_pool_definition(
    api: &Api<DynamicObject>,
    desired: &DynamicObject,
    trace: &mut PoolReconcileTrace,
    write: ProviderWrite,
) -> Result<PoolReconcileCreate<DynamicObject>, kube::Error> {
    trace.create_sent(write);
    let reply = api.create(&PostParams::default(), desired).await;
    trace.create_answered(
        write,
        create_outcome::outcome::<_, MetadataPreDispatchError>(CreatePolicy::Pool, &reply),
    );
    match pool_reconcile_create_reply(reply) {
        Ok(acknowledged) => Ok(acknowledged),
        Err(error) => {
            let observed = api.get_opt(&desired.name_any()).await;
            pool_create_readback(error, observed).map(PoolReconcileCreate::Recovered)
        }
    }
}
