//! Exact selected connection, repository and provider-key material qualification.
use crate::credential_material::{IssuanceIdentity, IssuanceState};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use layer3_adapter::{GithubRepositoryScopeNeed, PlatformServiceRoute};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credential_material_rules_spec.rs");

// Rule — A selected GitHub connection names the GitHub service and exact admitted service ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_connection_matches_rule(service, admitted, route, result)))]
pub fn github_connection_matches(service: &str, admitted: &str, route: &str) -> bool {
    service == "api-github" && admitted == route
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialRouteCheck {
    Absent,
    Validate,
    Refuse,
}

// Rule — A route is validated only for the selected GitHub connection. Both absent is valid.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_connection_rule(selected, route, result)))]
pub fn credential_connection(
    selected: Option<(&str, &str)>,
    route: Option<&str>,
) -> CredentialRouteCheck {
    match (selected, route) {
        (None, None) => CredentialRouteCheck::Absent,
        (Some((service, connection)), Some(route))
            if github_connection_matches(service, connection, route) =>
        {
            CredentialRouteCheck::Validate
        }
        _ => CredentialRouteCheck::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepositoryRequirement {
    PublicRepositoryWrite,
    PrivateRepositoryRead,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RepositoryBinding<'a> {
    pub repository: &'a str,
    pub requirement: RepositoryRequirement,
}

// Rule — A route carries exactly the originally selected repository and scope requirement, or neither side has a repository.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repository_scope_matches_rule(admitted, route, result)))]
pub fn repository_scope_matches(
    admitted: Option<RepositoryBinding<'_>>,
    route: Option<(&str, GithubRepositoryScopeNeed)>,
) -> bool {
    match (admitted, route) {
        (None, None) => true,
        (Some(admitted), Some((repository, scope))) => {
            admitted.repository == repository
                && matches!(
                    (admitted.requirement, scope),
                    (
                        RepositoryRequirement::PublicRepositoryWrite,
                        GithubRepositoryScopeNeed::PublicRepo
                    ) | (
                        RepositoryRequirement::PrivateRepositoryRead,
                        GithubRepositoryScopeNeed::Repo
                    )
                )
        }
        _ => false,
    }
}

// Rule — No route is permitted for a supplied credential; a managed route must qualify through its existing validator.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_route_allowed_rule(source, present, result)))]
pub fn credential_route_allowed(
    source: CredentialSourceIdentity<'_>,
    present: bool,
) -> CredentialRouteCheck {
    if !present {
        CredentialRouteCheck::Absent
    } else if matches!(
        source,
        CredentialSourceIdentity::Managed | CredentialSourceIdentity::ManagedConnection { .. }
    ) {
        CredentialRouteCheck::Validate
    } else {
        CredentialRouteCheck::Refuse
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialDigestCheck<'a> {
    NoDigest,
    Receipt(&'a str),
    Bare(&'a str),
}

// Rule — Validate binding material against the stored receipt and provided material against the stored bare digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_digest_check_rule(source, provider_key, result)))]
pub fn credential_digest_check<'a>(
    source: CredentialSourceIdentity<'a>,
    provider_key: &'a str,
) -> CredentialDigestCheck<'a> {
    match source {
        CredentialSourceIdentity::Managed | CredentialSourceIdentity::ManagedConnection { .. } => {
            CredentialDigestCheck::NoDigest
        }
        CredentialSourceIdentity::Binding { .. } => CredentialDigestCheck::Receipt(provider_key),
        CredentialSourceIdentity::Provided { digest } => CredentialDigestCheck::Bare(digest),
    }
}

// Rule — Material belongs to the exact persisted provider-key digest, using the original hash implementation as the supplied observed fact.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures material_digest_matches_rule(expected, observed, result)))]
pub fn material_digest_matches(expected: &str, observed: &str) -> bool {
    expected == observed
}

// Rule — Custodied material must name the exact original Sandbox, owner and credential source.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures material_owner_rule(observed, expected, result)))]
pub fn material_owner(observed: MaterialOwner<'_>, expected: MaterialOwner<'_>) -> bool {
    observed.sandbox == expected.sandbox
        && observed.owner == expected.owner
        && credential_source_identity_matches(observed.source, expected.source)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CredentialSourceIdentity<'a> {
    Managed,
    ManagedConnection {
        service: &'a str,
        connection: &'a str,
        repository: &'a str,
        public_repository: bool,
    },
    Provided {
        digest: &'a str,
    },
    Binding {
        id: &'a str,
        endpoint: Option<&'a str>,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MaterialOwner<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub source: CredentialSourceIdentity<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CredentialAuthorityIdentity<'a> {
    pub generation: u64,
    pub provider_key_id: &'a str,
    pub provider_state_version: i64,
    pub issued_at: &'a str,
    pub expires_at: &'a str,
    pub grant_fingerprint: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ImageCredentialIdentity<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub source: CredentialSourceIdentity<'a>,
    pub authority: CredentialAuthorityIdentity<'a>,
}

// Rule — Credential sources match only when their variants and all recorded fields agree.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures credential_source_identity_matches_rule(observed, admitted, matched)))]
pub fn credential_source_identity_matches(
    observed: CredentialSourceIdentity<'_>,
    admitted: CredentialSourceIdentity<'_>,
) -> bool {
    use CredentialSourceIdentity::{Binding, Managed, ManagedConnection, Provided};

    match (observed, admitted) {
        (Managed, Managed) => true,
        (
            ManagedConnection {
                service,
                connection,
                repository,
                public_repository,
            },
            ManagedConnection {
                service: admitted_service,
                connection: admitted_connection,
                repository: admitted_repository,
                public_repository: admitted_public_repository,
            },
        ) => {
            service == admitted_service
                && connection == admitted_connection
                && repository == admitted_repository
                && public_repository == admitted_public_repository
        }
        (
            Provided { digest },
            Provided {
                digest: admitted_digest,
            },
        ) => digest == admitted_digest,
        (
            Binding { id, endpoint },
            Binding {
                id: admitted_id,
                endpoint: admitted_endpoint,
            },
        ) => {
            id == admitted_id
                && match (endpoint, admitted_endpoint) {
                    (Some(endpoint), Some(admitted_endpoint)) => endpoint == admitted_endpoint,
                    (None, None) => true,
                    _ => false,
                }
        }
        _ => false,
    }
}

// Rule — Credential authorities match only when all six recorded fields agree.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures credential_authority_identity_matches_rule(observed, admitted, matched)))]
pub fn credential_authority_identity_matches(
    observed: CredentialAuthorityIdentity<'_>,
    admitted: CredentialAuthorityIdentity<'_>,
) -> bool {
    observed.generation == admitted.generation
        && observed.provider_key_id == admitted.provider_key_id
        && observed.provider_state_version == admitted.provider_state_version
        && observed.issued_at == admitted.issued_at
        && observed.expires_at == admitted.expires_at
        && observed.grant_fingerprint == admitted.grant_fingerprint
}

// Rule — Deliver qualified material only when its authority is exactly the admitted authority.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures delivery_material_matches_rule(qualified, observed, admitted, matched)))]
pub fn delivery_material_matches(
    qualified: bool,
    observed: CredentialAuthorityIdentity<'_>,
    admitted: CredentialAuthorityIdentity<'_>,
) -> bool {
    qualified && credential_authority_identity_matches(observed, admitted)
}

// Rule — An image reopen uses material only from the same Sandbox, owner, complete credential source and exact admitted authority.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures image_credential_identity_rule(observed, admitted, matched)))]
pub fn image_credential_identity_matches(
    observed: ImageCredentialIdentity<'_>,
    admitted: ImageCredentialIdentity<'_>,
) -> bool {
    observed.sandbox == admitted.sandbox
        && observed.owner == admitted.owner
        && credential_source_identity_matches(observed.source, admitted.source)
        && credential_authority_identity_matches(observed.authority, admitted.authority)
}

// Rule — A recovered prepared issuance belongs to its exact immutable origin, generation and issued timestamp and has not expired.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replayed_material_rule(identity, original_fence, admitted_fence, authority_generation, intent_generation, issued, created, expires, now, result)))]
#[allow(clippy::too_many_arguments)]
pub fn replayed_material(
    identity: &IssuanceIdentity,
    original_fence: u64,
    admitted_fence: u64,
    authority_generation: u64,
    intent_generation: u64,
    issued: &str,
    created: &str,
    expires: Option<u64>,
    now: u64,
) -> bool {
    matches!(identity, IssuanceIdentity::Prepared { .. })
        && original_fence == admitted_fence
        && authority_generation == intent_generation
        && issued == created
        && match expires {
            Some(expiry) => expiry > now,
            None => false,
        }
}

// Rule — Only rate-limit responses and server failures are transient issuer refusals.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures issuer_retryable_status_rule(status, result)))]
pub fn issuer_retryable_status(status: u16) -> bool {
    status == 429 || status >= 500
}

// Rule — Only an admission without a generation over a generation-aware baseline carries a legacy consent scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_retirement_scope_rule(admitted, baseline, result)))]
pub fn legacy_retirement_scope(admitted: Option<u64>, baseline: Option<u64>) -> bool {
    admitted.is_none() && baseline.is_some()
}

// Rule — A current observation carries the baseline scope and has not regressed its token generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retirement_observation_current_rule(observed_scope, baseline_scope, observed, baseline, result)
))]
pub fn retirement_observation_current(
    observed_scope: &[u8; 32],
    baseline_scope: &[u8; 32],
    observed: Option<u64>,
    baseline: Option<u64>,
) -> bool {
    same_owner_scope(observed_scope, baseline_scope)
        && match (observed, baseline) {
            (_, None) => true,
            (Some(observed), Some(baseline)) => observed >= baseline,
            (None, Some(_)) => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetirementVersion {
    pub grant: [u8; 16],
    pub scope: [u8; 32],
    pub granted_at_ms: u64,
    pub token_generation: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetirementRenewal {
    pub previous: RetirementVersion,
    pub missing: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetirementVerdict {
    Unverified,
    Admitted,
    Renew(RetirementRenewal),
    CheckReplacement {
        observed: RetirementVersion,
        renewal: RetirementRenewal,
    },
}

// Rule — An admitted authority matches all recorded evidence, in the historical full-consent format when required.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retirement_authority_matches_rule(admitted, observed, legacy_scope, result)
))]
pub fn retirement_authority_matches(
    admitted: RetirementVersion,
    observed: RetirementVersion,
    legacy_scope: Option<&[u8; 32]>,
) -> bool {
    let (scope, generation) = match legacy_scope {
        Some(scope) => (scope, None),
        None => (&observed.scope, observed.token_generation),
    };
    if admitted.granted_at_ms != observed.granted_at_ms
        || admitted.token_generation != generation
        || !same_owner_scope(&admitted.scope, scope)
    {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall|i: int| 0 <= i < index ==> #[trigger] admitted.grant@[i] == observed.grant@[i],
    ))]
    for index in 0..16 {
        if admitted.grant[index] != observed.grant[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!(forall|i: int| 0 <= i < 16 ==> #[trigger] admitted.grant@[i] == observed.grant@[i]));
            }
            return false;
        }
    }
    true
}

// Rule — Require a scoped admission and a current observation. Honor the exact admission or check replacement and retain the correct renewal authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_verdict_rule(admitted, baseline, observed, result)))]
pub fn retirement_verdict(
    admitted: Option<RetirementVersion>,
    baseline: Option<RetirementVersion>,
    observed: Option<(RetirementVersion, [u8; 32])>,
) -> RetirementVerdict {
    let (Some(admitted), Some(baseline)) = (admitted, baseline) else {
        return RetirementVerdict::Unverified;
    };
    let legacy = legacy_retirement_scope(admitted.token_generation, baseline.token_generation);
    if !legacy && !same_owner_scope(&admitted.scope, &baseline.scope) {
        return RetirementVerdict::Unverified;
    }
    if let Some((version, consent_scope)) = observed {
        if retirement_observation_current(
            &version.scope,
            &baseline.scope,
            version.token_generation,
            baseline.token_generation,
        ) {
            let legacy_scope = if legacy { Some(&consent_scope) } else { None };
            if retirement_authority_matches(admitted, version, legacy_scope) {
                return RetirementVerdict::Admitted;
            }
            return RetirementVerdict::CheckReplacement {
                observed: version,
                renewal: RetirementRenewal {
                    previous: if legacy { version } else { admitted },
                    missing: false,
                },
            };
        }
    }
    RetirementVerdict::Renew(RetirementRenewal {
        previous: if legacy { baseline } else { admitted },
        missing: legacy,
    })
}

// Rule — A lower-layer replacement receipt selects the exact observed authority, otherwise retain the planned renewal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retirement_replacement_rule(&replacement, observed, renewal, result)
))]
pub fn retirement_replacement<T>(
    replacement: Option<T>,
    observed: RetirementVersion,
    renewal: RetirementRenewal,
) -> Result<RetirementVersion, RetirementRenewal> {
    match replacement {
        Some(_) => Ok(observed),
        None => Err(renewal),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetirementIssuance {
    Foreign,
    WrongProvider,
    ReadMaterial(u64),
    NoAuthority,
}

// Rule — Only an accepted prepared issuance for the exact Sandbox, owner and provider can authorize a readback.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retirement_issuance_rule(recorded, expected, identity, state, provider, result)
))]
pub fn retirement_issuance(
    recorded: (&str, &str, u64),
    expected: (&str, &str),
    identity: &IssuanceIdentity,
    state: IssuanceState,
    provider: &str,
) -> RetirementIssuance {
    if recorded.0 != expected.0 || recorded.1 != expected.1 {
        return RetirementIssuance::Foreign;
    }
    match identity {
        IssuanceIdentity::Prepared {
            provider_identity, ..
        } => {
            if provider_identity.as_str() != provider {
                RetirementIssuance::WrongProvider
            } else if matches!(state, IssuanceState::Accepted) {
                RetirementIssuance::ReadMaterial(recorded.2)
            } else {
                RetirementIssuance::NoAuthority
            }
        }
        IssuanceIdentity::LegacyUnobserved => RetirementIssuance::NoAuthority,
    }
}

