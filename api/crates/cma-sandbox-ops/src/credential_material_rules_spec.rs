verus! {
pub open spec fn github_connection_matches_rule(service: &str, admitted: &str, route: &str, result: bool) -> bool {
    result == (service@ == "api-github"@ && admitted@ == route@)
}
pub open spec fn credential_connection_rule(
    selected: Option<(&str, &str)>, route: Option<&str>, result: CredentialRouteCheck,
) -> bool {
    let absent = selected.is_none() && route.is_none();
    let known = selected.is_some() && route.is_some()
        && selected.unwrap().0@ == "api-github"@
        && selected.unwrap().1@ == route.unwrap()@;
    match result {
        CredentialRouteCheck::Absent => absent,
        CredentialRouteCheck::Validate => known,
        CredentialRouteCheck::Refuse => !absent && !known,
    }
}
pub open spec fn repository_scope_matches_rule(
    admitted: Option<RepositoryBinding>, route: Option<(&str, GithubRepositoryScopeNeed)>, result: bool,
) -> bool {
    result == match (admitted, route) {
        (None, None) => true,
        (Some(expected), Some((repository, scope))) => expected.repository@ == repository@
            && ((expected.requirement is PublicRepositoryWrite && scope is PublicRepo)
                || (expected.requirement is PrivateRepositoryRead && scope is Repo)),
        _ => false,
    }
}
pub open spec fn credential_route_allowed_rule(
    source: CredentialSourceIdentity, present: bool, result: CredentialRouteCheck,
) -> bool {
    let managed = source is Managed || source is ManagedConnection;
    match result {
        CredentialRouteCheck::Absent => !present,
        CredentialRouteCheck::Validate => present && managed,
        CredentialRouteCheck::Refuse => present && !managed,
    }
}
pub open spec fn credential_digest_check_rule(
    source: CredentialSourceIdentity, provider_key: &str, result: CredentialDigestCheck,
) -> bool {
    match result {
        CredentialDigestCheck::NoDigest => source is Managed || source is ManagedConnection,
        CredentialDigestCheck::Receipt(expected) => source is Binding && expected@ == provider_key@,
        CredentialDigestCheck::Bare(expected) => match source {
            CredentialSourceIdentity::Provided { digest } => expected@ == digest@,
            _ => false,
        },
    }
}
pub open spec fn material_digest_matches_rule(expected: &str, observed: &str, result: bool) -> bool {
    result == (expected@ == observed@)
}
pub open spec fn material_owner_rule(observed: MaterialOwner, expected: MaterialOwner, result: bool) -> bool {
    result == (observed.sandbox@ == expected.sandbox@ && observed.owner@ == expected.owner@
        && credential_source_facts(observed.source) == credential_source_facts(expected.source))
}

pub open spec fn credential_source_facts(source: CredentialSourceIdentity) -> (
    int, Seq<char>, Seq<char>, Seq<char>, bool, Option<Seq<char>>,
) {
    match source {
        CredentialSourceIdentity::Managed => (0, seq![], seq![], seq![], false, None),
        CredentialSourceIdentity::ManagedConnection {
            service, connection, repository, public_repository,
        } => (1, service@, connection@, repository@, public_repository, None),
        CredentialSourceIdentity::Provided { digest } => (2, digest@, seq![], seq![], false, None),
        CredentialSourceIdentity::Binding { id, endpoint } => (
            3, id@, seq![], seq![], false,
            if endpoint.is_some() { Some(endpoint.unwrap()@) } else { None },
        ),
    }
}

pub open spec fn credential_source_identity_matches_rule(
    observed: CredentialSourceIdentity, admitted: CredentialSourceIdentity, matched: bool,
) -> bool {
    matched == (credential_source_facts(observed) == credential_source_facts(admitted))
}

pub open spec fn credential_authority_facts(
    authority: CredentialAuthorityIdentity,
) -> (u64, Seq<char>, i64, Seq<char>, Seq<char>, Seq<char>) {
    (
        authority.generation, authority.provider_key_id@, authority.provider_state_version,
        authority.issued_at@, authority.expires_at@, authority.grant_fingerprint@,
    )
}

pub open spec fn credential_authority_identity_matches_rule(
    observed: CredentialAuthorityIdentity, admitted: CredentialAuthorityIdentity, matched: bool,
) -> bool {
    matched == (credential_authority_facts(observed) == credential_authority_facts(admitted))
}

pub open spec fn delivery_material_matches_rule(
    qualified: bool, observed: CredentialAuthorityIdentity,
    admitted: CredentialAuthorityIdentity, matched: bool,
) -> bool {
    matched == (qualified && credential_authority_identity_matches_rule(observed, admitted, true))
}

pub open spec fn image_credential_identity_rule(
    observed: ImageCredentialIdentity, admitted: ImageCredentialIdentity, matched: bool,
) -> bool {
    let left = observed.authority;
    let right = admitted.authority;
    let same_identity = (observed.sandbox@, observed.owner@) == (admitted.sandbox@, admitted.owner@)
        && credential_source_facts(observed.source) == credential_source_facts(admitted.source)
        && (left.generation, left.provider_key_id@, left.provider_state_version,
            left.issued_at@, left.expires_at@)
            == (right.generation, right.provider_key_id@, right.provider_state_version,
                right.issued_at@, right.expires_at@);
    let same_grants = left.grant_fingerprint@ == right.grant_fingerprint@;
    &&& matched ==> same_identity && same_grants
    &&& same_identity && same_grants ==> matched
}
pub open spec fn replayed_material_rule(identity: &IssuanceIdentity, original_fence: u64, admitted_fence: u64, authority_generation: u64, intent_generation: u64, issued: &str, created: &str, expires: Option<u64>, now: u64, result: bool) -> bool {
    result == ((*identity) is Prepared && original_fence == admitted_fence && authority_generation == intent_generation && issued@ == created@
        && expires.is_some() && expires.unwrap() > now)
}
pub open spec fn issuer_retryable_status_rule(status: u16, result: bool) -> bool {
    result == (status == 429 || status >= 500)
}
pub open spec fn legacy_retirement_scope_rule(admitted: Option<u64>, baseline: Option<u64>, result: bool) -> bool {
    result == (admitted == None && baseline != None)
}
pub open spec fn retirement_observation_current_rule(
    observed_scope: &[u8; 32], baseline_scope: &[u8; 32],
    observed: Option<u64>, baseline: Option<u64>, result: bool,
) -> bool {
    result == (owner_scopes_equal(observed_scope, baseline_scope)
        && (baseline.is_none() || (observed.is_some() && observed.unwrap() >= baseline.unwrap())))
}
pub open spec fn matched_retirement_authority(
    admitted: RetirementVersion, observed: RetirementVersion, legacy_scope: Option<&[u8; 32]>,
) -> bool {
    admitted.granted_at_ms == observed.granted_at_ms
        && (forall|i: int| 0 <= i < 16 ==> #[trigger] admitted.grant@[i] == observed.grant@[i])
        && match legacy_scope {
            Some(scope) => admitted.token_generation.is_none() && owner_scopes_equal(&admitted.scope, scope),
            None => admitted.token_generation == observed.token_generation
                && owner_scopes_equal(&admitted.scope, &observed.scope),
        }
}
pub open spec fn retirement_authority_matches_rule(
    admitted: RetirementVersion, observed: RetirementVersion, legacy_scope: Option<&[u8; 32]>,
    result: bool,
) -> bool {
    result == matched_retirement_authority(admitted, observed, legacy_scope)
}
pub open spec fn retirement_verdict_rule(
    admitted: Option<RetirementVersion>, baseline: Option<RetirementVersion>,
    observed: Option<(RetirementVersion, [u8; 32])>, result: RetirementVerdict,
) -> bool {
    if admitted.is_none() || baseline.is_none() {
        result is Unverified
    } else {
        let admitted = admitted.unwrap();
        let baseline = baseline.unwrap();
        let legacy = admitted.token_generation.is_none() && baseline.token_generation.is_some();
        let scoped = legacy || owner_scopes_equal(&admitted.scope, &baseline.scope);
        let current = observed.is_some() && {
            let version = observed.unwrap().0;
            owner_scopes_equal(&version.scope, &baseline.scope)
                && (baseline.token_generation.is_none()
                    || (version.token_generation.is_some()
                        && version.token_generation.unwrap() >= baseline.token_generation.unwrap()))
        };
        let matches = current && {
            let (version, consent) = observed.unwrap();
            matched_retirement_authority(admitted, version, if legacy { Some(&consent) } else { None })
        };
        match result {
            RetirementVerdict::Unverified => !scoped,
            RetirementVerdict::Admitted => scoped && matches,
            RetirementVerdict::Renew(renewal) => scoped && !current
                && renewal.previous == (if legacy { baseline } else { admitted })
                && renewal.missing == legacy,
            RetirementVerdict::CheckReplacement { observed: replacement, renewal } =>
                scoped && current && !matches
                    && replacement == observed.unwrap().0
                    && renewal.previous == (if legacy { replacement } else { admitted })
                    && !renewal.missing,
        }
    }
}
pub open spec fn retirement_replacement_rule<T>(
    replacement: &Option<T>, observed: RetirementVersion, renewal: RetirementRenewal,
    result: Result<RetirementVersion, RetirementRenewal>,
) -> bool {
    (replacement.is_some() ==> result == Ok(observed))
        && (replacement.is_none() ==> result == Err(renewal))
}
pub open spec fn retirement_issuance_rule(
    recorded: (&str, &str, u64), expected: (&str, &str), identity: &IssuanceIdentity,
    state: IssuanceState, provider: &str, result: RetirementIssuance,
) -> bool {
    let owned = recorded.0@ == expected.0@ && recorded.1@ == expected.1@;
    let prepared = *identity is Prepared;
    let foreign_provider = match identity {
        IssuanceIdentity::Prepared { provider_identity, .. } => provider_identity@ != provider@,
        IssuanceIdentity::LegacyUnobserved => false,
    };
    match result {
        RetirementIssuance::Foreign => !owned,
        RetirementIssuance::WrongProvider => owned && foreign_provider,
        RetirementIssuance::ReadMaterial(generation) => owned && prepared && !foreign_provider
            && state is Accepted && generation == recorded.2,
        RetirementIssuance::NoAuthority => owned && !foreign_provider && (!prepared || state is Unknown),
    }
}
pub open spec fn retirement_key_matches_rule(
    recorded: (&str, u64), key: &str, generation: Option<u64>, result: bool,
) -> bool {
    result == (recorded.0@ == key@ && (generation.is_none() || generation.unwrap() == recorded.1))
}
pub open spec fn retirement_recorded_key_rule(
    current: Option<&str>, pending: Option<&str>, debt: &[&str], key: &str, result: bool,
) -> bool {
    result == ((current.is_some() && current.unwrap()@ == key@)
        || (pending.is_some() && pending.unwrap()@ == key@)
        || exists|i: int| 0 <= i < debt@.len() && #[trigger] debt@[i]@ == key@)
}
pub open spec fn retirement_debt_rule(
    recorded: (&str, &str, &str), expected: (&str, &str, &str), result: Option<bool>,
) -> bool {
    (result.is_some() <==> recorded.0@ == expected.0@ && recorded.1@ == expected.1@)
        && (result.is_some() ==> result.unwrap() == (recorded.2@ == expected.2@))
}
pub open spec fn retirement_baseline_rule(
    historical: Option<RetirementVersion>, current: Option<RetirementVersion>,
    result: Option<RetirementVersion>,
) -> bool {
    match current {
        None => result == historical,
        Some(current) => result.is_some() && {
            let selected = result.unwrap();
            let same_scope = historical.is_some()
                && owner_scopes_equal(&historical.unwrap().scope, &current.scope);
            selected.grant == current.grant && selected.scope == current.scope
                && selected.token_generation == current.token_generation
                && selected.granted_at_ms == (if same_scope { historical.unwrap().granted_at_ms } else { current.granted_at_ms })
        },
    }
}
pub open spec fn retirement_missing_token_rule(
    admitted: Option<RetirementVersion>, baseline: Option<RetirementVersion>, result: Option<RetirementVersion>,
) -> bool {
    if baseline.is_none() {
        result.is_none()
    } else {
        let previous = baseline.unwrap();
        let renew_admission = admitted.is_some()
            && (admitted.unwrap().token_generation.is_some() || previous.token_generation.is_none());
        result == (if renew_admission { admitted } else { baseline })
    }
}
pub open spec fn retirement_unadmitted_scope_rule(
    observed: Option<RetirementVersion>, previous: RetirementVersion, result: bool,
) -> bool {
    result == (observed.is_some() && owner_scopes_equal(&observed.unwrap().scope, &previous.scope))
}
pub open spec fn retirement_refusal_authority_rule(
    observed: Option<RetirementVersion>, baseline: RetirementVersion, result: Option<RetirementVersion>,
) -> bool {
    let qualified = observed.is_some() && owner_scopes_equal(&observed.unwrap().scope, &baseline.scope);
    if qualified {
        result == observed
    } else if baseline.token_generation.is_some() {
        result == Some(baseline)
    } else {
        result.is_none()
    }
}
pub open spec fn issuance_resume_rule(
    retained: IssuanceResumeIdentity, requested: IssuanceResumeIdentity, state: IssuanceState,
    admitted: bool, published: u64, result: IssuanceResume,
) -> bool {
    let owned = retained.owner@ == requested.owner@ && retained.sandbox@ == requested.sandbox@;
    let unknown = state is Unknown;
    let same_generation = retained.generation == requested.generation;
    let same_operation = retained.operation@ == requested.operation@;
    let observing = owned && unknown && !admitted;
    let blocked = owned && unknown && admitted && retained.generation >= requested.generation;
    let resumable = owned && !observing && !blocked;
    match result {
        IssuanceResume::Foreign => !owned,
        IssuanceResume::Observe => observing,
        IssuanceResume::Uncertain => blocked || (resumable && ((same_generation && admitted && !same_operation) || (!same_generation && retained.generation > published))),
        IssuanceResume::Replay => resumable && same_generation && (!admitted || same_operation),
        IssuanceResume::New => resumable && !same_generation && retained.generation <= published,
    }
}
pub open spec fn issuance_scope_current_rule(
    issued: u64, floor: u64, retained: &[u8; 32], required: &[u8; 32], result: bool,
) -> bool {
    result == (issued > floor && owner_scopes_equal(retained, required))
}
pub open spec fn same_owner_scope_rule(observed: &[u8; 32], expected: &[u8; 32], result: bool) -> bool {
    result == owner_scopes_equal(observed, expected)
}
pub open spec fn owner_scopes_equal(observed: &[u8; 32], expected: &[u8; 32]) -> bool {
    forall|i: int| 0 <= i < 32 ==> #[trigger] observed@[i] == expected@[i]
}
pub open spec fn issuance_operation_allowed_rule(
    admitted_sandbox: &str, sandbox: &str, issuance: CredentialIssuanceOperation,
    kind: MajorOpKind, phase: OpExecPhase, result: bool,
) -> bool {
    let eligible_kind = (kind is ClaimPreparedSandbox && issuance is Create)
        || (kind is ProvisionSandbox && issuance is Create)
        || (kind is ReviveSandbox && issuance is Revive);
    result == (admitted_sandbox@ == sandbox@ && eligible_kind && phase is Executing)
}
pub open spec fn issuance_generation_allowed_rule(pending: Option<u64>, committed: u64, requested: u64, result: bool) -> bool {
    result == (pending.is_none() && requested as int == committed as int + 1)
}
pub open spec fn mint_write_disposition_rule<E>(write: &Result<bool, E>, result: MintWriteDisposition) -> bool {
    match result {
        MintWriteDisposition::Written => *write == Ok(true),
        MintWriteDisposition::Refused => *write == Ok(false),
        MintWriteDisposition::Uncertain => (*write) is Err,
    }
}
pub open spec fn mint_repository_facts(
    repository: &Option<MintRepositoryIdentity>,
) -> Option<(Seq<char>, GithubRepositoryScopeNeed, Seq<char>)> {
    match repository {
        None => None,
        Some(scope) => Some((scope.repository@, scope.required_scope, scope.manage_url@)),
    }
}

pub open spec fn mint_alternative_facts(
    service: &PlatformServiceRoute,
) -> (Seq<char>, Seq<char>, Option<Seq<char>>) {
    let catalog = if service.catalog_id.is_some() { Some(service.catalog_id.unwrap()@) } else { None };
    (service.service_id@, service.slug@, catalog)
}

pub open spec fn mint_alternative_lists_match(
    observed: &[PlatformServiceRoute], admitted: &[PlatformServiceRoute],
) -> bool {
    observed@.len() == admitted@.len()
        && (forall |i: int| 0 <= i < observed@.len() ==>
            #[trigger] mint_alternative_facts(&observed@[i]) == mint_alternative_facts(&admitted@[i]))
}

pub open spec fn mint_route_identity_matches_rule(
    observed: &Option<MintRouteIdentity>, admitted: &Option<MintRouteIdentity>, matched: bool,
) -> bool {
    matched == match (observed, admitted) {
        (None, None) => true,
        (Some(left), Some(right)) => left.service@ == right.service@ && left.catalog@ == right.catalog@
            && mint_repository_facts(&left.repository) == mint_repository_facts(&right.repository)
            && mint_alternative_lists_match(left.alternatives, right.alternatives),
        _ => false,
    }
}

pub open spec fn mint_result_matches_rule(
    observed: MintMaterialIdentity, admitted: MintMaterialIdentity, result: bool,
) -> bool {
    result == (observed.owner@ == admitted.owner@
        && credential_source_facts(observed.source) == credential_source_facts(admitted.source)
        && credential_authority_facts(observed.authority) == credential_authority_facts(admitted.authority)
        && mint_route_identity_matches_rule(&observed.route, &admitted.route, true)
        && observed.value@ == admitted.value@)
}
pub open spec fn rejected_mint_refusal_rule(status: u16, result: RejectedMintRefusal) -> bool {
    let retry = status == 408 || status == 429 || 500 <= status <= 599;
    let inspect = status == 404 || status == 409;
    match result {
        RejectedMintRefusal::Retry => retry,
        RejectedMintRefusal::Inspect => inspect,
        RejectedMintRefusal::Stop => !retry && !inspect,
    }
}

pub open spec fn mint_readback_route_rule(
    write: MintWriteDisposition, matched: Option<bool>, route: MintReadbackRoute,
) -> bool {
    &&& (route is Retained) <==> matched == Some(true)
    &&& (route is Revoke) <==> (write is Refused && matched.is_none())
}

pub open spec fn rejected_mint_retry_rule(available: bool, permitted: bool, result: bool) -> bool {
    &&& result ==> available
    &&& result ==> permitted
    &&& (available && permitted) ==> result
}
}
