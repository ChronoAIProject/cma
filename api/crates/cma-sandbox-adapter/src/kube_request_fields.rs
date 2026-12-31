#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("kube_request_fields_spec.rs");

pub type KubeResourceFields<'a> = (&'static str, &'a str, Option<&'a str>, bool);

// Rule — Locate the earliest complete core or grouped API marker among the path segments.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_api_segment_rule(segments@, result)))]
pub fn first_api_segment(segments: &[&str]) -> Option<usize> {
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant segments@.len() == segments.len(), no_api_segment_before(segments@, index as int),
    ))]
    for index in 0..segments.len() {
        if segments[index] == "api" || segments[index] == "apis" {
            return Some(index);
        }
    }
    None
}

// Rule — Resolve the resource, optional subresource and scope from the first complete API marker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures kube_resource_fields_rule(segments@, result)))]
pub fn kube_resource_fields<'a>(segments: &[&'a str]) -> Option<KubeResourceFields<'a>> {
    let marker = first_api_segment(segments);
    let result = match marker {
        None => None,
        Some(marker) => {
            let skip = if segments[marker] == "api" { 2 } else { 3 };
            if segments.len() - marker <= skip {
                None
            } else {
                let start = marker + skip;
                let (scope, resource) =
                    if segments.len() - start >= 3 && segments[start] == "namespaces" {
                        ("namespace", start + 2)
                    } else {
                        ("cluster", start)
                    };
                let subresource = if segments.len() - resource > 2 {
                    Some(segments[resource + 2])
                } else {
                    None
                };
                Some((
                    scope,
                    segments[resource],
                    subresource,
                    segments.len() - resource > 1,
                ))
            }
        }
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(result == fields_at_marker(segments@, marker));
        assert forall |at: Option<usize>| #[trigger] first_api_segment_rule(segments@, at)
            implies result == fields_at_marker(segments@, at) by {
            match (marker, at) {
                (Some(left), Some(right)) => {
                    if left < right {
                        assert(!api_path_segment(segments@[left as int]));
                    } else if right < left {
                        assert(!api_path_segment(segments@[right as int]));
                    }
                },
                (Some(found), None) | (None, Some(found)) => {
                    assert(!api_path_segment(segments@[found as int]));
                },
                (None, None) => {},
            }
            assert(marker == at);
        }
    }
    result
}

// Rule — Only lowercase ASCII alphanumerics, slash, dot and hyphen can appear in resource labels.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == kube_resource_label_valid_rule(bytes@)))]
pub fn kube_resource_label_valid(bytes: &[u8]) -> bool {
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall |i: int| 0 <= i < index ==> resource_label_byte(#[trigger] bytes@[i]),
    ))]
    for index in 0..bytes.len() {
        let byte = bytes[index];
        if !(byte.is_ascii_lowercase()
            || byte.is_ascii_digit()
            || matches!(byte, b'.' | b'/' | b'-'))
        {
            return false;
        }
    }
    true
}

// Rule — Recognize only the two watch spellings present in the raw query.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == kube_watch_pair_rule(pair)))]
pub fn kube_watch_pair(pair: &str) -> bool {
    pair == "watch=true" || pair == "watch=1"
}

// Rule — Use the logical Kubernetes verb, including collection and watch distinctions.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures kube_request_verb_rule(method, named, watch, result)))]
pub fn kube_request_verb(method: &str, named: bool, watch: bool) -> &'static str {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("GET"); reveal_strlit("HEAD"); reveal_strlit("POST");
        reveal_strlit("PUT"); reveal_strlit("PATCH"); reveal_strlit("DELETE");
        reveal_strlit("get"); reveal_strlit("watch"); reveal_strlit("list");
        reveal_strlit("create"); reveal_strlit("update"); reveal_strlit("patch");
        reveal_strlit("delete"); reveal_strlit("deletecollection"); reveal_strlit("other");
    }
    if method == "GET" || method == "HEAD" {
        if watch {
            "watch"
        } else if named {
            "get"
        } else {
            "list"
        }
    } else if method == "POST" {
        "create"
    } else if method == "PUT" {
        "update"
    } else if method == "PATCH" {
        "patch"
    } else if method == "DELETE" {
        if named {
            "delete"
        } else {
            "deletecollection"
        }
    } else {
        "other"
    }
}

/// Number of resource, verb and scope combinations registered at startup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const KUBE_CENSUS_SERIES: usize = 56;

#[cfg_attr(verus_keep_ghost, verus_verify)]
const CENSUS_RESOURCES: [&str; 7] = [
    "sandboxes",
    "sandboxclaims",
    "sandboxwarmpools",
    "sandboxtemplates",
    "networkpolicies",
    "pods",
    "persistentvolumeclaims",
];
#[cfg_attr(verus_keep_ghost, verus_verify)]
const CENSUS_VERBS: [&str; 4] = ["list", "watch", "get", "delete"];
#[cfg_attr(verus_keep_ghost, verus_verify)]
const CENSUS_SCOPES: [&str; 2] = ["namespace", "cluster"];

// Rule — Enumerate each monitored resource first, then its verbs and namespace and cluster scopes.
#[cfg_attr(verus_keep_ghost, verus_spec(series => ensures kube_census_series_rule(index, series)))]
pub fn kube_census_series(index: usize) -> Option<(&'static str, &'static str, &'static str)> {
    if index >= KUBE_CENSUS_SERIES {
        return None;
    }
    let resource = index / 8;
    let verb = (index / 2) % 4;
    let scope = index % 2;
    let series = (CENSUS_RESOURCES[resource], CENSUS_VERBS[verb], CENSUS_SCOPES[scope]);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(CENSUS_RESOURCES@ =~= kube_census_resources());
        assert(CENSUS_VERBS@ =~= kube_census_verbs());
        assert(CENSUS_SCOPES@ =~= kube_census_scopes());
    }
    Some(series)
}
