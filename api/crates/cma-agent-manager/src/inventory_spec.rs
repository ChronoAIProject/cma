verus! {

pub open spec fn inventory_route_rule(method: &str, path: &str, route: Option<&str>) -> bool {
    let read = method@ == "GET"@ || method@ == "HEAD"@;
    let list = path@ == "/api/v1/agents"@ || path@ == "/api/v1/agents/provenance"@
        || path@ == "/api/v1/sandboxes"@;
    match route {
        Some(label) => read && list && label@ == path@,
        None => !read || !list,
    }
}

}