// Rule — A retirement key matches the exact requested key and any pinned readback generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_key_matches_rule(recorded, key, generation, result)))]
pub fn retirement_key_matches(recorded: (&str, u64), key: &str, generation: Option<u64>) -> bool {
    recorded.0 == key
        && match generation {
            Some(generation) => recorded.1 == generation,
            None => true,
        }
}

// Rule — Direct retirement evidence requires the exact requested key in current, pending or recorded debt.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retirement_recorded_key_rule(current, pending, debt, key, result)
))]
pub fn retirement_recorded_key(
    current: Option<&str>,
    pending: Option<&str>,
    debt: &[&str],
    key: &str,
) -> bool {
    if let Some(current) = current {
        if current == key {
            return true;
        }
    }
    if let Some(pending) = pending {
        if pending == key {
            return true;
        }
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall|i: int| 0 <= i < index ==> #[trigger] debt@[i]@ != key@,
    ))]
    for index in 0..debt.len() {
        if debt[index] == key {
            return true;
        }
    }
    false
}

// Rule — A foreign revocation entry refuses the read, and a local entry qualifies only for the exact key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_debt_rule(recorded, expected, result)))]
pub fn retirement_debt(recorded: (&str, &str, &str), expected: (&str, &str, &str)) -> Option<bool> {
    if recorded.0 != expected.0 || recorded.1 != expected.1 {
        None
    } else {
        Some(recorded.2 == expected.2)
    }
}

