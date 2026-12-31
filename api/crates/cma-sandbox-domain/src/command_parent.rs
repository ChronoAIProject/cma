//! Shared checks for admitting commands derived from a retained binding event.

use cma_types::resource_access::ResourceOwner;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("command_parent_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BindingCommandIdentity<'a> {
    pub provider_conversation: Option<&'a str>,
    pub authority_id: &'a str,
    pub grant_revision: Option<u64>,
    pub policy_revision: u64,
    pub has_replay_principal: bool,
    pub agent_id: &'a str,
    pub api_actor_without_delegation: Option<&'a str>,
    pub api_source: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BindingAdmission<'a> {
    pub provider_conversation: &'a str,
    pub binding_authority: &'a str,
    pub generation: u64,
    pub agent_id: &'a str,
    pub subject: &'a str,
}

// Rule — The command must belong to the active binding conversation with its exact authority and undelegated API actor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_command_rule(&expected, &command, expected_owner, command_owner, result)))]
pub fn binding_command_matches(
    expected: BindingAdmission<'_>,
    command: BindingCommandIdentity<'_>,
    expected_owner: &ResourceOwner,
    command_owner: &ResourceOwner,
) -> bool {
    let owner_matches = match (expected_owner, command_owner) {
        (
            ResourceOwner::Person { subject: expected },
            ResourceOwner::Person { subject: actual },
        )
        | (
            ResourceOwner::Organization { subject: expected },
            ResourceOwner::Organization { subject: actual },
        ) => actual.as_str() == expected.as_str(),
        _ => false,
    };
    (command.provider_conversation.is_none()
        || command.provider_conversation == Some(expected.provider_conversation))
        && expected.binding_authority == command.authority_id
        && command.grant_revision == Some(expected.generation)
        && command.policy_revision == 1
        && !command.has_replay_principal
        && expected.agent_id == command.agent_id
        && owner_matches
        && command.api_actor_without_delegation == Some(expected.subject)
        && command.api_source
}

/// A command without binding proof cannot claim the binding namespace or carry an external event.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures unbound_command_authority_rule(authority_id@, has_external_event, allowed)))]
pub fn unbound_command_authority_allowed(authority_id: &[u8], has_external_event: bool) -> bool {
    let prefix = [b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':'];
    !authority_id.starts_with(&prefix) && !has_external_event
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ExpectedCommandParent<'a> {
    pub command_id: &'a str,
    pub response_id: &'a str,
    pub fingerprint: &'a str,
    pub binding_generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedCommandParent<'a> {
    pub command_id: &'a str,
    pub response_id: Option<&'a str>,
    pub fingerprint: &'a str,
    pub grant_revision: Option<u64>,
    pub authority_id: &'a [u8],
    pub direct_event: bool,
    pub agent_id: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ContinuationChild<'a> {
    pub agent_id: &'a str,
    pub same_authorization: bool,
    pub same_owner: bool,
    pub same_actor: bool,
    pub api_source: bool,
    pub plain_append: bool,
}

// Rule — Only the exact direct binding receipt can authorize an append by the same actor to the same Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures continuation_parent_rule(&expected, &parent, &child, result)))]
pub fn continuation_parent_matches(
    expected: ExpectedCommandParent<'_>,
    parent: RetainedCommandParent<'_>,
    child: ContinuationChild<'_>,
) -> bool {
    let binding_prefix = [b'b', b'i', b'n', b'd', b'i', b'n', b'g', b':'];
    parent.direct_event
        && parent.command_id == expected.command_id
        && parent.response_id == Some(expected.response_id)
        && parent.fingerprint == expected.fingerprint
        && parent.grant_revision == Some(expected.binding_generation)
        && parent.authority_id.starts_with(&binding_prefix)
        && child.agent_id == parent.agent_id
        && child.same_authorization
        && child.same_owner
        && child.same_actor
        && child.api_source
        && child.plain_append
}
