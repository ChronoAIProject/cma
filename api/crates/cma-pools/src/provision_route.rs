//! Which pool a Create takes, and what a failed step of its claim means.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::warm_pool::{WarmPoolMode, WarmPoolStatus};

#[cfg(verus_keep_ghost)]
include!("provision_route_spec.rs");

/// The part of a store error that decides how a Create goes on.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreFailure {
    NotWritable(WarmPoolStatus),
    /// Another operation holds the Sandbox or the pool.
    CustodyLost,
    Invalid(&'static str),
    Other,
}

/// The part of a provider error that decides what happens to an admitted claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdoptionFailure<'a> {
    IdentityConflict(&'a str),
    Rejected(&'a str),
    Other,
}

/// What the desired default pool of a lane has in common with the requested shape.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StagedDefault {
    pub same_shape: bool,
    pub same_pod_policy: bool,
}

/// What a Create does while no pool of its shape lives.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AbsentPoolRoute<C> {
    /// The default pool of the lane has this shape and is being set up.
    AwaitDefault,
    CreateCold(C),
    /// An earlier generation is retired and must not come back.
    AwaitReplacement,
    /// Take a pool that the cache shows, or none.
    UseCached,
}

/// What a Create does after its claim was refused.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimRefusal {
    Reroute,
    NotWritable(WarmPoolStatus),
    CustodyLost,
    Permanent(&'static str),
    Retry,
}

/// What happens to an admitted claim after the provider failed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailedAdoption<'a> {
    /// The claim can never finish; its cleanup starts and the Create ends with this text.
    CleanUp(&'a str),
    /// The claim and its cleanup guard stay for the next try.
    KeepClaim,
}

/// What a refused cold definition means.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColdRefusal {
    NextGeneration,
    Permanent(&'static str),
    Retry,
}

/// The cold pools through which a Create waits for its live pool.
/// Rule — Only a pool that is not active yet is awaited, and only where cold pools are configured.
#[cfg_attr(verus_keep_ghost, verus_spec(awaited => ensures awaited_cold_pool_rule(active, cold_pools, awaited)))]
pub fn awaited_cold_pool<C>(active: bool, cold_pools: Option<C>) -> Option<C> {
    if active {
        None
    } else {
        cold_pools
    }
}

/// Whether the lane may still wait for its first default pool.
/// Rule — A lane waits for its first default only while no record names one.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures awaits_first_default_rule(release, waits)))]
pub fn awaits_first_default(release: Option<Option<&str>>) -> bool {
    !matches!(release, Some(Some(_)))
}

/// The way of a Create whose shape has no live pool.
/// Rule — Wait for a default of the same shape and policy first, then create cold, and never bring a retired generation back.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures absent_pool_rule(staged, cold_pools, next_generation, route)))]
pub fn absent_pool_route<C>(
    staged: Option<StagedDefault>,
    cold_pools: Option<C>,
    next_generation: u64,
) -> AbsentPoolRoute<C> {
    if let Some(staged) = staged {
        if staged.same_shape && staged.same_pod_policy {
            return AbsentPoolRoute::AwaitDefault;
        }
    }
    match cold_pools {
        Some(cold_pools) => AbsentPoolRoute::CreateCold(cold_pools),
        None if next_generation > 0 => AbsentPoolRoute::AwaitReplacement,
        None => AbsentPoolRoute::UseCached,
    }
}

/// The next step after the store refused a claim in the attempt with this number, counted from zero.
/// Rule — Choose another pool only for a pool that takes no claims and only while an attempt is left. Lost custody ends the Create.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures claim_refusal_rule(failure, attempt, attempts, refusal)))]
pub fn claim_refusal(failure: StoreFailure, attempt: usize, attempts: usize) -> ClaimRefusal {
    match failure {
        StoreFailure::NotWritable(status) => {
            if attempts > 0 && attempt < attempts - 1 {
                ClaimRefusal::Reroute
            } else {
                ClaimRefusal::NotWritable(status)
            }
        }
        StoreFailure::CustodyLost => ClaimRefusal::CustodyLost,
        StoreFailure::Invalid(reason) => ClaimRefusal::Permanent(reason),
        StoreFailure::Other => ClaimRefusal::Retry,
    }
}

/// Whether an admitted claim is cleaned up after the provider failed.
/// `exhausted` and `refused` are the two refusals after which no Create request may follow.
/// Rule — Clean up only after another owner holds the identity or the right to create is closed. Keep the claim after any other failure.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures failed_adoption_rule(failure, exhausted, refused, end)))]
pub fn failed_adoption<'a>(
    failure: AdoptionFailure<'a>,
    exhausted: &str,
    refused: &str,
) -> FailedAdoption<'a> {
    match failure {
        AdoptionFailure::IdentityConflict(detail) => FailedAdoption::CleanUp(detail),
        AdoptionFailure::Rejected(detail) => {
            if detail == exhausted || detail == refused {
                FailedAdoption::CleanUp(detail)
            } else {
                FailedAdoption::KeepClaim
            }
        }
        AdoptionFailure::Other => FailedAdoption::KeepClaim,
    }
}

/// Whether an adopted claim is cleaned up after its detach was not confirmed.
/// Rule — Clean up only when custody was lost. An uncertain commit keeps the claim for a replay.
#[cfg_attr(verus_keep_ghost, verus_spec(cleans => ensures failed_detach_rule(failure, cleans)))]
pub fn failed_detach_cleans_up(failure: StoreFailure) -> bool {
    matches!(failure, StoreFailure::CustodyLost)
}

/// The next step after the store refused a cold definition.
/// Rule — Go on to the next generation only when this one takes no claims.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures cold_refusal_rule(failure, refusal)))]
pub fn cold_refusal(failure: StoreFailure) -> ColdRefusal {
    match failure {
        StoreFailure::NotWritable(_) => ColdRefusal::NextGeneration,
        StoreFailure::Invalid(reason) => ColdRefusal::Permanent(reason),
        StoreFailure::CustodyLost | StoreFailure::Other => ColdRefusal::Retry,
    }
}

/// The name under which the metrics count the chosen pool.
/// Rule — A cold pool that this Create waited for counts as created. Otherwise ready members decide, then the kind of the pool.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures pool_hit_label_rule(ready_replicas, mode, awaited, label)))]
pub fn pool_hit_label(ready_replicas: u32, mode: WarmPoolMode, awaited: bool) -> &'static str {
    let on_demand = matches!(mode, WarmPoolMode::OnDemandCold);
    if on_demand && awaited {
        "cold_pool_created"
    } else if ready_replicas > 0 {
        "warm_hit"
    } else if on_demand {
        "cold_pool_hit"
    } else {
        "warm_empty_cold_create"
    }
}
