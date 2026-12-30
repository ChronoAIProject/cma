//! Authorization and reconstruction of credential-scoped platform routes.

use crate::admission::github_route_matches;
use crate::enforcement::{bytes_at, exact_bytes, platform_service_matches};
use crate::proxy_path::{has_percent, unsafe_path};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("upstream_route_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PlatformPath<'a> {
    Ordinary,
    Unproved,
    Selected {
        named: bool,
        selector: &'a [u8],
        suffix: &'a [u8],
        query: Option<&'a str>,
    },
}

/// Parse the proxy spelling after applying the same path rejection as the
/// ordinary upstream. Ordinary includes unsafe paths, which the join refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures platform_path_rule(path, query, result)))]
pub fn platform_path<'a>(path: &'a str, query: Option<&'a str>) -> PlatformPath<'a> {
    if unsafe_path(path) {
        return PlatformPath::Ordinary;
    }
    let bytes = path.as_bytes();
    let length = bytes.len();
    let mut leading = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant length == bytes@.len(),
            leading <= length,
            forall |i: int| 0 <= i < leading ==> #[trigger] bytes@[i] == b'/',
        decreases length - leading,
    ))]
    while leading < length && bytes[leading] == b'/' {
        leading += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! { assert(leading_slashes_rule(bytes@, leading as int)); }
    let start = if bytes_at(bytes, b"api/v1/proxy/", leading) {
        #[cfg(verus_keep_ghost)]
        proof! { assert(matches_at(bytes@, b"api/v1/proxy/"@, leading as int)); }
        leading + 13
    } else if bytes_at(bytes, b"proxy/", leading) {
        leading + 6
    } else {
        return if has_percent(bytes) {
            PlatformPath::Unproved
        } else {
            PlatformPath::Ordinary
        };
    };
    let named = bytes_at(bytes, b"s/", start);
    let start = if named { start + 2 } else { start };
    let mut end = start;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant length == bytes@.len(),
            start <= end <= length,
            forall |i: int| start <= i < end ==> #[trigger] bytes@[i] != b'/',
        decreases length - end,
    ))]
    while end < length && bytes[end] != b'/' {
        end += 1;
    }
    #[cfg(verus_keep_ghost)]
    proof! { assert(selector_end_rule(bytes@, start as int, end as int)); }
    let suffix = if end < length { end + 1 } else { end };
    PlatformPath::Selected {
        named,
        selector: &bytes[start..end],
        suffix: &bytes[suffix..length],
        query,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PlatformService<'a> {
    pub slug: &'a str,
    pub service_id: &'a str,
    pub catalog: Option<&'a str>,
}

/// Borrow the exact canonical path parts and credential selector from the
/// selected service.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PlatformSelection<'a> {
    pub path_prefix: &'static [u8],
    pub identity: &'a str,
    pub service_id: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures platform_selection_rule(selector, named, github, services, result),
))]
pub fn select_platform_service<'a>(
    selector: &[u8],
    named: bool,
    github: (&'a str, &'a str),
    services: &[PlatformService<'a>],
) -> Option<PlatformSelection<'a>> {
    if github_route_matches(selector, named, github.0.as_bytes(), github.1.as_bytes()) {
        return Some(PlatformSelection {
            path_prefix: b"/api/v1/proxy/",
            identity: github.0,
            service_id: github.1,
        });
    }
    let mut candidate: Option<usize> = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= services@.len(),
            candidate matches Some(position) ==> position < index,
            !github_route_rule(selector@, named, github.0.spec_bytes(), github.1.spec_bytes(), true),
            forall |i: int| 0 <= i < index ==> (
                matches_platform_row(selector@, named, #[trigger] services@[i])
                    <==> candidate == Some(i as usize)),
        decreases services@.len() - index,
    ))]
    while index < services.len() {
        let row = services[index];
        if platform_service_matches(
            selector,
            named,
            row.slug.as_bytes(),
            row.service_id.as_bytes(),
            row.catalog.map(str::as_bytes),
        ) {
            if let Some(_previous) = candidate {
                #[cfg(verus_keep_ghost)]
                proof! {
                    assert(matches_platform_row(selector@, named, services@[_previous as int]));
                    assert(matches_platform_row(selector@, named, services@[index as int]));
                    assert forall |i: int| !#[trigger] unique_platform_row(selector@, named, services@, i) by {
                        if unique_platform_row(selector@, named, services@, i) {
                            let other = if i == _previous { index as int } else { _previous as int };
                            assert(!matches_platform_row(selector@, named, services@[other]));
                            assert(matches_platform_row(selector@, named, services@[other]));
                        }
                    }
                }
                return None;
            }
            candidate = Some(index);
        }
        index += 1;
    }
    let position = candidate?;
    #[cfg(verus_keep_ghost)]
    proof! { assert(unique_platform_row(selector@, named, services@, position as int)); }
    let row = services[position];
    let (path_prefix, identity): (&[u8], &str) = match row.catalog {
        Some(catalog) => (b"/api/v1/proxy/", catalog),
        None => (b"/api/v1/proxy/s/", row.slug),
    };
    Some(PlatformSelection {
        path_prefix,
        identity,
        service_id: row.service_id,
    })
}

/// Materialize the canonical prefix and the exact request suffix and query bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures platform_endpoint_rule(base, selected, suffix, query, &result),
))]
pub fn platform_endpoint(
    base: &[u8],
    selected: &PlatformSelection<'_>,
    suffix: &[u8],
    query: Option<&[u8]>,
) -> (Vec<u8>, Vec<u8>) {
    let mut canonical = Vec::new();
    canonical.extend_from_slice(base);
    #[cfg(verus_keep_ghost)]
    proof! { assert(canonical@ =~= base@); }
    canonical.extend_from_slice(selected.path_prefix);
    #[cfg(verus_keep_ghost)]
    proof! { assert(canonical@ =~= base@ + selected.path_prefix@); }
    canonical.extend_from_slice(selected.identity.as_bytes());
    #[cfg(verus_keep_ghost)]
    proof! { assert(canonical@ =~= base@ + selected.path_prefix@ + selected.identity.spec_bytes()); }
    let mut endpoint = Vec::new();
    endpoint.push(b'/');
    endpoint.extend_from_slice(suffix);
    #[cfg(verus_keep_ghost)]
    proof! { assert(endpoint@ =~= seq![b'/'] + suffix@); }
    match query {
        Some(query_bytes) => {
            endpoint.push(b'?');
            endpoint.extend_from_slice(query_bytes);
            #[cfg(verus_keep_ghost)]
            proof! { assert(endpoint@ =~= seq![b'/'] + suffix@ + seq![b'?'] + query_bytes@); }
        }
        None => {}
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(endpoint@ == (seq![b'/'] + suffix@) + (match query {
            Some(bytes) => seq![b'?'] + bytes@,
            None => Seq::empty(),
        }));
    }
    (canonical, endpoint)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures managed_query_pair_rule(keys, service_id, result)))]
pub fn managed_query_pair<'a>(
    keys: &[&[u8]],
    service_id: &'a str,
) -> Option<(&'static str, &'a str)> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= keys@.len(),
            forall |i: int| 0 <= i < index ==> !same_bytes(#[trigger] keys@[i]@, b"_nyxid_via"@),
        decreases keys@.len() - index,
    ))]
    while index < keys.len() {
        if exact_bytes(keys[index], b"_nyxid_via") {
            return None;
        }
        index += 1;
    }
    Some(("_nyxid_via", service_id))
}
