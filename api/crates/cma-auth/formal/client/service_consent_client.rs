use cma_auth::service_consent_rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_client_consent() {
    proof {
        reveal_strlit("configured");
        reveal_strlit("foreign");
    }
    let unique = ["foreign", "configured", "foreign"];
    let duplicate = ["configured", "foreign", "configured"];
    let found = select_client_consent(&unique, "configured");
    let repeated = select_client_consent(&duplicate, "configured");
    assert(found == ClientConsent::Selected(1) && repeated == ClientConsent::Ambiguous { first: 0, second: 2 }); // checks client_consent_rule with check_client_consent in service_consent::consent_selection_uses_the_actual_client_ids
}

pub fn check_consent_expiry() {
    let at = consent_is_live(ConsentExpiry::Parsed(10), 10);
    let before = consent_is_live(ConsentExpiry::Parsed(10), 9);
    let malformed = consent_is_live(ConsentExpiry::Malformed, 9);
    assert(at == Some(false) && before == Some(true) && malformed is None); // checks consent_expiry_rule with check_consent_expiry in service_consent::consent_expiry_is_strict_and_preserves_parse_errors
}

pub fn check_consent_list(values: &[&str], token: &str) {
    let found = consent_list_contains(values, token);
    assert(values@.len() == 0 ==> !found); // checks consent_list_membership with check_consent_list in service_consent::live_consent_reports_an_exact_service_difference
}

pub fn check_service_difference(scope: &LiveConsentScope, ids: &[&str]) {
    let difference = missing_service_mask(Some(scope), ids);
    assert(scope.legacy_unrestricted ==> difference is None); // checks consent_service_mask_rule with check_service_difference in service_consent::live_consent_reports_an_exact_service_difference
    assert(difference is Some ==> difference->Some_0@.len() == ids@.len());
}

pub fn check_consent_http() {
    let forbidden = consent_http_plan(403);
    let last_success = consent_http_plan(299);
    let redirect = consent_http_plan(300);
    assert(forbidden is InspectForbidden && last_success is Listing && redirect is Unavailable); // checks consent_http_rule with check_consent_http in service_consent::consent_fallback_checks_http_and_the_full_nyxid_denial
}

pub fn check_consent_denial() {
    let error = Some("forbidden");
    let reason = Some("credential_type_unsupported");
    let credential = Some("oauth_client");
    let matched = consent_is_unsupported_client(error, Some(1002), reason, credential);
    let wrong_code = consent_is_unsupported_client(error, Some(1003), reason, credential);
    assert(matched && !wrong_code); // checks consent_unsupported_client_rule with check_consent_denial in service_consent::consent_fallback_checks_http_and_the_full_nyxid_denial
}

pub fn check_consent_json_status() {
    let live = consent_json_status(299);
    let refused = consent_json_status(403);
    assert(live && !refused); // checks consent_json_status_rule with check_consent_json_status in service_consent::consent_provider_response_obeys_status_and_size_boundaries
}

pub fn check_consent_body_budget() {
    let fits = consent_body_can_append(1_048_575, 1);
    let over = consent_body_can_append(1_048_576, 1);
    assert(fits && !over); // checks consent_body_budget_rule with check_consent_body_budget in service_consent::consent_provider_response_obeys_status_and_size_boundaries
}

pub fn check_retirement_fields() {
    let raw = retirement_fields(Some("grant"), Some("timestamp"), false);
    let legacy = retirement_fields(Some("grant"), Some("timestamp"), true);
    let incomplete = retirement_fields(Some("grant"), None, false);
    assert(raw == Some(("grant", "timestamp")) && legacy is None && incomplete is None); // checks retirement_fields_rule with check_retirement_fields in service_consent::retirement_identity_and_timestamp_require_usable_input
}

pub fn check_retirement_millis() {
    let before = retirement_millis(Some(-1));
    let at = retirement_millis(Some(0));
    let after = retirement_millis(Some(1));
    assert(before is None && at is None && after == Some(1)); // checks retirement_millis_rule with check_retirement_millis in service_consent::retirement_identity_and_timestamp_require_usable_input
}

