//! Exact comparison of original retained Agent creation records.

use super::{AgentCreationOrigin, AgentCreationProvenance, AgentOrigin, ResourceActor, ResourceOwner};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("comparison_spec.rs");

// Rule — Match optional actor presence, the original actor kind and every retained identity field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_provenance_actor_rule(left, right, result)))]
pub fn same_optional_actor(left: Option<&ResourceActor>, right: Option<&ResourceActor>) -> bool {
    use ResourceActor::{Api, Channel, Human, Trigger};

    match (left, right) {
        (None, None) => true,
        (Some(Human { subject: left }), Some(Human { subject: right })) => {
            left.as_str() == right.as_str()
        }
        (
            Some(Api { subject: left, delegation_id: left_delegation }),
            Some(Api { subject: right, delegation_id: right_delegation }),
        ) => {
            left.as_str() == right.as_str()
                && match (left_delegation, right_delegation) {
                    (None, None) => true,
                    (Some(left), Some(right)) => left.as_str() == right.as_str(),
                    _ => false,
                }
        }
        (
            Some(Trigger { subject: left, launch_id: left_launch }),
            Some(Trigger { subject: right, launch_id: right_launch }),
        ) => left.as_str() == right.as_str() && left_launch.as_str() == right_launch.as_str(),
        (
            Some(Channel {
                bridge_id: left_bridge,
                grant_id: left_grant,
                platform: left_platform,
                chat_id: left_chat,
                sender_id: left_sender,
            }),
            Some(Channel {
                bridge_id: right_bridge,
                grant_id: right_grant,
                platform: right_platform,
                chat_id: right_chat,
                sender_id: right_sender,
            }),
        ) => {
            left_bridge.as_str() == right_bridge.as_str()
                && left_grant.as_str() == right_grant.as_str()
                && left_platform.as_str() == right_platform.as_str()
                && left_chat.as_str() == right_chat.as_str()
                && left_sender.as_str() == right_sender.as_str()
        }
        _ => false,
    }
}

// Rule — Match the original creation variant and all of its retained payload.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_creation_origin_rule(left, right, result)))]
pub fn same_creation_origin(left: &AgentCreationOrigin, right: &AgentCreationOrigin) -> bool {
    use AgentCreationOrigin::{ChannelBridge, LegacyUnknown, Manual, Trigger};

    match (left, right) {
        (Manual, Manual) | (LegacyUnknown, LegacyUnknown) => true,
        (
            Trigger { trigger_id: a, launch_id: b, launching_actor: actor },
            Trigger { trigger_id: x, launch_id: y, launching_actor: other },
        ) => {
            a.as_str() == x.as_str()
                && b.as_str() == y.as_str()
                && same_optional_actor(actor.as_ref(), other.as_ref())
        }
        (
            ChannelBridge { bridge_id: a, partition_id: b, generation: c, source_reference: d },
            ChannelBridge { bridge_id: x, partition_id: y, generation: z, source_reference: other },
        ) => a.as_str() == x.as_str() && b.as_str() == y.as_str()
            && c == z && d.as_str() == other.as_str(),
        _ => false,
    }
}

// Rule — Match the original provisioning variant and all of its retained payload.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_provisioning_origin_rule(left, right, result)))]
pub fn same_provisioning_origin(left: &AgentOrigin, right: &AgentOrigin) -> bool {
    use AgentOrigin::{Lifecycle, Manual, Trigger, WorkspaceProfile};

    match (left, right) {
        (Manual, Manual) => true,
        (Lifecycle { operation_id: a }, Lifecycle { operation_id: b }) => a.as_str() == b.as_str(),
        (WorkspaceProfile { index: a }, WorkspaceProfile { index: b }) => a == b,
        (Trigger { trigger_id: a, launch_id: b }, Trigger { trigger_id: x, launch_id: y }) => {
            a.as_str() == x.as_str() && b.as_str() == y.as_str()
        }
        _ => false,
    }
}

/// Compare the complete original creation record, including its typed owner and actors.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_agent_creation_provenance_rule(left, right, result)))]
pub fn same_agent_creation_provenance(
    left: &AgentCreationProvenance,
    right: &AgentCreationProvenance,
) -> bool {
    left.schema_version == right.schema_version
        && left.agent_id.as_str() == right.agent_id.as_str()
        && left.agent_created_at.as_str() == right.agent_created_at.as_str()
        && left.sandbox_id.as_str() == right.sandbox_id.as_str()
        && left.sandbox_created_at.as_str() == right.sandbox_created_at.as_str()
        && left.workspace_id.as_str() == right.workspace_id.as_str()
        && left.worktree_id.as_str() == right.worktree_id.as_str()
        && match (&left.owner, &right.owner) {
            (ResourceOwner::Person { subject: a }, ResourceOwner::Person { subject: b })
            | (ResourceOwner::Organization { subject: a }, ResourceOwner::Organization { subject: b }) => {
                a.as_str() == b.as_str()
            }
            _ => false,
        }
        && same_creation_origin(&left.creation_origin, &right.creation_origin)
        && same_optional_actor(left.created_by.as_ref(), right.created_by.as_ref())
        && same_provisioning_origin(&left.provisioning_origin, &right.provisioning_origin)
        && left.creation_fingerprint.as_str() == right.creation_fingerprint.as_str()
}