// Rule — Current scope supplies the baseline, with retained grant time only for the same scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_baseline_rule(historical, current, result)))]
pub fn retirement_baseline(
    historical: Option<RetirementVersion>,
    current: Option<RetirementVersion>,
) -> Option<RetirementVersion> {
    let Some(mut current) = current else {
        return historical;
    };
    if let Some(previous) = historical {
        if same_owner_scope(&previous.scope, &current.scope) {
            current.granted_at_ms = previous.granted_at_ms;
        }
    }
    Some(current)
}

// Rule — Missing tokens renew the current admission, or renew the baseline for historical admissions.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_missing_token_rule(admitted, baseline, result)))]
pub fn retirement_missing_token(
    admitted: Option<RetirementVersion>,
    baseline: Option<RetirementVersion>,
) -> Option<RetirementVersion> {
    let baseline = baseline?;
    if let Some(admitted) = admitted {
        if !legacy_retirement_scope(admitted.token_generation, baseline.token_generation) {
            return Some(admitted);
        }
    }
    Some(baseline)
}

// Rule — A retirement without saved admission must still observe the exact current scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_unadmitted_scope_rule(observed, previous, result)))]
pub fn retirement_unadmitted_scope(
    observed: Option<RetirementVersion>,
    previous: RetirementVersion,
) -> bool {
    match observed {
        Some(observed) => same_owner_scope(&observed.scope, &previous.scope),
        None => false,
    }
}