pub fn check_confirmed_payload(header: &str, payload: &str, signature: &str)
    requires
        header.spec_bytes().len() > 0,
        signature.spec_bytes().len() > 0,
        payload.spec_bytes().len() <= 65_536,
{
    let selected = confirmed_grant_payload(Some(header), Some(payload), Some(signature), None);
    let extra = confirmed_grant_payload(Some(header), Some(payload), Some(signature), Some(""));
    assert(extra is None); // checks confirmed_grant_payload_rule with check_confirmed_payload in service_consent::confirmed_grant_limits_and_coverage_use_the_observed_evidence
    assert(selected == Some(payload));
}

pub fn check_bounded_confirmed_grant(ids: &[u128], resources: &[&str])
    requires
        ids@.len() == 1025,
        resources@.len() <= 1024,
{
    let grant = bounded_confirmed_grant(Some(ids), Some(resources));
    assert(grant is None); // checks bounded_grant_rule with check_bounded_confirmed_grant in service_consent::confirmed_grant_limits_and_coverage_use_the_observed_evidence
}

pub fn check_confirmed_service() {
    let ids = [7u128];
    let resources = ["uri"];
    let covered = confirmed_grant_covers_service(Some(7), "uri", &ids, &resources);
    let wrong_id = confirmed_grant_covers_service(Some(8), "uri", &ids, &resources);
    assert(covered && !wrong_id); // checks confirmed_service_rule with check_confirmed_service in service_consent::confirmed_grant_limits_and_coverage_use_the_observed_evidence
}

pub fn check_requested_consent() {
    let stored = ConsentRead::Available(Some(7u64));
    let unavailable = ConsentRead::UnsupportedCredential;
    let usable = consent_for_services(&stored);
    let fallback = consent_for_services::<u64>(&unavailable);
    assert(usable is Some && *usable->Some_0 == 7 && fallback is None); // checks consent_for_services_rule with check_requested_consent in service_consent::requested_and_incremental_consent_preserve_the_provider_variant
}

pub fn check_incremental_consent() {
    let live = incremental_consent_scope(&ConsentRead::Available(Some(("openid email", true))));
    let expired = incremental_consent_scope(&ConsentRead::Available(Some(("openid email", false))));
    let unsupported = incremental_consent_scope(&ConsentRead::UnsupportedCredential);
    assert(live == Some("openid email") && expired is None && unsupported == Some("proxy")); // checks incremental_consent_scope_rule with check_incremental_consent in service_consent::requested_and_incremental_consent_preserve_the_provider_variant
}

