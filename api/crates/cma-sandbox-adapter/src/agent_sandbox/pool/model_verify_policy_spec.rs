verus! {

pub open spec fn pool_resource_identity_rule(
    observed: ObservedPoolIdentity, desired: DesiredPoolIdentity, result: bool,
) -> bool {
    result <==> {
        &&& observed.name@ == desired.name@
        &&& optional_pool_text_rule(observed.namespace, desired.namespace, true)
        &&& optional_pool_text_rule(observed.group_version, desired.group_version, true)
        &&& optional_pool_text_rule(observed.kind, desired.kind, true)
        &&& observed.uid.is_some() && observed.uid.unwrap()@.len() > 0
        &&& observed.resource_version.is_some() && observed.resource_version.unwrap()@.len() > 0
        &&& !observed.deleting
        &&& observed.owner_count == 0
    }
}

pub open spec fn optional_pool_text_rule(observed: Option<&str>, desired: Option<&str>, result: bool) -> bool {
    result <==> match (observed, desired) {
        (None, None) => true,
        (Some(observed), Some(desired)) => observed@ == desired@,
        _ => false,
    }
}

pub open spec fn pool_metadata_value_rule(observed: Option<&str>, desired: &str, result: bool) -> bool {
    optional_pool_text_rule(observed, Some(desired), result)
}

pub open spec fn network_policy_comparison_rule<P, M>(
    desired_policy: Option<&P>, observed_policy: MissingNetworkPolicy,
    desired_management: Option<&M>, observed_management: DefaultNetworkManagement,
    result: NetworkPolicyComparison,
) -> bool {
    let default_policy = observed_policy is Absent || observed_policy is Null;
    let default_management = match observed_management {
        DefaultNetworkManagement::Absent => true,
        DefaultNetworkManagement::Name(mode) => mode@ == "Managed"@,
        DefaultNetworkManagement::Other => false,
    };
    &&& ((result is ExactPolicyAndManagement) <==> desired_policy.is_some())
    &&& ((result is ExactManagement) <==> desired_policy.is_none() && default_policy
        && desired_management.is_some())
    &&& ((result is AcceptDefaults) <==> desired_policy.is_none() && default_policy
        && desired_management.is_none() && default_management)
    &&& ((result is Refuse) <==> desired_policy.is_none()
        && (!default_policy || desired_management.is_none() && !default_management))
}

pub open spec fn child_spec_path_rule(parent: SpecPath, name: &str, result: SpecPath) -> bool {
    &&& (result.init <==> parent.init || name@ == "initContainers"@)
    &&& (result.limits <==> name@ == "limits"@ || parent.limits && name@ != "requests"@)
    &&& (result.readiness <==> parent.readiness || name@ == "readinessProbe"@)
}

pub open spec fn omitted_spec_field_rule(
    parent: SpecPath, name: &str, empty_array: bool, boolean: Option<bool>, unsigned: Option<u64>,
    result: bool,
) -> bool {
    result <==> (empty_array || boolean == Some(false) && super::quantity::omitted_false_rule(name, true)
        || parent.readiness && name@ == "timeoutSeconds"@ && unsigned == Some(5u64))
}

pub open spec fn pool_array_length_rule(observed: usize, desired: usize, result: bool) -> bool {
    result <==> observed == desired
}

pub open spec fn pool_number_comparison_rule(
    parent: SpecPath, field: Option<&str>, observed: Option<u64>, desired: Option<u64>,
    result: Option<bool>,
) -> bool {
    let period = optional_pool_text_rule(field, Some("periodSeconds"), true) && desired == Some(1u64);
    let timeout = parent.readiness && optional_pool_text_rule(field, Some("timeoutSeconds"), true) && desired == Some(5u64);
    &&& (period ==> result == Some(observed == Some(1u64) || observed == Some(2u64)))
    &&& (timeout ==> result == Some(observed == Some(1u64) || observed == Some(5u64)))
    &&& (!period && !timeout ==> result is None)
}

pub open spec fn pool_spec_quantity_rule(path: SpecPath, field: Option<&str>, result: QuantityComparison) -> bool {
    let quantity = super::quantity::quantity_field_rule(field, true);
    let init = path.init && path.limits;
    match result {
        QuantityComparison::ExactValue => !quantity,
        QuantityComparison::Canonical { legacy_init_limit } => {
            &&& quantity
            &&& (optional_pool_text_rule(legacy_init_limit, Some("100m"), true) <==> init && optional_pool_text_rule(field, Some("cpu"), true))
            &&& (optional_pool_text_rule(legacy_init_limit, Some("64Mi"), true) <==> init && optional_pool_text_rule(field, Some("memory"), true))
            &&& (legacy_init_limit is None <==> !init || (!optional_pool_text_rule(field, Some("cpu"), true) && !optional_pool_text_rule(field, Some("memory"), true)))
        }
    }
}

pub open spec fn pool_spec_verdict_rule(kind: Option<&str>, matches_spec: bool, result: PoolSpecVerdict) -> bool {
    let drift_kind = optional_pool_text_rule(kind, Some("SandboxTemplate"), true) || optional_pool_text_rule(kind, Some("SandboxWarmPool"), true);
    &&& ((result is Matches) <==> matches_spec)
    &&& ((result is ConfigurationDrift) <==> !matches_spec && drift_kind)
    &&& ((result is Conflict) <==> !matches_spec && !drift_kind)
}

}
