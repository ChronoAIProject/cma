use cma_runtime_wire::valid_home_identity;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_deployment_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetainedRoute {
    ObserveDigest,
    Exact,
    Historical,
    Refused,
}

/// Preserve the current request first, with historical fallback only when
/// it is permitted by the recorded contract.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures retained_request_route_rule(recorded, observed_contract, current_contract, digest, expected, route)))]
pub fn retained_request_route(
    recorded: Option<&str>, observed_contract: &str, current_contract: &str,
    digest: Option<&str>, expected: &str,
) -> RetainedRoute {
    let current = (observed_contract == "3" || observed_contract == current_contract)
        && match recorded {
            None => true,
            Some(recorded) => recorded == observed_contract,
        };
    if current {
        match digest {
            None => return RetainedRoute::ObserveDigest,
            Some(actual) if actual == expected => return RetainedRoute::Exact,
            Some(_) => {}
        }
    }
    match recorded {
        None => RetainedRoute::Historical,
        Some(recorded) if recorded == "3" => RetainedRoute::Historical,
        Some(_) => RetainedRoute::Refused,
    }
}

/// Validate the real retained generation, Home identity and both recorded
/// generation strings together before changing provider fields.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_upgrade_ready_rule(previous, next, volume_count, home, environment_generation, metadata_generation, valid)))]
pub fn retained_upgrade_ready(
    previous: u64, next: u64, volume_count: usize, home: Option<&str>,
    environment_generation: Option<&str>, metadata_generation: Option<&str>,
) -> bool {
    if next <= previous || volume_count == 0 {
        return false;
    }
    let Some(home) = home else { return false; };
    valid_home_identity(home)
        && match (environment_generation, metadata_generation) {
            (None, None) => true,
            (Some(environment), Some(metadata)) => environment == metadata,
            _ => false,
        }
}

/// A recorded image wins. Only a missing recorded image can borrow a release.
#[cfg_attr(verus_keep_ghost, verus_spec(chosen => ensures released_image_to_apply_rule(recorded, released, chosen)))]
pub fn released_image_to_apply<'a>(recorded: Option<&str>, released: Option<&'a str>) -> Option<&'a str> {
    match recorded {
        Some(_) => None,
        None => released,
    }
}

/// Select the original three retained policy representations in compatibility order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures historical_policy_order_rule(result)))]
pub fn historical_policy_order() -> [Option<&'static str>; 3] {
    [None, Some("false"), Some("true")]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JournalHomeMode {
    LegacySnapshot,
    NativeVctEmptyV1,
    NativeVctFullHomeV2,
}

/// Only a retained request with original native Home authority may mention the old journal flag.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retained_journal_home_rule(policy, home, allowed)))]
pub fn retained_journal_home_allowed(policy: Option<bool>, home: Option<(JournalHomeMode, bool)>) -> bool {
    if policy.is_none() {
        return true;
    }
    match home {
        Some((JournalHomeMode::NativeVctEmptyV1 | JournalHomeMode::NativeVctFullHomeV2, authority)) => authority,
        _ => false,
    }
}

/// Return the exact capability supplied by the selected provider, or refuse its absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_policy_capability_rule(capability, result)))]
pub fn retained_policy_capability<T>(capability: Option<T>) -> Result<T, ()> {
    match capability {
        Some(capability) => Ok(capability),
        None => Err(()),
    }
}


#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetainedPredecessorFacts<'a> {
    Current(Option<&'a str>),
    Historical { index: usize, digest: &'a str },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetainedPredecessorPlan {
    ReadCurrentDigest,
    ReturnCurrent,
    BeginHistory,
    ReturnHistorical,
    ContinueHistory,
    Refuse,
}

// Rule — Read the current digest first when eligible, and accept only the
// first exact digest encountered in the three original historical policies.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures retained_predecessor_selection_rule(recorded, observed_contract, current_contract, expected, facts, plan)))]
pub fn retained_predecessor_selection(
    recorded: Option<&str>, observed_contract: &str, current_contract: &str, expected: &str,
    facts: RetainedPredecessorFacts<'_>,
) -> RetainedPredecessorPlan {
    use RetainedPredecessorFacts::*;
    use RetainedPredecessorPlan::*;
    match facts {
        Current(actual) => match retained_request_route(recorded, observed_contract, current_contract, actual, expected) {
            RetainedRoute::ObserveDigest => ReadCurrentDigest,
            RetainedRoute::Exact => ReturnCurrent,
            RetainedRoute::Historical => BeginHistory,
            RetainedRoute::Refused => Refuse,
        },
        Historical { index, digest } => {
            if index >= 3 {
                Refuse
            } else if digest == expected {
                ReturnHistorical
            } else if index < 2 {
                ContinueHistory
            } else {
                Refuse
            }
        }
    }
}
