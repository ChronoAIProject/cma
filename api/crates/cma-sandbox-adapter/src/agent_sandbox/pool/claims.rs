//! Native warm-pool Claim provider effects and receipts.

use std::{future::Future, time::Duration};

use cma_runtime_wire::agent_sandbox::model::dns_label;
use kube::{
    api::{DeleteParams, DynamicObject, Preconditions, PropagationPolicy},
    Api, ResourceExt,
};

use super::{
    claims_policy::{
        native_claim_assignment_matches, native_claim_delete_was_absent,
        native_claim_matches_receipt, native_claim_no_overrides, native_claim_plan,
        NativeClaimOverrideShape, NativeClaimPlan,
    },
    model_verify::{self, PoolVerificationError},
    reconciliation_policy::reconcile_value_matches,
};

#[derive(Debug)]
pub enum NativeClaimError {
    Provider(kube::Error),
    Shape(PoolVerificationError),
    Rejected(&'static str),
    Unavailable(&'static str),
}

pub struct RetainedClaim<'a> {
    pub name: &'a str,
    pub uid: &'a str,
    pub assignment: Option<&'a str>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ObservedClaim {
    pub name: String,
    pub uid: String,
    pub resource_version: String,
    pub assignment: Option<String>,
}

pub struct ClaimBinding<Check, Validate> {
    pub speculate: bool,
    pub check: Check,
    pub validate_pool: Validate,
}

// formal: blocked — Read or create the original named native Claim. | Kubernetes named GET, an optional read-only binding future, and the typed dispatch callbacks | Admit the original journal after the provider observation and before consuming its result. Only a missing Claim may validate binding and create; verify a retained Claim before journal observation. | native_claims::existing_claim_does_not_wait_for_a_binding
pub async fn claim_or_create<P, E, Check, Observe, Create>(
    claims: &Api<DynamicObject>,
    desired: &DynamicObject,
    binding: ClaimBinding<Check, impl FnOnce() -> Result<(), E>>,
    prepare_post: impl FnOnce() -> Result<Option<P>, E>,
    observe_post: impl FnOnce(P, &DynamicObject) -> Observe,
    create: impl FnOnce(Option<P>) -> Create,
) -> Result<ObservedClaim, E>
where
    E: From<NativeClaimError>,
    Check: Future<Output = Result<(), E>>,
    Observe: Future<Output = Result<(), E>>,
    Create: Future<Output = Result<DynamicObject, E>>,
{
    let name = desired.name_any();
    let observed = claims.get_opt(&name);
    let check = binding.check;
    tokio::pin!(observed, check);
    let (observed, policy) = if binding.speculate {
        tokio::select! {
            observed = &mut observed => (observed, None),
            policy = &mut check => (observed.await, Some(policy)),
        }
    } else {
        (observed.await, None)
    };
    let post = prepare_post()?;
    let actual = match native_claim_plan(observed.map_err(NativeClaimError::Provider)?, post) {
        NativeClaimPlan::Reuse(actual) => actual,
        NativeClaimPlan::Observe(actual, post) => {
            verify_claim(&actual, desired)?;
            observe_post(post, &actual).await?;
            actual
        }
        NativeClaimPlan::Create(post) => {
            (binding.validate_pool)()?;
            if let Some(policy) = policy {
                policy?;
            } else {
                check.await?;
            }
            create(post).await?
        }
    };
    verify_claim(&actual, desired)?;
    claim_receipt(&actual).map_err(Into::into)
}

// formal: blocked — Confirm absence by polling the exact Claim name. | Kubernetes named GET and Tokio monotonic timer | A missing object completes, a replacement UID refuses, and the original polling delay and deadline bound the wait. | native_claims::claim_absence_refuses_replacement_and_times_out
pub async fn wait_claim_absent(
    claims: &Api<DynamicObject>,
    name: &str,
    uid: &str,
) -> Result<(), NativeClaimError> {
    tokio::time::timeout(Duration::from_secs(120), async {
        loop {
            let Some(claim) = claims
                .get_opt(name)
                .await
                .map_err(NativeClaimError::Provider)?
            else {
                return Ok(());
            };
            if !reconcile_value_matches(claim.metadata.uid.as_deref(), uid) {
                return Err(NativeClaimError::Rejected(
                    "native claim UID changed during retirement",
                ));
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    })
    .await
    .map_err(|_| NativeClaimError::Unavailable("native claim retirement is still pending"))?
}

// formal: blocked — Observe the exact retained Claim and preserve its assignment. | Kubernetes named GET, typed identity and provider JSON | Validate receipt before read; verify provider shape before UID, construct the receipt, then enforce any previous assignment. | native_claims::observed_claim_keeps_its_original_identity_and_assignment
pub async fn observe_claim(
    claims: &Api<DynamicObject>,
    original: RetainedClaim<'_>,
    desired: &DynamicObject,
) -> Result<(ObservedClaim, DynamicObject), NativeClaimError> {
    verify_retained_receipt(&original, desired)?;
    let actual = claims
        .get_opt(original.name)
        .await
        .map_err(NativeClaimError::Provider)?
        .ok_or(NativeClaimError::Unavailable(
            "native claim no longer exists",
        ))?;
    verify_claim(&actual, desired)?;
    if !reconcile_value_matches(actual.metadata.uid.as_deref(), original.uid) {
        return Err(NativeClaimError::Rejected("native claim UID changed"));
    }
    let observed = claim_receipt(&actual)?;
    if !native_claim_assignment_matches(original.assignment, observed.assignment.as_deref()) {
        return Err(NativeClaimError::Rejected(
            "native claim changed its assigned Sandbox",
        ));
    }
    Ok((observed, actual))
}

// formal: blocked — Send foreground deletion only for the original verified Claim. | Kubernetes named GET and DELETE and the original rollback guard | Check UID before shape, and assignment before status. Pass actual UID and version to DELETE only after fresh confirmation. Accept the existing 404 as success. | native_claims::delete_confirms_after_read_and_uses_actual_preconditions
pub async fn delete_claim<E: From<NativeClaimError>>(
    claims: &Api<DynamicObject>,
    original: RetainedClaim<'_>,
    desired: &DynamicObject,
    confirm: impl Future<Output = Result<(), E>>,
) -> Result<(), E> {
    verify_retained_receipt(&original, desired)?;
    let Some(actual) = claims
        .get_opt(original.name)
        .await
        .map_err(NativeClaimError::Provider)?
    else {
        return Ok(());
    };
    if !reconcile_value_matches(actual.metadata.uid.as_deref(), original.uid) {
        return Err(NativeClaimError::Rejected("native claim UID changed before deletion").into());
    }
    let mut observed = actual.clone();
    observed.metadata.deletion_timestamp = None;
    verify_claim(&observed, desired)?;
    if original.assignment.is_some()
        && !native_claim_assignment_matches(
            original.assignment,
            claim_receipt(&observed)?.assignment.as_deref(),
        )
    {
        return Err(NativeClaimError::Rejected(
            "native claim changed its assigned Sandbox before deletion",
        )
        .into());
    }
    if actual.metadata.deletion_timestamp.is_some() {
        return Ok(());
    }
    let params = DeleteParams {
        propagation_policy: Some(PropagationPolicy::Foreground),
        preconditions: Some(Preconditions {
            uid: actual.uid(),
            resource_version: actual.resource_version(),
        }),
        ..Default::default()
    };
    confirm.await?;
    match claims.delete(original.name, &params).await {
        Ok(_) => Ok(()),
        Err(kube::Error::Api(error)) if native_claim_delete_was_absent(error.code) => Ok(()),
        Err(error) => Err(NativeClaimError::Provider(error).into()),
    }
}

// formal: blocked — Validate the retained name and UID before using either in a read. | Kubernetes resource name and Runtime Wire DNS label validation | The actual rendered name and the retained UID feed the receipt rule. | native_claims::observed_claim_keeps_its_original_identity_and_assignment
fn verify_retained_receipt(
    original: &RetainedClaim<'_>,
    desired: &DynamicObject,
) -> Result<(), NativeClaimError> {
    if !native_claim_matches_receipt(original.name, &desired.name_any(), dns_label(original.uid)) {
        return Err(NativeClaimError::Rejected(
            "native claim receipt is invalid",
        ));
    }
    Ok(())
}

// formal: blocked — Verify the base resource and reject all four unadmitted overrides. | Kubernetes resource verification and raw Serde JSON shape | Propagate the original shape error first. Null and empty containers of the expected kind carry no overrides; nonempty or mistyped values refuse. | native_claims::claim_overrides_use_exact_raw_container_shapes
pub fn verify_claim(
    actual: &DynamicObject,
    desired: &DynamicObject,
) -> Result<(), NativeClaimError> {
    model_verify::verify(actual, desired).map_err(NativeClaimError::Shape)?;
    let spec = &actual.data["spec"];
    if !native_claim_no_overrides(
        override_shape(spec.get("env")),
        override_shape(spec.get("volumeClaimTemplates")),
        override_shape(spec.get("lifecycle")),
        override_shape(spec.get("additionalPodMetadata")),
    ) {
        return Err(NativeClaimError::Rejected(
            "native claim contains unadmitted overrides",
        ));
    }
    Ok(())
}

// formal: blocked — Carry the raw JSON container kind and exact length to the Claim admission rule. | Serde JSON variant and container metadata | Preserve the shape of the original field, with missing and null retaining their identical meaning. | native_claims::claim_overrides_use_exact_raw_container_shapes
fn override_shape(value: Option<&serde_json::Value>) -> NativeClaimOverrideShape {
    use serde_json::Value;

    match value {
        None | Some(Value::Null) => NativeClaimOverrideShape::Missing,
        Some(Value::Array(values)) => NativeClaimOverrideShape::Array(values.len()),
        Some(Value::Object(values)) => NativeClaimOverrideShape::Object(values.len()),
        Some(Value::Bool(_) | Value::Number(_) | Value::String(_)) => {
            NativeClaimOverrideShape::Other
        }
    }
}

// formal: blocked — Project the exact provider Claim receipt. | Kubernetes metadata, Serde path lookup and Runtime Wire DNS label validation | Ignore missing, non-string or empty assignment; validate any named member before requiring UID then version. | native_claims::claim_receipt_preserves_assignment_and_error_order
pub fn claim_receipt(actual: &DynamicObject) -> Result<ObservedClaim, NativeClaimError> {
    let assignment = actual
        .data
        .pointer("/status/sandbox/name")
        .and_then(|value| value.as_str())
        .filter(|value| !value.is_empty());
    if assignment.is_some_and(|name| !dns_label(name)) {
        return Err(NativeClaimError::Rejected(
            "native claim reports an invalid Sandbox name",
        ));
    }
    Ok(ObservedClaim {
        name: actual.name_any(),
        uid: actual
            .uid()
            .ok_or(NativeClaimError::Rejected("native claim UID missing"))?,
        resource_version: actual
            .resource_version()
            .ok_or(NativeClaimError::Rejected("native claim version missing"))?,
        assignment: assignment.map(str::to_owned),
    })
}
