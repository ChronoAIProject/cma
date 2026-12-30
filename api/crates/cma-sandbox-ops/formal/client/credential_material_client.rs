use cma_sandbox_ops::credential_material_rules::*;

verus! {
pub fn check_github_connection_matches_rule(service: &str, admitted: &str, route: &str) {
    let result = github_connection_matches(service, admitted, route);
    assert(result ==> service@ == "api-github"@ && admitted@ == route@);
    let result = github_connection_matches("api-github", "one", "one");
    assert(result);
    let result = github_connection_matches("api-github", "one", "other");
    assert(!result); // checks github_connection_matches_rule with check_github_connection_matches_rule in credential_material::github_connection_matches_rule
}
pub fn check_repository_scope_matches_rule(admitted: Option<RepositoryBinding<'_>>) {
    let ghost absent = admitted.is_none();
    let result = repository_scope_matches(admitted, None);
    assert(result == absent);
    let admitted = repository_scope_matches(None, None);
    assert(admitted);
    let allowed = repository_scope_matches(
        Some(RepositoryBinding { repository: "owner/repo", public: true }),
        Some(RepositoryBinding { repository: "owner/repo", public: true }),
    );
    assert(allowed);
    let refused = repository_scope_matches(
        Some(RepositoryBinding { repository: "owner/repo", public: true }),
        Some(RepositoryBinding { repository: "owner/repo", public: false }),
    );
    assert(!refused); // checks repository_scope_matches_rule with check_repository_scope_matches_rule in credential_material::repository_scope_matches_rule
}
pub fn check_credential_route_allowed_rule(managed: bool, route: Option<bool>) {
    let result = credential_route_allowed(managed, route);
    assert(result && route.is_some() ==> managed && route.unwrap());
    let allowed = credential_route_allowed(true, Some(true));
    assert(allowed);
    let refused = credential_route_allowed(false, Some(true));
    assert(!refused); // checks credential_route_allowed_rule with check_credential_route_allowed_rule in credential_material::credential_route_allowed_rule
}
pub fn check_material_digest_matches_rule(expected: &str, observed: &str) {
    let result = material_digest_matches(expected, observed);
    assert(result ==> expected@ == observed@);
    let result = material_digest_matches("provided-same", "provided-same");
    assert(result);
    let result = material_digest_matches("provided-same", "provided-other");
    assert(!result); // checks material_digest_matches_rule with check_material_digest_matches_rule in credential_material::material_digest_matches_rule
}
pub fn check_material_owner_rule(observed: &str, owner: &str, source: bool) {
    let result = material_owner("s", "s", observed, owner, source);
    assert(result ==> observed@ == owner@ && source);
    let allowed = material_owner("s", "s", "owner", "owner", true);
    assert(allowed);
    let refused = material_owner("s", "s", "foreign", "owner", true);
    assert(!refused); // checks material_owner_rule with check_material_owner_rule in credential_material::material_owner_rule
}
pub fn check_image_credential_identity_rule(
    observed: ImageCredentialIdentity,
    admitted: ImageCredentialIdentity,
) {
    let matches = image_credential_identity_matches(observed, admitted);
    assert(matches ==> observed.authority.grant_fingerprint@ == admitted.authority.grant_fingerprint@); // checks image_credential_identity_rule with check_image_credential_identity_rule in credential_material::image_credential_matches_exact_custody
    assert(matches ==> observed.sandbox@ == admitted.sandbox@ && observed.owner@ == admitted.owner@);
    assert(matches ==> observed.authority.generation == admitted.authority.generation
        && observed.authority.provider_key_id@ == admitted.authority.provider_key_id@
        && observed.authority.provider_state_version == admitted.authority.provider_state_version
        && observed.authority.issued_at@ == admitted.authority.issued_at@
        && observed.authority.expires_at@ == admitted.authority.expires_at@);
    let authority = CredentialAuthorityIdentity {
        generation: 5,
        provider_key_id: "provider-key",
        provider_state_version: 7,
        issued_at: "now",
        expires_at: "later",
        grant_fingerprint: "current-grants",
    };
    let pinned = ImageCredentialIdentity {
        sandbox: "sandbox",
        owner: "owner",
        source: CredentialSourceIdentity::Binding { id: "binding", endpoint: Some("endpoint") },
        authority,
    };
    let same = image_credential_identity_matches(pinned, pinned);
    let without_endpoint = image_credential_identity_matches(pinned, ImageCredentialIdentity {
        source: CredentialSourceIdentity::Binding { id: "binding", endpoint: None },
        ..pinned
    });
    let changed_grants = image_credential_identity_matches(pinned, ImageCredentialIdentity {
        authority: CredentialAuthorityIdentity { grant_fingerprint: "different-grants", ..authority },
        ..pinned
    });
    assert(same && !without_endpoint && !changed_grants);
}
pub fn check_replayed_material_rule(fence: u64, expiry: Option<u64>, now: u64) {
    let result = replayed_material(true, fence, 7, 2, 2, "at", "at", expiry, now);
    assert(result ==> fence == 7 && expiry.is_some() && expiry.unwrap() > now);
    let accepted = replayed_material(true, 7, 7, 2, 2, "at", "at", Some(51), 50);
    assert(accepted);
    let refused = replayed_material(true, 7, 7, 2, 2, "at", "at", Some(50), 50);
    assert(!refused); // checks replayed_material_rule with check_replayed_material_rule in credential_material::replayed_material_rule
}
pub fn check_issuer_retryable_status_rule(status: u16) {
    let result = issuer_retryable_status(status);
    assert(result ==> status == 429 || status >= 500);
    let result = issuer_retryable_status(429);
    assert(result);
    let result = issuer_retryable_status(499);
    assert(!result); // checks issuer_retryable_status_rule with check_issuer_retryable_status_rule in credential_material::issuer_retryable_status_rule
}
pub fn check_legacy_retirement_scope_rule(admitted: Option<u64>, baseline: Option<u64>) {
    let legacy = legacy_retirement_scope(admitted, baseline);
    assert(legacy ==> admitted.is_none() && baseline.is_some());
    let legacy = legacy_retirement_scope(None, Some(7));
    assert(legacy);
    let unversioned = legacy_retirement_scope(None, None);
    assert(!unversioned); // checks legacy_retirement_scope_rule with check_legacy_retirement_scope_rule in credential_material::legacy_retirement_scope_rule
}
pub fn check_retirement_observation_current_rule(scope: bool, observed: Option<u64>, baseline: Option<u64>) {
    let current = retirement_observation_current(scope, observed, baseline);
    assert(current ==> scope && (baseline.is_none() || (observed.is_some() && observed.unwrap() >= baseline.unwrap())));
    let current = retirement_observation_current(true, Some(7), Some(7));
    assert(current);
    let older = retirement_observation_current(true, Some(6), Some(7));
    assert(!older); // checks retirement_observation_current_rule with check_retirement_observation_current_rule in credential_material::retirement_observation_current_rule
}
pub fn check_retirement_verdict_rule(unchanged: bool, replaceable: bool, legacy: bool) {
    let verdict = retirement_verdict(unchanged, replaceable, legacy);
    assert(verdict is Admitted ==> unchanged);
    let verdict = retirement_verdict(true, false, true);
    assert(verdict is Admitted);
    let verdict = retirement_verdict(false, false, true);
    assert(verdict is RenewObserved); // checks retirement_verdict_rule with check_retirement_verdict_rule in credential_material::retirement_verdict_rule
}
pub fn check_issuance_resume_rule(retained: u64, requested: u64, published: u64) {
    let result = issuance_resume(true, true, true, retained, requested, published, true);
    assert(retained >= requested ==> result is Uncertain);
    let result = issuance_resume(true, false, true, 7, 7, 6, true);
    assert(result is Replay);
    let result = issuance_resume(true, true, true, 7, 7, 7, true);
    assert(result is Uncertain); // checks issuance_resume_rule with check_issuance_resume_rule in credential_material::issuance_resume_rule
}
pub fn check_issuance_scope_current_rule(issued: u64, floor: u64, scope: bool) {
    let result = issuance_scope_current(issued, floor, scope);
    assert(result ==> issued > floor && scope);
    let result = issuance_scope_current(8, 7, true);
    assert(result);
    let result = issuance_scope_current(7, 7, true);
    assert(!result); // checks issuance_scope_current_rule with check_issuance_scope_current_rule in credential_material::issuance_scope_current_rule
}
pub fn check_issuance_operation_allowed_rule(admitted: &str, sandbox: &str, kind: bool, executing: bool) {
    let result = issuance_operation_allowed(admitted, sandbox, kind, executing);
    assert(result ==> admitted@ == sandbox@ && kind && executing);
    let result = issuance_operation_allowed("s", "s", true, true);
    assert(result);
    let result = issuance_operation_allowed("s", "s", true, false);
    assert(!result); // checks issuance_operation_allowed_rule with check_issuance_operation_allowed_rule in credential_material::issuance_operation_allowed_rule
}
pub fn check_issuance_generation_allowed_rule(pending: bool, next: Option<u64>, requested: u64) {
    let result = issuance_generation_allowed(pending, next, requested);
    assert(result ==> !pending && next == Some(requested));
    let result = issuance_generation_allowed(false, Some(4), 4);
    assert(result);
    let result = issuance_generation_allowed(true, Some(4), 4);
    assert(!result); // checks issuance_generation_allowed_rule with check_issuance_generation_allowed_rule in credential_material::issuance_generation_allowed_rule
}
pub fn check_mint_result_matches_rule(observed: &str, owner: &str, source: bool, authority: bool, route: bool, material: bool) {
    let result = mint_result_matches(observed, owner, source, authority, route, material);
    assert(result ==> observed@ == owner@ && source && authority && route && material);
    let result = mint_result_matches("owner", "owner", true, true, true, true);
    assert(result);
    let result = mint_result_matches("owner", "owner", true, true, true, false);
    assert(!result); // checks mint_result_matches_rule with check_mint_result_matches_rule in credential_material::mint_result_matches_rule
}
pub fn check_rejected_mint_refusal_rule(status: u16) {
    let result = rejected_mint_refusal(status);
    assert(result is Retry ==> status == 408 || status == 429 || 500 <= status <= 599);
    let result = rejected_mint_refusal(503);
    assert(result is Retry);
    let result = rejected_mint_refusal(404);
    assert(result is Inspect); // checks rejected_mint_refusal_rule with check_rejected_mint_refusal_rule in credential_material::rejected_mint_refusal_rule
    let result = rejected_mint_refusal(401);
    assert(result is Stop);
}
}