// Rule — A provider refusal renews the matching observation first, otherwise the versioned baseline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_refusal_authority_rule(observed, baseline, result)))]
pub fn retirement_refusal_authority(
    observed: Option<RetirementVersion>,
    baseline: RetirementVersion,
) -> Option<RetirementVersion> {
    if let Some(observed) = observed {
        if same_owner_scope(&observed.scope, &baseline.scope) {
            return Some(observed);
        }
    }
    if baseline.token_generation.is_some() {
        Some(baseline)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssuanceResume {
    Foreign,
    Observe,
    Uncertain,
    Replay,
    New,
}

/// Identity and generation of the recorded receipt or the requested issuance.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct IssuanceResumeIdentity<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub operation: &'a str,
    pub generation: u64,
}

// Rule — Foreign custody, unresolved mint effects and unpublished accepted effects prevent a new mint. Same-generation replay must retain the admitted operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures issuance_resume_rule(retained, requested, state, admitted, published, result)))]
pub fn issuance_resume(
    retained: IssuanceResumeIdentity<'_>,
    requested: IssuanceResumeIdentity<'_>,
    state: IssuanceState,
    admitted: bool,
    published: u64,
) -> IssuanceResume {
    if retained.owner != requested.owner || retained.sandbox != requested.sandbox {
        return IssuanceResume::Foreign;
    }
    if matches!(state, IssuanceState::Unknown) {
        if !admitted {
            return IssuanceResume::Observe;
        }
        if retained.generation >= requested.generation {
            return IssuanceResume::Uncertain;
        }
    }
    if retained.generation == requested.generation {
        if admitted && retained.operation != requested.operation {
            IssuanceResume::Uncertain
        } else {
            IssuanceResume::Replay
        }
    } else if retained.generation > published {
        IssuanceResume::Uncertain
    } else {
        IssuanceResume::New
    }
}

// Rule — Retained owner consent must match the current required scope and exceed the original generation floor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures issuance_scope_current_rule(issued, floor, retained, required, result)))]
pub fn issuance_scope_current(
    issued: u64,
    floor: u64,
    retained: &[u8; 32],
    required: &[u8; 32],
) -> bool {
    issued > floor && same_owner_scope(retained, required)
}

// Rule — Recorded owner scopes agree exactly when all 32 bytes match.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_owner_scope_rule(observed, expected, result)))]
pub fn same_owner_scope(observed: &[u8; 32], expected: &[u8; 32]) -> bool {
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall|i: int| 0 <= i < index ==> #[trigger] observed@[i] == expected@[i],
    ))]
    for index in 0..32 {
        if observed[index] != expected[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!(forall|i: int| 0 <= i < 32 ==> #[trigger] observed@[i] == expected@[i]));
            }
            return false;
        }
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialIssuanceOperation {
    Create,
    Revive,
}

// Rule — Credential issuance requires the exact Sandbox and an executing prepared claim or provision for create, or an executing Sandbox revive for revive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures issuance_operation_allowed_rule(admitted_sandbox, sandbox, issuance, kind, phase, result)))]
pub fn issuance_operation_allowed(
    admitted_sandbox: &str,
    sandbox: &str,
    issuance: CredentialIssuanceOperation,
    kind: MajorOpKind,
    phase: OpExecPhase,
) -> bool {
    let kind_matches = matches!(
        (issuance, kind),
        (
            CredentialIssuanceOperation::Create,
            MajorOpKind::ClaimPreparedSandbox | MajorOpKind::ProvisionSandbox
        ) | (
            CredentialIssuanceOperation::Revive,
            MajorOpKind::ReviveSandbox
        )
    );
    admitted_sandbox == sandbox && kind_matches && matches!(phase, OpExecPhase::Executing)
}

// Rule — Create and revive may issue only the next exact generation without an existing pending credential.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures issuance_generation_allowed_rule(pending, committed, requested, result)))]
pub fn issuance_generation_allowed(pending: Option<u64>, committed: u64, requested: u64) -> bool {
    pending.is_none() && committed.checked_add(1) == Some(requested)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MintWriteDisposition {
    Written,
    Refused,
    Uncertain,
}

// Rule — A guarded mint write succeeds on Ok(true), is refused on Ok(false), and is uncertain on a store error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mint_write_disposition_rule(write, result)))]
pub fn mint_write_disposition<E>(write: &Result<bool, E>) -> MintWriteDisposition {
    match write {
        Ok(true) => MintWriteDisposition::Written,
        Ok(false) => MintWriteDisposition::Refused,
        Err(_) => MintWriteDisposition::Uncertain,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MintRepositoryIdentity<'a> {
    pub repository: &'a str,
    pub required_scope: GithubRepositoryScopeNeed,
    pub manage_url: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MintRouteIdentity<'a> {
    pub service: &'a str,
    pub catalog: &'a str,
    pub alternatives: &'a [PlatformServiceRoute],
    pub repository: Option<MintRepositoryIdentity<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MintMaterialIdentity<'a> {
    pub owner: &'a str,
    pub source: CredentialSourceIdentity<'a>,
    pub authority: CredentialAuthorityIdentity<'a>,
    pub route: Option<MintRouteIdentity<'a>>,
    pub value: &'a str,
}

// Rule — Mint routes match only when their primary selectors, repository scope, and ordered alternatives agree exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures mint_route_identity_matches_rule(&observed, &admitted, matched)))]
pub fn mint_route_identity_matches(
    observed: Option<MintRouteIdentity<'_>>,
    admitted: Option<MintRouteIdentity<'_>>,
) -> bool {
    use GithubRepositoryScopeNeed::{PublicRepo, Repo};

    let (left, right) = match (&observed, &admitted) {
        (None, None) => return true,
        (Some(left), Some(right)) => (left, right),
        _ => return false,
    };
    let same_repository = match (&left.repository, &right.repository) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            left.repository == right.repository
                && matches!(
                    (left.required_scope, right.required_scope),
                    (PublicRepo, PublicRepo) | (Repo, Repo)
                )
                && left.manage_url == right.manage_url
        }
        _ => false,
    };
    if left.service != right.service
        || left.catalog != right.catalog
        || !same_repository
        || left.alternatives.len() != right.alternatives.len()
    {
        return false;
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            left.alternatives@.len() == right.alternatives@.len(),
            mint_route_identity_matches_rule(&observed, &admitted, true)
                == mint_alternative_lists_match(left.alternatives, right.alternatives),
            forall |i: int| 0 <= i < index ==>
                #[trigger] mint_alternative_facts(&left.alternatives@[i])
                    == mint_alternative_facts(&right.alternatives@[i]),
    ))]
    for index in 0..left.alternatives.len() {
        let left_service = &left.alternatives[index];
        let right_service = &right.alternatives[index];
        let same_catalog = match (&left_service.catalog_id, &right_service.catalog_id) {
            (None, None) => true,
            (Some(left), Some(right)) => left.as_str() == right.as_str(),
            _ => false,
        };
        if left_service.service_id.as_str() != right_service.service_id.as_str()
            || left_service.slug.as_str() != right_service.slug.as_str()
            || !same_catalog
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let differing = index as int;
                assert(0 <= differing < left.alternatives@.len());
                assert(!mint_alternative_lists_match(left.alternatives, right.alternatives)) by {
                    if mint_alternative_lists_match(left.alternatives, right.alternatives) {
                        assert(mint_alternative_facts(&left.alternatives@[differing])
                            == mint_alternative_facts(&right.alternatives@[differing]));
                        assert(false);
                    }
                }
            }
            return false;
        }
    }
    true
}

