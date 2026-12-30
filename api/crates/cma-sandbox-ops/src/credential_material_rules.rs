//! Exact selected connection, repository and provider-key material qualification.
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
pub struct RepositoryBinding<'a> {
    pub repository: &'a str,
    pub public: bool,
}

// Rule — A route carries exactly the originally selected repository and scope requirement, or neither side has a repository.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures repository_scope_matches_rule(admitted, route, result)))]
pub fn repository_scope_matches(
    admitted: Option<RepositoryBinding<'_>>,
    route: Option<RepositoryBinding<'_>>,
) -> bool {
    match (admitted, route) {
        (None, None) => true,
        (Some(admitted), Some(route)) => {
            admitted.repository == route.repository && admitted.public == route.public
        }
        _ => false,
    }
}

// Rule — No route is permitted for a supplied credential; a managed route must qualify through its existing validator.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_route_allowed_rule(managed, route_valid, result)))]
pub fn credential_route_allowed(managed: bool, route_valid: Option<bool>) -> bool {
    match route_valid {
        None => true,
        Some(valid) => managed && valid,
    }
}

// Rule — Material belongs to the exact persisted provider-key digest, using the original hash implementation as the supplied observed fact.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures material_digest_matches_rule(expected, observed, result)))]
pub fn material_digest_matches(expected: &str, observed: &str) -> bool {
    expected == observed
}

// Rule — Custodied material must name the exact original Sandbox, owner and credential source.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures material_owner_rule(observed_sandbox, sandbox, observed_owner, owner, source_matches, result)))]
pub fn material_owner(
    observed_sandbox: &str,
    sandbox: &str,
    observed_owner: &str,
    owner: &str,
    source_matches: bool,
) -> bool {
    observed_sandbox == sandbox && observed_owner == owner && source_matches
}

// Rule — A recovered prepared issuance belongs to its exact immutable origin, generation and issued timestamp and has not expired.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replayed_material_rule(prepared, original_fence, admitted_fence, authority_generation, intent_generation, issued, created, expires, now, result)))]
#[allow(clippy::too_many_arguments)]
pub fn replayed_material(
    prepared: bool,
    original_fence: u64,
    admitted_fence: u64,
    authority_generation: u64,
    intent_generation: u64,
    issued: &str,
    created: &str,
    expires: Option<u64>,
    now: u64,
) -> bool {
    prepared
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
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_observation_current_rule(scope_matches, observed, baseline, result)))]
pub fn retirement_observation_current(
    scope_matches: bool,
    observed: Option<u64>,
    baseline: Option<u64>,
) -> bool {
    scope_matches
        && match (observed, baseline) {
            (_, None) => true,
            (Some(observed), Some(baseline)) => observed >= baseline,
            (None, Some(_)) => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetirementVerdict {
    Admitted,
    Replaced,
    RenewObserved,
    RenewAdmitted,
}

// Rule — A qualified observation honors the exact admission first, then a valid replacement, then renews the relevant scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_verdict_rule(unchanged, replaceable, legacy, result)))]
pub fn retirement_verdict(unchanged: bool, replaceable: bool, legacy: bool) -> RetirementVerdict {
    if unchanged {
        RetirementVerdict::Admitted
    } else if replaceable {
        RetirementVerdict::Replaced
    } else if legacy {
        RetirementVerdict::RenewObserved
    } else {
        RetirementVerdict::RenewAdmitted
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

// Rule — Foreign custody, unresolved mint effects and unpublished accepted effects prevent a new mint. Same-generation replay must retain the admitted operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures issuance_resume_rule(owned, unknown, admitted, retained, requested, published, same_operation, result)))]
pub fn issuance_resume(
    owned: bool,
    unknown: bool,
    admitted: bool,
    retained: u64,
    requested: u64,
    published: u64,
    same_operation: bool,
) -> IssuanceResume {
    if !owned {
        return IssuanceResume::Foreign;
    }
    if unknown {
        if !admitted {
            return IssuanceResume::Observe;
        }
        if retained >= requested {
            return IssuanceResume::Uncertain;
        }
    }
    if retained == requested {
        if admitted && !same_operation {
            IssuanceResume::Uncertain
        } else {
            IssuanceResume::Replay
        }
    } else if retained > published {
        IssuanceResume::Uncertain
    } else {
        IssuanceResume::New
    }
}

// Rule — Retained owner consent must match the current required scope and exceed the original generation floor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures issuance_scope_current_rule(issued, floor, scope_matches, result)))]
pub fn issuance_scope_current(issued: u64, floor: u64, scope_matches: bool) -> bool {
    issued > floor && scope_matches
}

// Rule — Credential issuance may use only an executing operation of the admitted kind for the exact Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures issuance_operation_allowed_rule(admitted_sandbox, sandbox, admitted_kind, executing, result)))]
pub fn issuance_operation_allowed(
    admitted_sandbox: &str,
    sandbox: &str,
    admitted_kind: bool,
    executing: bool,
) -> bool {
    admitted_sandbox == sandbox && admitted_kind && executing
}

// Rule — Create and revive may issue only the next exact generation without an existing pending credential.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures issuance_generation_allowed_rule(pending, next, requested, result)))]
pub fn issuance_generation_allowed(pending: bool, next: Option<u64>, requested: u64) -> bool {
    !pending && next == Some(requested)
}

// Rule — A persisted result reconciles the mint only if its owner, source, authority, route and secret value all agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mint_result_matches_rule(observed_owner, owner, source, authority, route, material, result)))]
pub fn mint_result_matches(
    observed_owner: &str,
    owner: &str,
    source: bool,
    authority: bool,
    route: bool,
    material: bool,
) -> bool {
    observed_owner == owner && source && authority && route && material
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
