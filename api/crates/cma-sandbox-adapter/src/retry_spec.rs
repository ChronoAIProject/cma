use vstd::string::StringSliceAdditionalSpecFns;
use super::scheduling::scheduler_edge_rule;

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

pub open spec fn no_namespace_separator(path: Seq<u8>, start: int, end: int) -> bool {
    forall |i: int| start <= i < end ==> #[trigger] path[i] != b'/'
}

pub open spec fn resource_segment_prefix(
    path: Seq<u8>, start: int, resource: Seq<u8>, count: int,
) -> bool {
    forall |i: int| 0 <= i < count ==> path[start + i] == #[trigger] resource[i]
}

pub open spec fn resource_segment_rule(path: Seq<u8>, start: int, resource: Seq<u8>) -> bool {
    let end = start + resource.len();
    &&& 0 <= start <= end <= path.len()
    &&& (end == path.len() || path[end] == b'/')
    &&& resource_segment_prefix(path, start, resource, resource.len() as int)
}

// The first slash after the namespaced API prefix separates the raw namespace
// and resource. The historical matcher also accepts an empty namespace segment.
pub open spec fn native_pool_write_uri_rule(method: &str, path: &str) -> bool {
    let prefix = b"/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/"@;
    let bytes = path.spec_bytes();
    &&& native_pool_write_rule(method, Some(NATIVE_POOL_API_VERSION), Some("sandboxclaims"))
    &&& scheduler_edge_rule(bytes, prefix, Edge::Start)
    &&& exists |separator: int| {
        &&& prefix.len() <= separator < bytes.len()
        &&& #[trigger] bytes[separator] == b'/'
        &&& no_namespace_separator(bytes, prefix.len() as int, separator)
        &&& (resource_segment_rule(bytes, separator + 1, b"sandboxclaims"@)
            || resource_segment_rule(bytes, separator + 1, b"sandboxwarmpools"@)
            || resource_segment_rule(bytes, separator + 1, b"sandboxtemplates"@))
    }
}

// Single dispatch is the union of the two independent write authorities.
pub open spec fn single_dispatch_rule(marked_create: bool, pool_write: bool, required: bool) -> bool {
    match required {
        true => marked_create || pool_write,
        false => !marked_create && !pool_write,
    }
}

}
