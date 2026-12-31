use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn management_root_rule(
    scheme: &str, path: &str, username: &str, password: Option<&str>,
    query: Option<&str>, fragment: Option<&str>,
) -> bool {
    &&& (scheme@, path@) == ("https"@, "/"@)
    &&& username@.len() == 0 && password is None
    &&& query is None && fragment is None
}

pub open spec fn service_evidence_limit(count: usize) -> bool {
    count < 101
}

pub open spec fn evidence_issuer_rule(requested: &str, configured: &str) -> bool {
    requested@ == configured@
}

pub open spec fn exchanged_token_rule(token: &str) -> bool {
    1 <= token.spec_bytes().len() <= 65_536
}

pub open spec fn retirement_coverage_rule<V>(version: &V, missing: usize, result: &Option<V>) -> bool {
    match result {
        Some(retained) => missing == 0 && *retained == *version,
        None => missing > 0,
    }
}

pub open spec fn account_consent_rule(observed: ReportedGrant) -> AccountEvidence {
    match observed {
        ReportedGrant::Unsupported => AccountEvidence::Unsupported,
        ReportedGrant::Missing => AccountEvidence::NotGranted,
        ReportedGrant::Listed { live, legacy, whole } => {
            if !live { AccountEvidence::Expired }
            else if legacy { AccountEvidence::Unavailable }
            else if whole { AccountEvidence::Authorized }
            else { AccountEvidence::Partial }
        }
    }
}

pub open spec fn exact_requested_services_rule(requested: &[&str], missing: &[&str]) -> bool {
    &&& 0 < requested@.len() == missing@.len()
    &&& forall |i: int| 0 <= i < requested@.len() ==> #[trigger] requested@[i]@ == missing@[i]@
}

pub open spec fn retirement_service_read_rule(required: usize) -> bool {
    0 < required
}

pub open spec fn reviewed_consent_rule(reviewed: Option<&str>, observed: Option<&str>) -> bool {
    reviewed is None || reviewed is Some && observed is Some && reviewed->Some_0@ == observed->Some_0@
}

pub open spec fn consent_query_scope_rule(current: Option<&str>, result: &ConsentQueryScope) -> bool {
    match current {
        Some(scope) => result.incremental && result.scope == scope,
        None => !result.incremental && result.scope@ == "openid profile email roles proxy"@,
    }
}

pub open spec fn redemption_evidence_rule<T>(
    read: &crate::service_consent_rules::ConsentRead<T>,
    result: &RedemptionEvidence<T>,
) -> bool {
    use crate::service_consent_rules::ConsentRead;
    match (read, result) {
        (ConsentRead::Available(Some(grant)), RedemptionEvidence::Listed(retained)) => *retained == grant,
        (ConsentRead::Available(None), RedemptionEvidence::Absent) => true,
        (ConsentRead::UnsupportedCredential, RedemptionEvidence::ConfirmedToken) => true,
        _ => false,
    }
}

pub open spec fn provider_client_rule(
    configured: &Option<ProviderClient>,
    result: &Option<ProviderClientPlan>,
) -> bool {
    match (configured, result) {
        (None, None) => true,
        (Some(configured), Some(plan)) => {
            let base = configured.base_url.spec_bytes();
            &&& plan.client.base_url == configured.base_url
            &&& plan.client.client_id == configured.client_id
            &&& plan.client.client_secret == configured.client_secret
            &&& plan.base_end <= base.len()
            &&& plan.base_end > 0 ==> base[plan.base_end as int - 1] != 47u8
            &&& forall |i: int| plan.base_end <= i < base.len() ==> #[trigger] base[i] == 47u8
        }
        _ => false,
    }
}

pub open spec fn unsupported_scope_rule<T>(read: &crate::service_consent_rules::ConsentRead<T>) -> bool {
    read is UnsupportedCredential
}

pub open spec fn credential_observation_rule<T, E>(read: &Result<T, E>, result: &Option<T>) -> bool {
    match (read, result) {
        (Ok(credential), Some(original)) => original == credential,
        (Err(_), None) => true,
        _ => false,
    }
}

pub open spec fn discovery_endpoint_rule<Endpoint, Origin>(
    authorization: &Endpoint, token: &Endpoint, introspection: &Endpoint,
    browser: &Origin, api: &Origin, result: &[(&Endpoint, &Origin); 3],
) -> bool {
    &&& result@[0] == (authorization, browser)
    &&& result@[1] == (token, api)
    &&& result@[2] == (introspection, api)
}

}
