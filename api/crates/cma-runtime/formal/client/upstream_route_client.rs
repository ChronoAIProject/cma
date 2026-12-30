use cma_runtime::upstream_route::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_platform_path(path: &str, query: Option<&str>) {
    let observed = platform_path(path, query);
    assert(observed matches PlatformPath::Selected { query: carried, .. } ==> carried == query); // checks platform_path_rule as platform-route-path with upstream_route_client::check_platform_path in platform_route_path_contract
}

pub fn check_platform_service(selector: &[u8], slug: &str, service: &str) {
    let rows = [
        PlatformService { slug, service_id: service, catalog: None },
        PlatformService { slug, service_id: service, catalog: None },
    ];
    let selected = select_platform_service(selector, true, ("github-catalog", "github-service"), &rows);
    let github = select_platform_service(b"api-github", true, ("github-catalog", "github-service"), &[]);
    assert(github matches Some(row) && row.identity == "github-catalog" && row.service_id == "github-service" && row.path_prefix@ == b"/api/v1/proxy/"@); // checks platform_selection_rule as platform-route-selection with upstream_route_client::check_platform_service in platform_route_selection_contract
    assert(selected is None || (selected matches Some(row) && row.path_prefix@ == b"/api/v1/proxy/"@));
}

pub fn check_platform_endpoint(selected: &PlatformSelection<'_>, base: &[u8], suffix: &[u8], query: &[u8]) {
    let (_, with_query) = platform_endpoint(base, selected, suffix, Some(query));
    let (canonical, no_query) = platform_endpoint(base, selected, suffix, None);
    assert(with_query@ == seq![b'/'] + suffix@ + seq![b'?'] + query@); // checks platform_endpoint_rule as platform-route-endpoint with upstream_route_client::check_platform_endpoint in platform_endpoint_contract
    assert(canonical@ == base@ + selected.path_prefix@ + selected.identity.spec_bytes());
    assert(no_query@ == seq![b'/'] + suffix@);
}

pub fn check_managed_query_pair(service: &str) {
    let absent: [&[u8]; 1] = [b"q"];
    let present: [&[u8]; 2] = [b"q", b"_nyxid_via"];
    let accepted = managed_query_pair(&absent, service);
    let rejected = managed_query_pair(&present, service);
    assert(accepted == Some(("_nyxid_via", service)) && rejected is None); // checks managed_query_pair_rule as managed-query-pair with upstream_route_client::check_managed_query_pair in managed_query_pair_contract
}

}
