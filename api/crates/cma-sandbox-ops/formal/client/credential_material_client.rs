use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use cma_sandbox_ops::credential_material::{IssuanceIdentity, IssuanceState};
use cma_sandbox_ops::credential_material_rules::*;
use layer3_adapter::GithubRepositoryScopeNeed::{PublicRepo, Repo};

verus! {
pub fn check_github_connection_matches_rule(service: &str, admitted: &str, route: &str) {
    let result = github_connection_matches(service, admitted, route);
    assert(result ==> service@ == "api-github"@ && admitted@ == route@);
    let result = github_connection_matches("api-github", "one", "one");
    assert(result);
    let result = github_connection_matches("api-github", "one", "other");
    assert(!result); // checks github_connection_matches_rule with check_github_connection_matches_rule in credential_material::github_connection_matches_rule
}
pub fn check_credential_connection_rule() {
    proof { reveal_strlit("one"); reveal_strlit("other"); }
    let missing = credential_connection(None, None);
    assert(missing is Absent);
    let exact = credential_connection(Some(("api-github", "one")), Some("one"));
    assert(exact is Validate);
    let foreign = credential_connection(Some(("api-github", "one")), Some("other"));
    assert(foreign is Refuse); // checks credential_connection_rule with check_credential_connection_rule in credential_material::credential_connection_rule
    let unexpected = credential_connection(None, Some("one"));
    assert(unexpected is Refuse);
}
pub fn check_repository_scope_matches_rule(admitted: Option<RepositoryBinding<'_>>) {
    let ghost absent = admitted.is_none();
    let result = repository_scope_matches(admitted, None);
    assert(result == absent);
    let admitted = repository_scope_matches(None, None);
    assert(admitted);
    let allowed = repository_scope_matches(
        Some(RepositoryBinding { repository: "owner/repo", requirement: RepositoryRequirement::PublicRepositoryWrite }),
        Some(("owner/repo", PublicRepo)),
    );
    assert(allowed);
    let refused = repository_scope_matches(
        Some(RepositoryBinding { repository: "owner/repo", requirement: RepositoryRequirement::PublicRepositoryWrite }),
        Some(("owner/repo", Repo)),
    );
    assert(!refused); // checks repository_scope_matches_rule with check_repository_scope_matches_rule in credential_material::repository_scope_matches_rule
}
pub fn check_credential_route_allowed_rule(source: CredentialSourceIdentity, present: bool) {
    let result = credential_route_allowed(source, present);
    assert(result is Absent <==> !present);
    let allowed = credential_route_allowed(CredentialSourceIdentity::Managed, true);
    assert(allowed is Validate);
    let refused = credential_route_allowed(CredentialSourceIdentity::Provided { digest: "fixture" }, true);
    assert(refused is Refuse); // checks credential_route_allowed_rule with check_credential_route_allowed_rule in credential_material::credential_route_allowed_rule
}
pub fn check_credential_digest_check_rule() {
    proof { reveal_strlit("bare"); reveal_strlit("receipt"); }
    let scoped = credential_digest_check(CredentialSourceIdentity::Binding { id: "binding", endpoint: None }, "receipt");
    assert(scoped matches CredentialDigestCheck::Receipt(value) && value@ == "receipt"@);
    let bare = credential_digest_check(CredentialSourceIdentity::Provided { digest: "bare" }, "receipt");
    assert(bare matches CredentialDigestCheck::Bare(value) && value@ == "bare"@); // checks credential_digest_check_rule with check_credential_digest_check_rule in credential_material::credential_digest_check_rule
    let managed = credential_digest_check(CredentialSourceIdentity::Managed, "receipt");
    assert(managed is NoDigest);
}
pub fn check_material_digest_matches_rule(expected: &str, observed: &str) {
    let result = material_digest_matches(expected, observed);
    assert(result ==> expected@ == observed@);
    let result = material_digest_matches("provided-same", "provided-same");
    assert(result);
    let result = material_digest_matches("provided-same", "provided-other");
    assert(!result); // checks material_digest_matches_rule with check_material_digest_matches_rule in credential_material::material_digest_matches_rule
}
pub fn check_material_owner_rule(observed: MaterialOwner, expected: MaterialOwner) {
    let result = material_owner(observed, expected);
    assert(result ==> observed.sandbox@ == expected.sandbox@ && observed.owner@ == expected.owner@);
    let managed = MaterialOwner { sandbox: "s", owner: "owner", source: CredentialSourceIdentity::Managed };
    let allowed = material_owner(managed, managed);
    assert(allowed);
    let supplied = MaterialOwner { source: CredentialSourceIdentity::Provided { digest: "fixture" }, ..managed };
    let refused = material_owner(supplied, managed);
    assert(!refused); // checks material_owner_rule with check_material_owner_rule in credential_material::material_owner_rule
}
pub fn check_credential_source_identity_matches_rule(
    observed: CredentialSourceIdentity, admitted: CredentialSourceIdentity,
) {
    let matched = credential_source_identity_matches(observed, admitted);
    assert(matched == (credential_source_facts(observed) == credential_source_facts(admitted))); // checks credential_source_identity_matches_rule with check_credential_source_identity_matches_rule in credential_material::credential_source_identity_matches_rule
}
pub fn check_credential_authority_identity_matches_rule(
    observed: CredentialAuthorityIdentity, admitted: CredentialAuthorityIdentity,
) {
    let matched = credential_authority_identity_matches(observed, admitted);
    let ghost exact = observed.generation == admitted.generation
        && observed.provider_key_id@ == admitted.provider_key_id@
        && observed.provider_state_version == admitted.provider_state_version
        && observed.issued_at@ == admitted.issued_at@
        && observed.expires_at@ == admitted.expires_at@
        && observed.grant_fingerprint@ == admitted.grant_fingerprint@;
    assert(matched == exact); // checks credential_authority_identity_matches_rule with check_credential_authority_identity_matches_rule in credential_material::credential_authority_identity_matches_rule
}
pub fn check_delivery_material_matches_rule(
    qualified: bool, observed: CredentialAuthorityIdentity, admitted: CredentialAuthorityIdentity,
) {
    let matched = delivery_material_matches(qualified, observed, admitted);
    let ghost expected = qualified
        && observed.generation == admitted.generation
        && observed.provider_key_id@ == admitted.provider_key_id@
        && observed.provider_state_version == admitted.provider_state_version
        && observed.issued_at@ == admitted.issued_at@
        && observed.expires_at@ == admitted.expires_at@
        && observed.grant_fingerprint@ == admitted.grant_fingerprint@;
    assert(matched == expected); // checks delivery_material_matches_rule with check_delivery_material_matches_rule in credential_material::delivery_material_requires_qualified_exact_authority
    let original = CredentialAuthorityIdentity {
        generation: 7, provider_key_id: "key", provider_state_version: 1,
        issued_at: "issued", expires_at: "expires", grant_fingerprint: "grant",
    };
    let foreign = CredentialAuthorityIdentity { provider_state_version: 2, ..original };
    let accepted = delivery_material_matches(true, original, original);
    let unqualified = delivery_material_matches(false, original, original);
    let different = delivery_material_matches(true, foreign, original);
    assert(accepted && !unqualified && !different);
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
pub fn check_replayed_material_rule(
    identity: &IssuanceIdentity, recorded_fence: u64, originating_fence: u64,
    observed_generation: u64, recorded_generation: u64, issued: &str, created: &str,
    expiry: Option<u64>, now: u64, provider_identity: String, request_digest: String,
) {
    let result = replayed_material(
        identity, recorded_fence, originating_fence, observed_generation, recorded_generation,
        issued, created, expiry, now,
    );
    let ghost live = match expiry { Some(time) => now < time, None => false };
    let ghost exact = (*identity) is Prepared && recorded_fence == originating_fence
        && observed_generation == recorded_generation && issued@ == created@ && live;
    assert(result == exact); // checks replayed_material_rule with check_replayed_material_rule in credential_material::replayed_material_rule
    let prepared = IssuanceIdentity::Prepared { provider_identity, request_digest };
    let accepted = replayed_material(&prepared, 7, 7, 2, 2, "at", "at", Some(51), 50);
    assert(accepted);
    let expired = replayed_material(&prepared, 7, 7, 2, 2, "at", "at", Some(50), 50);
    assert(!expired);
    let legacy = replayed_material(&IssuanceIdentity::LegacyUnobserved, 7, 7, 2, 2, "at", "at", Some(51), 50);
    assert(!legacy);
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
pub fn check_retirement_observation_current_rule(
    observed_scope: &[u8; 32], baseline_scope: &[u8; 32],
    observed: Option<u64>, baseline: Option<u64>,
) {
    let current = retirement_observation_current(observed_scope, baseline_scope, observed, baseline);
    assert(current ==> observed_scope@[31] == baseline_scope@[31]);
    let scope = [1u8; 32];
    let current = retirement_observation_current(&scope, &scope, Some(7), Some(7));
    assert(current);
    let older = retirement_observation_current(&scope, &scope, Some(6), Some(7));
    assert(!older); // checks retirement_observation_current_rule with check_retirement_observation_current_rule in credential_material::retirement_observation_current_rule
    let unknown = retirement_observation_current(&scope, &scope, None, Some(7));
    assert(!unknown);
    let unversioned = retirement_observation_current(&scope, &scope, None, None);
    assert(unversioned);
}
pub fn check_retirement_authority_matches_rule() {
    let current = RetirementVersion {
        grant: [1u8; 16], scope: [2u8; 32], granted_at_ms: 11, token_generation: Some(7),
    };
    let matched = retirement_authority_matches(current, current, None);
    assert(matched);
    let later = RetirementVersion { granted_at_ms: 12, ..current };
    let matched = retirement_authority_matches(later, current, None);
    assert(!matched); // checks retirement_authority_matches_rule with check_retirement_authority_matches_rule in credential_material::retirement_authority_matches_rule
    let legacy = RetirementVersion { scope: [3u8; 32], token_generation: None, ..current };
    let matched = retirement_authority_matches(legacy, current, Some(&legacy.scope));
    assert(matched);
}
pub fn check_retirement_verdict_rule(baseline: RetirementVersion) {
    let verdict = retirement_verdict(None, Some(baseline), None);
    assert(verdict is Unverified);
    let current = RetirementVersion {
        grant: [1u8; 16], scope: [2u8; 32], granted_at_ms: 11, token_generation: Some(7),
    };
    let verdict = retirement_verdict(Some(current), Some(current), Some((current, [3u8; 32])));
    assert(verdict is Admitted);
    let legacy = RetirementVersion { scope: [3u8; 32], token_generation: None, ..current };
    let verdict = retirement_verdict(Some(legacy), Some(current), None);
    assert(verdict == RetirementVerdict::Renew(RetirementRenewal { previous: current, missing: true })); // checks retirement_verdict_rule with check_retirement_verdict_rule in credential_material::retirement_verdict_rule
    let verdict = retirement_verdict(Some(legacy), Some(current), Some((current, legacy.scope)));
    assert(verdict is Admitted);
    let changed = RetirementVersion { granted_at_ms: 12, ..current };
    let verdict = retirement_verdict(Some(legacy), Some(current), Some((changed, legacy.scope)));
    assert(verdict == RetirementVerdict::CheckReplacement {
        observed: changed, renewal: RetirementRenewal { previous: changed, missing: false },
    });
}
pub fn check_retirement_replacement_rule(observed: RetirementVersion) {
    let renewal = RetirementRenewal { previous: observed, missing: true };
    let result = retirement_replacement(Some(()), observed, renewal);
    assert(result == Ok(observed));
    let result = retirement_replacement(None::<()>, observed, renewal);
    assert(result == Err(renewal)); // checks retirement_replacement_rule with check_retirement_replacement_rule in credential_material::retirement_replacement_rule
}
pub fn check_retirement_issuance_rule(provider: String, digest: String) {
    let identity = IssuanceIdentity::Prepared { provider_identity: provider, request_digest: digest };
    let requested = if let IssuanceIdentity::Prepared { provider_identity, .. } = &identity {
        provider_identity.as_str()
    } else {
        ""
    };
    let outcome = retirement_issuance(("s", "a", 18), ("s", "a"), &identity, IssuanceState::Accepted, requested);
    assert(outcome == RetirementIssuance::ReadMaterial(18)); // checks retirement_issuance_rule with check_retirement_issuance_rule in credential_material::retirement_issuance_rule
    let outcome = retirement_issuance(("s", "a", 18), ("s", "a"), &identity, IssuanceState::Unknown, requested);
    assert(outcome is NoAuthority);
}
pub fn check_retirement_key_matches_rule() {
    let matched = retirement_key_matches(("key", 7), "key", Some(7));
    assert(matched);
    let matched = retirement_key_matches(("key", 6), "key", Some(7));
    assert(!matched); // checks retirement_key_matches_rule with check_retirement_key_matches_rule in credential_material::retirement_key_matches_rule
    let matched = retirement_key_matches(("key", 6), "key", None);
    assert(matched);
}
pub fn check_retirement_recorded_key_rule() {
    let matched = retirement_recorded_key(None, Some("key"), &[], "key");
    assert(matched); // checks retirement_recorded_key_rule with check_retirement_recorded_key_rule in credential_material::retirement_recorded_key_rule
    let matched = retirement_recorded_key(None, None, &[], "key");
    assert(!matched);
}
pub fn check_retirement_debt_rule() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let status = retirement_debt(("s", "a", "key"), ("s", "a", "key"));
    assert(status == Some(true));
    let status = retirement_debt(("s", "b", "key"), ("s", "a", "key"));
    assert(status.is_none()); // checks retirement_debt_rule with check_retirement_debt_rule in credential_material::retirement_debt_rule
}
pub fn check_retirement_baseline_rule() {
    let current = RetirementVersion {
        grant: [1u8; 16], scope: [2u8; 32], granted_at_ms: 11, token_generation: Some(7),
    };
    let historical = RetirementVersion { granted_at_ms: 4, ..current };
    let selected = retirement_baseline(Some(historical), Some(current));
    assert(selected.is_some() && selected.unwrap().granted_at_ms == 4); // checks retirement_baseline_rule with check_retirement_baseline_rule in credential_material::retirement_baseline_rule
    let selected = retirement_baseline(None, Some(current));
    assert(selected == Some(current));
}
pub fn check_retirement_missing_token_rule() {
    let baseline = RetirementVersion {
        grant: [1u8; 16], scope: [2u8; 32], granted_at_ms: 11, token_generation: Some(7),
    };
    let admitted = RetirementVersion { token_generation: None, ..baseline };
    let selected = retirement_missing_token(Some(admitted), Some(baseline));
    assert(selected == Some(baseline)); // checks retirement_missing_token_rule with check_retirement_missing_token_rule in credential_material::retirement_missing_token_rule
    let selected = retirement_missing_token(Some(admitted), None);
    assert(selected.is_none());
}
pub fn check_retirement_unadmitted_scope_rule(previous: RetirementVersion) {
    let accepted = retirement_unadmitted_scope(Some(previous), previous);
    assert(accepted);
    let accepted = retirement_unadmitted_scope(None, previous);
    assert(!accepted); // checks retirement_unadmitted_scope_rule with check_retirement_unadmitted_scope_rule in credential_material::retirement_unadmitted_scope_rule
}
pub fn check_retirement_refusal_authority_rule() {
    let baseline = RetirementVersion {
        grant: [1u8; 16], scope: [2u8; 32], granted_at_ms: 11, token_generation: Some(7),
    };
    let observed = RetirementVersion { granted_at_ms: 12, ..baseline };
    let selected = retirement_refusal_authority(Some(observed), baseline);
    assert(selected == Some(observed)); // checks retirement_refusal_authority_rule with check_retirement_refusal_authority_rule in credential_material::retirement_refusal_authority_rule
    let selected = retirement_refusal_authority(None, RetirementVersion { token_generation: None, ..baseline });
    assert(selected.is_none());
}
pub fn check_issuance_resume_rule(
    retained: IssuanceResumeIdentity, requested: IssuanceResumeIdentity, published: u64,
) {
    let ghost owned = retained.owner@ == requested.owner@ && retained.sandbox@ == requested.sandbox@;
    let ghost same_operation = retained.operation@ == requested.operation@;
    let retained_generation = retained.generation;
    let requested_generation = requested.generation;
    let result = issuance_resume(retained, requested, IssuanceState::Unknown, true, published);
    assert(!owned ==> result is Foreign);
    assert(owned && retained_generation > requested_generation ==> result is Uncertain);
    assert(owned && retained_generation < requested_generation && retained_generation <= published ==> result is New);
    assert(owned && same_operation && retained_generation == requested_generation ==> result is Uncertain); // checks issuance_resume_rule with check_issuance_resume_rule in credential_material::issuance_resume_rule

    let replay = issuance_resume(
        IssuanceResumeIdentity { owner: "o", sandbox: "s", operation: "first", generation: 7 },
        IssuanceResumeIdentity { owner: "o", sandbox: "s", operation: "first", generation: 7 },
        IssuanceState::Accepted, true, 6,
    );
    assert(replay is Replay);
    let unpublished = issuance_resume(
        IssuanceResumeIdentity { owner: "o", sandbox: "s", operation: "first", generation: 7 },
        IssuanceResumeIdentity { owner: "o", sandbox: "s", operation: "next", generation: 8 },
        IssuanceState::Accepted, true, 6,
    );
    assert(unpublished is Uncertain);
}
pub fn check_issuance_scope_current_rule(issued: u64, floor: u64, retained: &[u8; 32], required: &[u8; 32]) {
    let result = issuance_scope_current(issued, floor, retained, required);
    assert(result ==> issued > floor);
    assert(result ==> retained@[0] == required@[0]);

    let scope = [1u8; 32];
    let result = issuance_scope_current(8, 7, &scope, &scope);
    assert(result);
    let result = issuance_scope_current(7, 7, &scope, &scope);
    assert(!result); // checks issuance_scope_current_rule with check_issuance_scope_current_rule in credential_material::issuance_scope_current_rule
    let mut other = scope;
    other[31] = 2;
    let result = issuance_scope_current(8, 7, &scope, &other);
    assert(!result);
}
pub fn check_same_owner_scope_rule(observed: &[u8; 32], expected: &[u8; 32]) {
    let result = same_owner_scope(observed, expected);
    assert(result ==> observed@[0] == expected@[0]);
    let scope = [1u8; 32];
    let matched = same_owner_scope(&scope, &scope);
    assert(matched);
    let mut other = scope;
    other[31] = 2;
    let matched = same_owner_scope(&scope, &other);
    assert(!matched); // checks same_owner_scope_rule with check_same_owner_scope_rule in credential_material::same_owner_scope_rule
}
pub fn check_issuance_operation_allowed_rule(
    admitted: &str, sandbox: &str, issuance: CredentialIssuanceOperation,
    kind: MajorOpKind, phase: OpExecPhase,
) {
    let result = issuance_operation_allowed(admitted, sandbox, issuance, kind, phase);
    let ghost allowed = match issuance {
        CredentialIssuanceOperation::Create => kind is ClaimPreparedSandbox || kind is ProvisionSandbox,
        CredentialIssuanceOperation::Revive => kind is ReviveSandbox,
    };
    assert(result == (admitted@ == sandbox@ && allowed && phase is Executing)); // checks issuance_operation_allowed_rule with check_issuance_operation_allowed_rule in credential_material::issuance_operation_allowed_rule
    let create = CredentialIssuanceOperation::Create;
    let revive = CredentialIssuanceOperation::Revive;
    let live = OpExecPhase::Executing;
    let original = issuance_operation_allowed("one", "one", create, MajorOpKind::ClaimPreparedSandbox, live);
    assert(original);
    let foreign_kind = issuance_operation_allowed("one", "one", revive, MajorOpKind::ProvisionSandbox, live);
    assert(!foreign_kind);
}
pub fn check_issuance_generation_allowed_rule(pending: Option<u64>, committed: u64, requested: u64) {
    let result = issuance_generation_allowed(pending, committed, requested);
    assert(result == (pending is None && requested as int - 1 == committed as int)); // checks issuance_generation_allowed_rule with check_issuance_generation_allowed_rule in credential_material::issuance_generation_allowed_rule
    let next = issuance_generation_allowed(None, 3, 4);
    assert(next);
    let staged = issuance_generation_allowed(Some(4), 3, 4);
    assert(!staged);
    let overflow = issuance_generation_allowed(None, u64::MAX, 0);
    assert(!overflow);
}
pub fn check_mint_write_disposition_rule(write: &Result<bool, u8>) {
    let disposition = mint_write_disposition(write);
    let ghost expected = match *write {
        Ok(true) => MintWriteDisposition::Written,
        Ok(false) => MintWriteDisposition::Refused,
        Err(_) => MintWriteDisposition::Uncertain,
    };
    assert(disposition == expected); // checks mint_write_disposition_rule with check_mint_write_disposition_rule in credential_material::mint_write_disposition_rule
}
pub fn check_mint_route_identity_matches_rule(
    observed: Option<MintRouteIdentity>, admitted: Option<MintRouteIdentity>,
) {
    let ghost complete = match (&observed, &admitted) {
        (Some(left), Some(right)) => {
            &&& left.catalog@ == right.catalog@
            &&& left.service@ == right.service@
            &&& mint_repository_facts(&left.repository) == mint_repository_facts(&right.repository)
            &&& left.alternatives@.len() == right.alternatives@.len()
            &&& forall |i: int| 0 <= i < right.alternatives@.len() ==>
                #[trigger] mint_alternative_facts(&right.alternatives@[i])
                    == mint_alternative_facts(&left.alternatives@[i])
        },
        (None, None) => true,
        _ => false,
    };
    let result = mint_route_identity_matches(observed, admitted);
    assert(result == complete); // checks mint_route_identity_matches_rule with check_mint_route_identity_matches_rule in credential_material::mint_route_identity_matches_rule
}
pub fn check_mint_result_matches_rule(observed: MintMaterialIdentity, admitted: MintMaterialIdentity) {
    let ghost exact = observed.owner@ == admitted.owner@
        && observed.value@ == admitted.value@
        && credential_source_facts(observed.source) == credential_source_facts(admitted.source)
        && credential_authority_facts(observed.authority) == credential_authority_facts(admitted.authority)
        && mint_route_identity_matches_rule(&observed.route, &admitted.route, true);
    let result = mint_result_matches(observed, admitted);
    assert(result == exact); // checks mint_result_matches_rule with check_mint_result_matches_rule in credential_material::mint_result_matches_rule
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

pub fn check_mint_readback_route_rule(write: MintWriteDisposition, matched: Option<bool>) {
    let route = mint_readback_route(write, matched);
    let exact = mint_readback_route(MintWriteDisposition::Uncertain, Some(true));
    let conflict = mint_readback_route(MintWriteDisposition::Refused, Some(false));
    let missing = mint_readback_route(MintWriteDisposition::Refused, None);
    let uncertain = mint_readback_route(MintWriteDisposition::Uncertain, None);
    assert(((route is Revoke) <==> (write is Refused && matched.is_none())) && exact is Retained && conflict is Uncertain && missing is Revoke && uncertain is Uncertain); // checks mint_readback_route_rule with check_mint_readback_route_rule in credential_material::mint_reconciliation_keeps_original_custody_and_revocation_order
}

pub fn check_rejected_mint_retry_rule(available: bool, permitted: bool) {
    let retry = rejected_mint_retry(available, permitted);
    let allowed = rejected_mint_retry(true, true);
    let exhausted = rejected_mint_retry(false, true);
    assert((retry == (available && permitted)) && allowed && !exhausted); // checks rejected_mint_retry_rule with check_rejected_mint_retry_rule in credential_material::mint_reconciliation_keeps_original_custody_and_revocation_order
}
}