// Rule — A persisted result reconciles the mint only if its owner, source, authority, route and secret value all agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mint_result_matches_rule(observed, admitted, result)))]
pub fn mint_result_matches(
    observed: MintMaterialIdentity<'_>,
    admitted: MintMaterialIdentity<'_>,
) -> bool {
    observed.owner == admitted.owner
        && credential_source_identity_matches(observed.source, admitted.source)
        && credential_authority_identity_matches(observed.authority, admitted.authority)
        && mint_route_identity_matches(observed.route, admitted.route)
        && observed.value == admitted.value
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectedMintRefusal {
    Retry,
    Inspect,
    Stop,
}

// Rule — Only transient revocation refusals permit another send; absence or conflict requires observing the exact key first.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rejected_mint_refusal_rule(status, result)))]
pub fn rejected_mint_refusal(status: u16) -> RejectedMintRefusal {
    match status {
        408 | 429 | 500..=599 => RejectedMintRefusal::Retry,
        404 | 409 => RejectedMintRefusal::Inspect,
        _ => RejectedMintRefusal::Stop,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MintReadbackRoute {
    Retained,
    Revoke,
    Uncertain,
}

// Rule — Return an exact readback. Revoke only after an explicit write refusal and an empty readback.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures mint_readback_route_rule(write, matched, route)))]
pub fn mint_readback_route(write: MintWriteDisposition, matched: Option<bool>) -> MintReadbackRoute {
    match (write, matched) {
        (_, Some(true)) => MintReadbackRoute::Retained,
        (MintWriteDisposition::Refused, None) => MintReadbackRoute::Revoke,
        _ => MintReadbackRoute::Uncertain,
    }
}

// Rule — Another revoke requires both a remaining retry and permission from the latest provider observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures rejected_mint_retry_rule(available, permitted, result)))]
pub fn rejected_mint_retry(available: bool, permitted: bool) -> bool {
    available && permitted
}
