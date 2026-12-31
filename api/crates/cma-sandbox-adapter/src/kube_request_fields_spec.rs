verus! {

pub open spec fn api_path_segment(value: &str) -> bool {
    value@ == "api"@ || value@ == "apis"@
}

pub open spec fn no_api_segment_before(segments: Seq<&str>, stop: int) -> bool {
    forall |i: int| 0 <= i < stop ==> !api_path_segment(#[trigger] segments[i])
}

pub open spec fn first_api_segment_rule(segments: Seq<&str>, at: Option<usize>) -> bool {
    match at {
        Some(i) => i < segments.len() && api_path_segment(segments[i as int])
            && no_api_segment_before(segments, i as int),
        None => no_api_segment_before(segments, segments.len() as int),
    }
}

pub open spec fn fields_at_marker<'a>(segments: Seq<&'a str>, marker: Option<usize>) -> Option<KubeResourceFields<'a>> {
    match marker {
        None => None,
        Some(i) => {
            let start = i as int + if segments[i as int]@ == "api"@ { 2int } else { 3int };
            let namespaced = start + 2 < segments.len() && segments[start]@ == "namespaces"@;
            let resource = start + if namespaced { 2int } else { 0int };
            if resource >= segments.len() {
                None
            } else {
                Some((if namespaced { "namespace" } else { "cluster" }, segments[resource],
                    if resource + 2 < segments.len() { Some(segments[resource + 2]) } else { None },
                    resource + 1 < segments.len()))
            }
        },
    }
}

pub open spec fn kube_resource_fields_rule<'a>(segments: Seq<&'a str>, result: Option<KubeResourceFields<'a>>) -> bool {
    forall |marker: Option<usize>| #[trigger] first_api_segment_rule(segments, marker)
        ==> result == fields_at_marker(segments, marker)
}

pub proof fn unique_api_segment(segments: Seq<&str>, left: Option<usize>, right: Option<usize>)
    requires first_api_segment_rule(segments, left), first_api_segment_rule(segments, right),
    ensures left == right,
{
    match (left, right) {
        (Some(left), Some(right)) => {
            if left < right {
                assert(!api_path_segment(segments[left as int]));
            } else if right < left {
                assert(!api_path_segment(segments[right as int]));
            }
        },
        (Some(found), None) | (None, Some(found)) => {
            assert(!api_path_segment(segments[found as int]));
        },
        (None, None) => {},
    }
}

pub open spec fn resource_label_byte(byte: u8) -> bool {
    (b'a' <= byte <= b'z') || (b'0' <= byte <= b'9') || byte == b'.' || byte == b'/' || byte == b'-'
}

pub open spec fn kube_resource_label_valid_rule(bytes: Seq<u8>) -> bool {
    forall |i: int| 0 <= i < bytes.len() ==> resource_label_byte(#[trigger] bytes[i])
}

pub open spec fn kube_watch_pair_rule(pair: &str) -> bool {
    pair@ == "watch=true"@ || pair@ == "watch=1"@
}

pub open spec fn kube_request_verb_rule(method: &str, named: bool, watch: bool, result: &str) -> bool {
    let read = method@ == "GET"@ || method@ == "HEAD"@;
    let removed = method@ == "DELETE"@;
    &&& (result@ == "watch"@) == (read && watch)
    &&& (result@ == "get"@) == (read && !watch && named)
    &&& (result@ == "list"@) == (read && !watch && !named)
    &&& (result@ == "create"@) == (method@ == "POST"@)
    &&& (result@ == "update"@) == (method@ == "PUT"@)
    &&& (result@ == "patch"@) == (method@ == "PATCH"@)
    &&& (result@ == "delete"@) == (removed && named)
    &&& (result@ == "deletecollection"@) == (removed && !named)
    &&& (result@ == "other"@) == (!read && !removed && method@ != "POST"@ && method@ != "PUT"@ && method@ != "PATCH"@)
}

pub open spec fn kube_census_resources() -> Seq<&'static str> {
    seq!["sandboxes", "sandboxclaims", "sandboxwarmpools", "sandboxtemplates",
        "networkpolicies", "pods", "persistentvolumeclaims"]
}

pub open spec fn kube_census_verbs() -> Seq<&'static str> {
    seq!["list", "watch", "get", "delete"]
}

pub open spec fn kube_census_scopes() -> Seq<&'static str> {
    seq!["namespace", "cluster"]
}

pub open spec fn kube_census_series_rule(index: usize, series: Option<(&str, &str, &str)>) -> bool {
    match series {
        Some((resource, verb, scope)) => {
            &&& index < 56
            &&& resource == kube_census_resources()[index as int / 8]
            &&& verb == kube_census_verbs()[(index as int / 2) % 4]
            &&& scope == kube_census_scopes()[index as int % 2]
        },
        None => index >= 56,
    }
}

}
