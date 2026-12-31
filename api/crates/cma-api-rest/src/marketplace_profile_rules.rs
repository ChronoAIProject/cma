//! Marketplace profile admission, trust and ordered reference validation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("marketplace_profile_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarketAdmission {
    Allowed,
    Disabled,
    StoreUnavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures market_admission_rule(observed, result)))]
pub fn market_admission<E>(observed: Result<bool, E>) -> MarketAdmission {
    match observed {
        Ok(true) => MarketAdmission::Allowed,
        Ok(false) => MarketAdmission::Disabled,
        Err(_) => MarketAdmission::StoreUnavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarketProfileKind {
    Agent,
    Workspace,
    Sandbox,
}

/// The marketplace route accepts only the three original plural collection names.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures market_kind_rule(value, result)))]
pub fn market_kind(value: &str) -> Option<MarketProfileKind> {
    if value == "agent-profiles" {
        Some(MarketProfileKind::Agent)
    } else if value == "workspace-profiles" {
        Some(MarketProfileKind::Workspace)
    } else if value == "sandbox-profiles" {
        Some(MarketProfileKind::Sandbox)
    } else {
        None
    }
}

/// Match kind, ID prefix and the corresponding reserved identifier together.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures market_locator_rule(value, id@, agent@, workspace@, sandbox@, result)))]
pub fn market_locator(
    value: &str,
    id: &[u8],
    agent: &[u8],
    workspace: &[u8],
    sandbox: &[u8],
) -> Option<MarketProfileKind> {
    let kind = market_kind(value)?;
    let valid = match kind {
        MarketProfileKind::Agent => {
            crate::agent_profile_rules::profile_revision_id(id, &[b'a', b'g', b'p', b'_'], agent)
        }
        MarketProfileKind::Workspace => crate::agent_profile_rules::profile_revision_id(
            id,
            &[b'w', b'k', b'p', b'_'],
            workspace,
        ),
        MarketProfileKind::Sandbox => {
            crate::agent_profile_rules::profile_revision_id(id, &[b's', b'b', b'p', b'_'], sandbox)
        }
    };
    if valid {
        Some(kind)
    } else {
        None
    }
}

/// Preserve the existing marketplace default and inclusive limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures market_limit_rule(requested, result)))]
pub fn market_limit(requested: Option<u16>) -> Option<u16> {
    match requested {
        None => Some(50),
        Some(limit) if limit >= 1 && limit <= 50 => Some(limit),
        Some(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForkRevision {
    Exact(u32),
    Latest,
    Refuse,
}

/// Zero must be refused, and absence requests the observed latest revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures market_fork_rule(requested, result)))]
pub fn market_fork(requested: Option<u32>) -> ForkRevision {
    match requested {
        Some(0) => ForkRevision::Refuse,
        Some(revision) => ForkRevision::Exact(revision),
        None => ForkRevision::Latest,
    }
}

/// A foreign Sandbox's commands/environment or a foreign nested Workspace's setup commands require confirmation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures market_trust_rule(owner, consumer, commands, environment, nested@, result)))]
pub fn market_trust(
    owner: &str,
    consumer: &str,
    commands: usize,
    environment: usize,
    nested: &[(&str, Option<usize>)],
) -> bool {
    if owner != consumer && (commands > 0 || environment > 0) {
        return true;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= nested.len(),
            forall|i:int| 0 <= i < index ==> !foreign_workspace_commands(#[trigger] nested@[i], consumer),
        decreases nested.len() - index
    ))]
    while index < nested.len() {
        let (nested_owner, setup_commands) = nested[index];
        if nested_owner != consumer && matches!(setup_commands, Some(count) if count > 0) {
            return true;
        }
        index += 1;
    }
    false
}

/// Find the first malformed identifier or zero revision in the received reference order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_reference_rule(references@, prefix@, reserved@, result)))]
pub fn profile_first_invalid_reference(
    references: &[(&[u8], u32)],
    prefix: &[u8],
    reserved: &[u8],
) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= references.len(),
            forall|i:int| 0 <= i < index ==> valid_profile_reference(#[trigger] references@[i], prefix@, reserved@),
        decreases references.len() - index
    ))]
    while index < references.len() {
        let (id, revision) = references[index];
        if !crate::agent_profile_rules::profile_revision_id(id, prefix, reserved) || revision == 0 {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReferencePath<'a> {
    Field(&'a str),
    Indexed(&'a str, usize),
}

/// Retain the exact reported field and append an index only when the store supplied one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reference_path_rule(field, index, result)))]
pub fn reference_path(field: &str, index: Option<usize>) -> ReferencePath<'_> {
    match index {
        Some(index) => ReferencePath::Indexed(field, index),
        None => ReferencePath::Field(field),
    }
}
