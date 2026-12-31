use cma_auth::service_evidence_rules::*;
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

pub fn check_management_root(scheme: &str, path: &str, username: &str)
    requires scheme@ == "https"@, path@ == "/"@, username@.len() == 0,
{
    let accepted = management_root_is_allowed(scheme, path, username, None, None, None);
    let with_query = management_root_is_allowed(scheme, path, username, None, Some(""), None);
    assert(accepted && !with_query); // checks management_root_rule with check_management_root in service_evidence::management_requires_the_bare_https_root
}

pub fn check_service_count() {
    let at_limit = service_evidence_is_bounded(100);
    let over_limit = service_evidence_is_bounded(101);
    assert(at_limit && !over_limit); // checks service_evidence_limit with check_service_count in service_evidence::provider_evidence_preserves_the_exact_size_limits
}

pub fn check_evidence_issuer() {
    proof {
        reveal_strlit("issuer");
        reveal_strlit("other");
    }
    let same = evidence_issuer_matches("issuer", "issuer");
    let different = evidence_issuer_matches("issuer", "other");
    assert(same && !different); // checks evidence_issuer_rule with check_evidence_issuer in service_evidence::issuer_and_requested_service_set_must_match
}

pub fn check_exchanged_token(at_limit: &str, too_long: &str)
    requires at_limit.spec_bytes().len() == 65_536, too_long.spec_bytes().len() == 65_537,
{
    let accepted = exchanged_token_is_bounded(at_limit);
    let refused = exchanged_token_is_bounded(too_long);
    assert(accepted && !refused); // checks exchanged_token_rule with check_exchanged_token in service_evidence::provider_evidence_preserves_the_exact_size_limits
}

pub fn check_retirement_coverage() {
    let covered = retire_for_complete_services(29u8, 0);
    let incomplete = retire_for_complete_services(29u8, 1);
    assert(covered == Some(29) && incomplete is None); // checks retirement_coverage_rule with check_retirement_coverage in service_evidence::retirement_only_publishes_complete_coverage
}

pub fn check_account_expiry_precedence() {
    let absent = account_consent_evidence(ReportedGrant::Missing);
    let fallback = account_consent_evidence(ReportedGrant::Unsupported);
    let expired_legacy = account_consent_evidence(ReportedGrant::Listed { live: false, legacy: true, whole: true });
    let live_legacy = account_consent_evidence(ReportedGrant::Listed { live: true, legacy: true, whole: true });
    assert(absent is NotGranted && fallback is Unsupported && expired_legacy is Expired && live_legacy is Unavailable); // checks account_consent_rule with check_account_expiry_precedence in service_evidence::expired_legacy_consent_is_distinct_from_live_legacy_consent
}

pub fn check_requested_evidence() {
    proof {
        reveal_strlit("drive");
        reveal_strlit("mail");
    }
    let requested = ["drive", "mail"];
    let different = ["mail", "drive"];
    proof {
        assert(requested@[0]@ == "drive"@);
        assert(different@[0]@ == "mail"@);
        assert(requested@[0]@ != different@[0]@);
    }
    let complete = exact_requested_services(&requested, &requested);
    let short = exact_requested_services(&requested, &["drive"]);
    let changed = exact_requested_services(&requested, &different);
    let empty = exact_requested_services(&[], &[]);
    assert(!empty); // checks exact_requested_services_rule with check_requested_evidence in service_evidence::issuer_and_requested_service_set_must_match
    assert(complete);
    assert(!short);
    assert(!changed);
}

pub fn check_retirement_scope_read() {
    let empty = retirement_requires_service_evidence(0);
    let one = retirement_requires_service_evidence(1);
    assert(!empty && one); // checks retirement_service_read_rule with check_retirement_scope_read in service_evidence::retirement_only_publishes_complete_coverage
}

pub fn check_reviewed_consent() {
    proof {
        reveal_strlit("same");
        reveal_strlit("changed");
    }
    let omitted = reviewed_consent_matches(None, None);
    let matched = reviewed_consent_matches(Some("same"), Some("same"));
    let changed = reviewed_consent_matches(Some("same"), Some("changed"));
    assert(omitted && matched && !changed); // checks reviewed_consent_rule with check_reviewed_consent in service_evidence::review_and_query_modes_use_the_original_scope
}

pub fn check_consent_query_scope() {
    let default = consent_query_scope(None);
    let incremental = consent_query_scope(Some("email proxy"));
    assert(default.scope@ == "openid profile email roles proxy"@ && !default.incremental); // checks consent_query_scope_rule with check_consent_query_scope in service_evidence::review_and_query_modes_use_the_original_scope
    assert(incremental.scope == "email proxy" && incremental.incremental);
}

pub fn check_redemption_evidence() {
    use cma_auth::service_consent_rules::ConsentRead;
    let missing = redemption_evidence(&ConsentRead::<u8>::Available(None));
    let unsupported = redemption_evidence(&ConsentRead::<u8>::UnsupportedCredential);
    let listed = ConsentRead::Available(Some(19u8));
    let retained = redemption_evidence(&listed);
    assert(missing is Absent); // checks redemption_evidence_rule with check_redemption_evidence in service_evidence::redemption_only_falls_back_for_unsupported_consent
    assert(unsupported is ConfirmedToken);
    assert(retained matches RedemptionEvidence::Listed(original) && *original == 19);
}

pub fn check_provider_client(base: &str, id: &str, secret: &str)
    requires base.spec_bytes().len() > 0, base.spec_bytes()[base.spec_bytes().len() - 1] != 47u8,
{
    let client = provider_client(Some(ProviderClient { base_url: base, client_id: id, client_secret: secret }));
    assert(client matches Some(plan) && plan.client.client_id == id); // checks provider_client_rule with check_provider_client in service_evidence::configured_provider_client_preserves_credentials_and_trims_only_trailing_slashes
    assert(client matches Some(plan) && plan.client.client_secret == secret);
    assert(client matches Some(plan) && plan.base_end == base.spec_bytes().len());
    let absent = provider_client(None);
    assert(absent is None);
}

pub fn check_unsupported_scope() {
    use cma_auth::service_consent_rules::ConsentRead;
    let absent = unsupported_scope(&ConsentRead::<u8>::Available(None));
    let unsupported = unsupported_scope(&ConsentRead::<u8>::UnsupportedCredential);
    assert(!absent && unsupported); // checks unsupported_scope_rule with check_unsupported_scope in service_evidence::redemption_only_falls_back_for_unsupported_consent
}

pub fn check_credential_observation() {
    let received = credential_observation::<_, u8>(Ok(10u32));
    let refused = credential_observation::<u32, _>(Err(4u8));
    assert(received == Some(10) && refused is None); // checks credential_observation_rule with check_credential_observation in service_evidence::retained_credential_and_discovery_keep_original_observations
}

pub fn check_discovery_endpoints() {
    let (authorization, token, introspection, browser, api) = (10u8, 11u8, 12u8, 7u8, 8u8);
    let plan = discovery_endpoint_plan(&authorization, &token, &introspection, &browser, &api);
    assert(*plan@[2].0 == 12 && *plan@[2].1 == 8); // checks discovery_endpoint_rule with check_discovery_endpoints in service_evidence::retained_credential_and_discovery_keep_original_observations
    assert(*plan@[0].0 == 10 && *plan@[0].1 == 7 && *plan@[1].0 == 11 && *plan@[1].1 == 8);
}

}
