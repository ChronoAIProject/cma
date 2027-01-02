use cma_runtime_wire::runtime::{credential_route_rule, credential_route_valid, one_route_answer, other_services_valid, valid_proxy_selector, PlatformServiceRoute};

verus! {

spec fn expected_selector(bytes: Seq<u8>) -> bool {
    0 < bytes.len() < 129
        && !exists |i: int| 0 <= i < bytes.len() && {
            let byte = #[trigger] bytes[i];
            !(48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122
                || byte == 45 || byte == 95)
        }
}

pub fn check_proxy_selector(id: &str) {
    let actual = valid_proxy_selector(id);
    assert(actual == expected_selector(id.spec_bytes())); // checks proxy_selector_rule with check_proxy_selector in scopes::credential_routes_enforce_literals_and_bounds
}

spec fn refused_alternative(service: &str, catalog: &str, route: &PlatformServiceRoute) -> bool {
    use vstd::utf8::encode_utf8;
    route.service_id@ == service@
        || route.slug@ == "api-github"@
        || !expected_selector(encode_utf8(route.service_id@))
        || !expected_selector(encode_utf8(route.slug@))
        || route.catalog_id.is_some() && {
            let id = route.catalog_id.unwrap();
            id@ == catalog@ || !expected_selector(encode_utf8(id@))
        }
}

pub fn check_alternative_routes(service: &str, catalog: &str, alternatives: &[PlatformServiceRoute]) {
    let actual = other_services_valid(service, catalog, alternatives);
    let ghost has_refusal = exists |i: int| 0 <= i < alternatives@.len()
        && refused_alternative(service, catalog, #[trigger] &alternatives@[i]);
    assert(actual == (alternatives@.len() < 33 && !has_refusal)); // checks alternative_service_routes_rule with check_alternative_routes in scopes::credential_routes_enforce_literals_and_bounds
}

pub fn check_credential_route(
    service: &str, catalog: &str, scope: Option<&bool>, alternatives: &[PlatformServiceRoute],
) {
    let check = |observed: &bool, id: &str| -> (ok: bool)
        ensures ok == (*observed && id@ == service@)
    { *observed && id == service };
    let actual = credential_route_valid(service, catalog, scope, alternatives, check);
    let ghost selectors = expected_selector(service.spec_bytes()) && expected_selector(catalog.spec_bytes());
    let ghost attachment = scope is None || *(scope->0);
    let ghost refused = exists |i: int| 0 <= i < alternatives@.len()
        && refused_alternative(service, catalog, #[trigger] &alternatives@[i]);
    assert(actual == (selectors && attachment && alternatives@.len() < 33 && !refused)); // checks credential_route_rule with check_credential_route in scopes::credential_route_wire_bytes_are_stable
}

proof fn credential_route_valid_has_one_answer<'a, T, F: FnOnce(&'a T, &'a str) -> bool>(
    service: &'a str, catalog: &str, scope: Option<&'a T>, alternatives: &[PlatformServiceRoute],
    check: F, one: bool, other: bool,
)
    requires
        one_route_answer(service, catalog, scope, check),
        credential_route_rule(service, catalog, scope, alternatives@, check, one),
        credential_route_rule(service, catalog, scope, alternatives@, check, other),
    ensures one == other,
{
}

}
