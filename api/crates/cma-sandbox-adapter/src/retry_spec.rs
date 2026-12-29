verus! {

// Only these exact Kubernetes write verbs and native pool endpoints require
// single dispatch. Missing route evidence is outside the endpoint set.
pub open spec fn native_pool_write_rule(
    method: &str,
    api_version: Option<&str>,
    resource: Option<&str>,
) -> bool {
    let pool_routes = set!["sandboxclaims"@, "sandboxwarmpools"@, "sandboxtemplates"@];
    let write_verbs = set!["POST"@, "PUT"@, "PATCH"@, "DELETE"@];
    let exact_route = match (api_version, resource) {
        (Some(version), Some(name)) =>
            version@ == "extensions.agents.x-k8s.io/v1beta1"@ && pool_routes.contains(name@),
        _ => false,
    };
    exact_route && write_verbs.contains(method@)
}

// Single dispatch is the union of the two independent write authorities.
pub open spec fn single_dispatch_rule(marked_create: bool, pool_write: bool, required: bool) -> bool {
    match required {
        true => marked_create || pool_write,
        false => !marked_create && !pool_write,
    }
}

}
