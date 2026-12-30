verus! {

pub open spec fn native_pool_write_rule(
    method: &str,
    api_version: Option<&str>,
    resource: Option<&str>,
) -> bool {
    match (api_version, resource) {
        (Some(version), Some(name)) => {
            &&& version@ == NATIVE_POOL_API_VERSION@
            &&& (name@ == "sandboxclaims"@ || name@ == "sandboxwarmpools"@
                || name@ == "sandboxtemplates"@)
            &&& (method@ == "POST"@ || method@ == "PUT"@ || method@ == "PATCH"@
                || method@ == "DELETE"@)
        },
        _ => false,
    }
}

}
