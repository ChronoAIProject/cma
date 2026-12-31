//! Structural identity and spec verification for native warm-pool resources.
use kube::{api::DynamicObject, ResourceExt};

use super::{rejected, Result};
use cma_sandbox_adapter::pool_quantity::{omitted_false_defaults, quantity_equal, quantity_field};

pub(super) fn verify(actual: &DynamicObject, desired: &DynamicObject) -> Result<()> {
    verify_identity(actual, desired)?;
    verify_spec(actual, desired)
}

pub(super) fn verify_identity(actual: &DynamicObject, desired: &DynamicObject) -> Result<()> {
    if actual.name_any() != desired.name_any()
        || actual.namespace() != desired.namespace()
        || actual.types != desired.types
        || actual.metadata.deletion_timestamp.is_some()
        || actual.uid().as_deref().is_none_or(str::is_empty)
        || actual
            .resource_version()
            .as_deref()
            .is_none_or(str::is_empty)
        || actual
            .metadata
            .owner_references
            .as_ref()
            .is_some_and(|owners| !owners.is_empty())
        || desired
            .labels()
            .iter()
            .any(|(k, v)| actual.labels().get(k) != Some(v))
        || desired
            .annotations()
            .iter()
            .any(|(k, v)| actual.annotations().get(k) != Some(v))
    {
        return Err(rejected("native pool resource identity does not match"));
    }
    Ok(())
}

pub(super) fn verify_spec(actual: &DynamicObject, desired: &DynamicObject) -> Result<()> {
    if network_policy_matches(&actual.data["spec"], &desired.data["spec"])
        && contains(&actual.data["spec"], &desired.data["spec"])
    {
        return Ok(());
    }
    if desired
        .types
        .as_ref()
        .is_some_and(|types| matches!(types.kind.as_str(), "SandboxTemplate" | "SandboxWarmPool"))
    {
        return Err(crate::AdapterError::NativePoolConfigurationDrift);
    }
    Err(rejected(
        "native pool resource conflicts with its recorded configuration",
    ))
}

fn network_policy_matches(actual: &serde_json::Value, desired: &serde_json::Value) -> bool {
    match desired.get("networkPolicy") {
        Some(policy) => {
            actual.get("networkPolicy") == Some(policy)
                && actual.get("networkPolicyManagement") == desired.get("networkPolicyManagement")
        }
        None => {
            if !actual
                .get("networkPolicy")
                .is_none_or(serde_json::Value::is_null)
            {
                return false;
            }
            match desired.get("networkPolicyManagement") {
                // Static-NetPol (WPv2) templates require exact raw JSON match and must never drift.
                Some(expected) => actual.get("networkPolicyManagement") == Some(expected),
                // Legacy cold templates omit networkPolicyManagement; K8s SandboxTemplate CRD defaults it to Managed.
                // Reject any non-string or unexpected value (e.g. false, null, "Unmanaged").
                None => match actual.get("networkPolicyManagement") {
                    None => true,
                    Some(serde_json::Value::String(mode)) => mode == "Managed",
                    Some(_) => false,
                },
            }
        }
    }
}

// API defaults may add ordinary fields; all submitted values and array cardinality stay exact.
pub(crate) fn contains(actual: &serde_json::Value, desired: &serde_json::Value) -> bool {
    contains_field(actual, desired, None, false, false, false)
}

fn contains_field(
    actual: &serde_json::Value,
    desired: &serde_json::Value,
    field: Option<&str>,
    in_init_containers: bool,
    in_limits: bool,
    in_readiness_probe: bool,
) -> bool {
    match desired {
        serde_json::Value::Object(fields) => actual.as_object().is_some_and(|a| {
            fields.iter().all(|(k, v)| {
                let next_init = in_init_containers || k == "initContainers";
                let next_limits = (in_limits || k == "limits") && k != "requests";
                let next_probe = in_readiness_probe || k == "readinessProbe";
                a.get(k).map_or_else(
                    || {
                        v.as_array().is_some_and(Vec::is_empty)
                            || v.as_bool() == Some(false) && omitted_false_defaults(k)
                            || (in_readiness_probe
                                && k == "timeoutSeconds"
                                && v.as_u64() == Some(5))
                    },
                    |x| contains_field(x, v, Some(k), next_init, next_limits, next_probe),
                )
            })
        }),
        serde_json::Value::Array(values) => actual.as_array().is_some_and(|a| {
            a.len() == values.len()
                && a.iter().zip(values).all(|(x, v)| {
                    contains_field(
                        x,
                        v,
                        field,
                        in_init_containers,
                        in_limits,
                        in_readiness_probe,
                    )
                })
        }),
        serde_json::Value::String(expected) if quantity_field(field) => {
            actual.as_str().is_some_and(|found| {
                quantity_equal(found, expected)
                    || (in_init_containers
                        && in_limits
                        && ((field == Some("cpu") && quantity_equal(found, "100m"))
                            || (field == Some("memory") && quantity_equal(found, "64Mi"))))
            })
        }
        serde_json::Value::Number(expected)
            if field == Some("periodSeconds") && expected.as_u64() == Some(1) =>
        {
            matches!(actual.as_u64(), Some(1 | 2))
        }
        serde_json::Value::Number(expected)
            if in_readiness_probe
                && field == Some("timeoutSeconds")
                && expected.as_u64() == Some(5) =>
        {
            matches!(actual.as_u64(), Some(1 | 5))
        }
        _ => actual == desired,
    }
}
