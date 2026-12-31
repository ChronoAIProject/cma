//! Structural identity and spec verification for native warm-pool resources.

use kube::{api::DynamicObject, ResourceExt};
use serde_json::Value;

use super::model_verify_policy::{
    child_spec_path, network_policy_comparison, omitted_spec_field, pool_array_length,
    pool_metadata_value, pool_number_comparison, pool_resource_identity, pool_spec_quantity,
    pool_spec_verdict, DefaultNetworkManagement, DesiredPoolIdentity, MissingNetworkPolicy,
    NetworkPolicyComparison, ObservedPoolIdentity, PoolSpecVerdict, QuantityComparison, SpecPath,
};
use super::quantity::quantity_equal;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PoolVerificationError {
    Identity,
    ConfigurationDrift,
    Conflict,
}

// formal: no decision — Run identity verification before spec verification and propagate the first error.
pub fn verify(
    actual: &DynamicObject,
    desired: &DynamicObject,
) -> Result<(), PoolVerificationError> {
    verify_identity(actual, desired)?;
    verify_spec(actual, desired)
}

// formal: blocked — Match the complete native pool identity and all requested metadata. | kube DynamicObject and metadata maps | Read Kubernetes projections and use agent_sandbox::pool::model_verify_policy::pool_resource_identity and agent_sandbox::pool::model_verify_policy::pool_metadata_value. | native_pool_spec::pool_verification_requires_exact_owned_identity
pub fn verify_identity(
    actual: &DynamicObject,
    desired: &DynamicObject,
) -> Result<(), PoolVerificationError> {
    let observed = ObservedPoolIdentity {
        name: &actual.name_any(),
        namespace: actual.metadata.namespace.as_deref(),
        group_version: actual
            .types
            .as_ref()
            .map(|types| types.api_version.as_str()),
        kind: actual.types.as_ref().map(|types| types.kind.as_str()),
        uid: actual.metadata.uid.as_deref(),
        resource_version: actual.metadata.resource_version.as_deref(),
        deleting: actual.metadata.deletion_timestamp.is_some(),
        owner_count: actual
            .metadata
            .owner_references
            .as_ref()
            .map_or(0, Vec::len),
    };
    let wanted = DesiredPoolIdentity {
        name: &desired.name_any(),
        namespace: desired.metadata.namespace.as_deref(),
        group_version: desired
            .types
            .as_ref()
            .map(|types| types.api_version.as_str()),
        kind: desired.types.as_ref().map(|types| types.kind.as_str()),
    };
    if !pool_resource_identity(observed, wanted)
        || desired.labels().iter().any(|(key, value)| {
            !pool_metadata_value(actual.labels().get(key).map(String::as_str), value)
        })
        || desired.annotations().iter().any(|(key, value)| {
            !pool_metadata_value(actual.annotations().get(key).map(String::as_str), value)
        })
    {
        return Err(PoolVerificationError::Identity);
    }
    Ok(())
}

// formal: blocked — Classify native pool spec comparison and retain the typed mismatch. | kube DynamicObject and Serde JSON | Compare the original spec values and use agent_sandbox::pool::model_verify_policy::pool_spec_verdict. | native_pool_spec::pool_verification_keeps_network_defaults_and_exact_management
pub fn verify_spec(
    actual: &DynamicObject,
    desired: &DynamicObject,
) -> Result<(), PoolVerificationError> {
    let observed_spec = &actual.data["spec"];
    let desired_spec = &desired.data["spec"];
    match pool_spec_verdict(
        desired.types.as_ref().map(|types| types.kind.as_str()),
        network_policy_matches(observed_spec, desired_spec)
            && contains(observed_spec, desired_spec),
    ) {
        PoolSpecVerdict::Matches => Ok(()),
        PoolSpecVerdict::ConfigurationDrift => Err(PoolVerificationError::ConfigurationDrift),
        PoolSpecVerdict::Conflict => Err(PoolVerificationError::Conflict),
    }
}

// formal: blocked — Compare the original opaque policy and management JSON values using the selected route. | Serde JSON object lookup and equality | Pass field presence, the observed policy kind and the management string to agent_sandbox::pool::model_verify_policy::network_policy_comparison. | native_pool_spec::pool_verification_keeps_network_defaults_and_exact_management
fn network_policy_matches(actual: &Value, desired: &Value) -> bool {
    let observed_policy = actual.get("networkPolicy");
    let wanted_policy = desired.get("networkPolicy");
    let observed_management = actual.get("networkPolicyManagement");
    let wanted_management = desired.get("networkPolicyManagement");
    let policy_kind = match observed_policy {
        None => MissingNetworkPolicy::Absent,
        Some(Value::Null) => MissingNetworkPolicy::Null,
        Some(_) => MissingNetworkPolicy::Other,
    };
    let management_kind = match observed_management {
        None => DefaultNetworkManagement::Absent,
        Some(Value::String(mode)) => DefaultNetworkManagement::Name(mode),
        Some(_) => DefaultNetworkManagement::Other,
    };
    match network_policy_comparison(
        wanted_policy,
        policy_kind,
        wanted_management,
        management_kind,
    ) {
        NetworkPolicyComparison::ExactPolicyAndManagement => {
            observed_policy == wanted_policy && observed_management == wanted_management
        }
        NetworkPolicyComparison::ExactManagement => observed_management == wanted_management,
        NetworkPolicyComparison::AcceptDefaults => true,
        NetworkPolicyComparison::Refuse => false,
    }
}

/// Allow ordinary API defaults while comparing every submitted value.
// formal: no decision — Start structural comparison at the root with all three path flags clear.
pub fn contains(actual: &Value, desired: &Value) -> bool {
    contains_field(
        actual,
        desired,
        None,
        SpecPath {
            init: false,
            limits: false,
            readiness: false,
        },
    )
}

// formal: blocked — Traverse each submitted JSON field and ordered array element using the checked comparison rules. | Serde JSON map and array traversal | Use agent_sandbox::pool::model_verify_policy::child_spec_path, omitted_spec_field, pool_array_length, pool_number_comparison and pool_spec_quantity with the exact parent path and observed values. | native_pool_spec::pool_spec_projection_keeps_cardinality_and_context
fn contains_field(actual: &Value, desired: &Value, field: Option<&str>, parent: SpecPath) -> bool {
    match desired {
        Value::Object(fields) => actual.as_object().is_some_and(|observed| {
            fields.iter().all(|(name, value)| match observed.get(name) {
                None => omitted_spec_field(
                    parent,
                    name,
                    value.as_array().is_some_and(Vec::is_empty),
                    value.as_bool(),
                    value.as_u64(),
                ),
                Some(found) => {
                    contains_field(found, value, Some(name), child_spec_path(parent, name))
                }
            })
        }),
        Value::Array(values) => actual.as_array().is_some_and(|observed| {
            pool_array_length(observed.len(), values.len())
                && observed
                    .iter()
                    .zip(values)
                    .all(|(found, value)| contains_field(found, value, field, parent))
        }),
        Value::String(expected) => match pool_spec_quantity(parent, field) {
            QuantityComparison::ExactValue => actual == desired,
            QuantityComparison::Canonical { legacy_init_limit } => {
                actual.as_str().is_some_and(|found| {
                    quantity_equal(found, expected)
                        || legacy_init_limit.is_some_and(|fallback| quantity_equal(found, fallback))
                })
            }
        },
        Value::Number(expected) => {
            pool_number_comparison(parent, field, actual.as_u64(), expected.as_u64())
                .unwrap_or_else(|| actual == desired)
        }
        _ => actual == desired,
    }
}