pub fn check_consent_fields(scope: &str)
    requires scope@.len() > 0, !scope@[0].is_whitespace(),
{
    proof {
        assert(exists |i: int| 0 <= i < scope@.len() && !(#[trigger] scope@[i]).is_whitespace() && i == 0);
    }
    let valid = consent_fields_are_valid(&[Some(7)], scope);
    let invalid = consent_fields_are_valid(&[Some(7), None], scope);
    assert(!invalid); // checks consent_fields_rule with check_consent_fields in service_consent::consent_fields_require_all_service_ids_and_nonblank_scope
    assert(valid);
}

pub fn check_provider_url() {
    proof {
        reveal_strlit("https://example.com");
        reveal_strlit("null");
    }
    let good = ProviderUrl { origin: "https://example.com", username: "", password: None, query: None, fragment: None };
    proof {
        reveal_strlit("");
        assert(good.username@.len() == 0);
        assert(good.origin@ != "null"@);
    }
    let with_query = ProviderUrl { origin: "https://example.com", username: "", password: None, query: Some(""), fragment: None };
    let exact = provider_url_is_pinned(&good, "https://example.com");
    let has_query = provider_url_is_pinned(&with_query, "https://example.com");
    assert(!has_query); // checks provider_url_rule with check_provider_url in service_consent::endpoint_and_redirect_rules_bind_exact_origin_and_url_fields
    assert(exact);
}

pub fn check_provider_issuer() {
    proof {
        reveal_strlit("issuer");
        reveal_strlit("alias");
    }
    let exact = provider_issuer_matches(Some("issuer"), "issuer");
    let wrong = provider_issuer_matches(Some("alias"), "issuer");
    assert(exact && !wrong); // checks provider_issuer_rule with check_provider_issuer in service_consent::endpoint_and_redirect_rules_bind_exact_origin_and_url_fields
}

pub fn check_consent_redirect() {
    proof {
        reveal_strlit("null");
        reveal_strlit("https://example.com");
        reveal_strlit("/auth/service-authorization/callback");
        reveal_strlit("/auth/service-authorization/callback/extra");
        reveal_strlit("");
    }
    let url = ProviderUrl { origin: "https://example.com", username: "", password: None, query: None, fragment: None };
    let origins = ["https://example.com"];
    proof {
        assert(url.username@.len() == 0);
        assert(url.origin@ != "null"@);
        assert(exists |i: int| 0 <= i < origins@.len() && (#[trigger] origins@[i])@ == url.origin@ && i == 0);
    }
    let allowed = consent_redirect_is_allowed("https", "/auth/service-authorization/callback", &url, &origins);
    let wrong_path = consent_redirect_is_allowed("https", "/auth/service-authorization/callback/extra", &url, &origins);
    assert(!wrong_path); // checks consent_redirect_rule with check_consent_redirect in service_consent::endpoint_and_redirect_rules_bind_exact_origin_and_url_fields
    assert(allowed);
}

pub fn check_introspection_identity() {
    proof {
        reveal_strlit("client");
        reveal_strlit("other");
    }
    let exact = introspection_identity_matches(true, Some("subject"), "subject", None, "client", Some("access"), Some("issuer"), "issuer");
    let foreign = introspection_identity_matches(true, Some("subject"), "subject", Some("other"), "client", Some("access"), Some("issuer"), "issuer");
    assert(exact && !foreign); // checks introspection_identity_rule with check_introspection_identity in service_consent::introspection_requires_exact_identity_and_a_future_expiry
}

pub fn check_introspection_expiry() {
    let equal = introspection_is_current(Some(7), Some(7));
    let future = introspection_is_current(Some(8), Some(7));
    let no_clock = introspection_is_current(Some(8), None);
    assert(!equal && future && !no_clock); // checks introspection_expiry_rule with check_introspection_expiry in service_consent::introspection_requires_exact_identity_and_a_future_expiry
}

pub fn check_provider_service() {
    proof {
        reveal_strlit("one");
        reveal_strlit("two");
        reveal_strlit("drive");
        reveal_strlit("mail");
    }
    let one = [ProviderServiceKey { id: "one", slug: "drive" }];
    let same_request = [ProviderServiceKey { id: "drive", slug: "mail" }, ProviderServiceKey { id: "two", slug: "drive" }];
    let selected = select_provider_service(&one, "drive");
    let duplicate = select_provider_service(&same_request, "drive");
    assert(selected == Some(0) && duplicate is None); // checks provider_service_selection_rule with check_provider_service in service_consent::provider_service_route_preserves_unique_selection_and_exact_proxy_uri
}

pub fn check_provider_route(
    active: bool, org: Option<bool>, id: Option<u128>, url: &ProviderUrl, origin: &str,
    slug: &str, resource: &str,
)
    requires org == Some(false),
{
    let route = provider_service_is_routable(active, org, id, url, origin, slug, resource);
    assert(!route); // checks provider_service_route_rule with check_provider_route in service_consent::provider_service_route_preserves_unique_selection_and_exact_proxy_uri
}

pub fn check_proxy_resource(resource: &[u8], origin: &[u8], slug: &[u8])
    requires resource@.len() == origin@.len() + slug@.len() + 17,
{
    let exact = exact_proxy_resource(resource, origin, slug);
    assert(!exact); // checks proxy_resource_rule with check_proxy_resource in service_consent::provider_service_route_preserves_unique_selection_and_exact_proxy_uri
}

}
