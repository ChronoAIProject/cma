use cma_conversation_types::sandbox::agent_io::AgentAuthorizationRevision;
use cma_conversation_types::sandbox::AgentOperationKind;
use cma_types::resource_access::{CredentialSource, ResourceActor, ResourceOwner};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receipt_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ControlReceiptWindow<R> {
    CredentialExpired,
    DeadlineElapsed,
    InTime(R),
}

// Rule — Credential expiry wins over the shared deadline and a completed read is released only before both.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures control_receipt_window_rule(credential_left, read_left, &read, &answer)))]
pub fn control_receipt_window<R, Timeout>(
    credential_left: Option<u128>,
    read_left: u128,
    read: Result<R, Timeout>,
) -> ControlReceiptWindow<R> {
    if credential_left == Some(0) {
        return ControlReceiptWindow::CredentialExpired;
    }
    if read_left == 0 {
        return ControlReceiptWindow::DeadlineElapsed;
    }
    match read {
        Ok(read) => ControlReceiptWindow::InTime(read),
        Err(_) => ControlReceiptWindow::DeadlineElapsed,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ControlReceiptCredential {
    Refused,
    ResourceFirst,
    AuthorityFirst,
}

// Rule — Only an Interrupt names a targeted cancellation receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures control_receipt_command_rule(command, allowed)))]
pub fn control_receipt_command(command: AgentOperationKind) -> bool {
    matches!(command, AgentOperationKind::Interrupt)
}

// Rule — Refuse unbound receipt credentials and recheck an independent credential after the resource.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures control_receipt_credential_rule(principal_valid, actor, credential, plan)))]
pub fn control_receipt_credential<Time>(
    principal_valid: bool,
    actor: &ResourceActor,
    credential: &CredentialSource<Time>,
) -> ControlReceiptCredential {
    if !crate::queued_cancellation_read_rules::queued_cancellation_caller(principal_valid, actor) {
        return ControlReceiptCredential::Refused;
    }
    match credential {
        CredentialSource::Binding
        | CredentialSource::IdentityProxy { .. }
        | CredentialSource::RequestBoundRead { .. } => ControlReceiptCredential::Refused,
        CredentialSource::Independent { .. } => ControlReceiptCredential::ResourceFirst,
        _ => ControlReceiptCredential::AuthorityFirst,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ControlReceiptKey<'a> {
    pub scope: &'a str,
    pub digest: &'a str,
}

// Rule — A retained receipt must name the exact request scope and its complete key digest.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures control_receipt_key_rule(&stored, &request, same)))]
pub fn control_receipt_key(stored: ControlReceiptKey<'_>, request: ControlReceiptKey<'_>) -> bool {
    stored.scope == request.scope && stored.digest == request.digest
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ControlReceiptIdentity<'a> {
    pub owner: &'a ResourceOwner,
    pub actor: &'a ResourceActor,
    pub agent: &'a str,
    pub created: &'a str,
}

// Rule — A receipt remains private to the original owner, actor, Agent and incarnation.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures control_receipt_identity_rule(&stored, &request, same),
))]
pub fn control_receipt_identity(stored: ControlReceiptIdentity<'_>, request: ControlReceiptIdentity<'_>) -> bool {
    if !crate::command_status_rules::command_status_owner(stored.owner, request.owner) {
        return false;
    }
    let actor_matches = match (stored.actor, request.actor) {
        (ResourceActor::Human { subject: left }, ResourceActor::Human { subject: right }) =>
            left.as_str() == right.as_str(),
        (
            ResourceActor::Api { subject: left, delegation_id: left_grant },
            ResourceActor::Api { subject: right, delegation_id: right_grant },
        ) => left.as_str() == right.as_str() && match (left_grant, right_grant) {
            (Some(left), Some(right)) => left.as_str() == right.as_str(),
            (None, None) => true,
            _ => false,
        },
        (
            ResourceActor::Trigger { subject: left, launch_id: left_launch },
            ResourceActor::Trigger { subject: right, launch_id: right_launch },
        ) => left.as_str() == right.as_str() && left_launch.as_str() == right_launch.as_str(),
        (
            ResourceActor::Channel {
                bridge_id: stored_bridge, grant_id: stored_grant, platform: stored_platform,
                chat_id: stored_chat, sender_id: stored_sender,
            },
            ResourceActor::Channel {
                bridge_id: requested_bridge, grant_id: requested_grant, platform: requested_platform,
                chat_id: requested_chat, sender_id: requested_sender,
            },
        ) => stored_bridge.as_str() == requested_bridge.as_str()
            && stored_grant.as_str() == requested_grant.as_str()
            && stored_platform.as_str() == requested_platform.as_str()
            && stored_chat.as_str() == requested_chat.as_str()
            && stored_sender.as_str() == requested_sender.as_str(),
        _ => false,
    };
    actor_matches && stored.agent == request.agent && stored.created == request.created
}

// Rule — Releasing a receipt requires the same complete authority revision and replay principal.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures control_receipt_authority_rule(stored, current, same)))]
pub fn control_receipt_authority(
    stored: &AgentAuthorizationRevision,
    current: &AgentAuthorizationRevision,
) -> bool {
    stored.authority_id.as_str() == current.authority_id.as_str()
        && stored.policy_revision == current.policy_revision
        && stored.grant_revision == current.grant_revision
        && match (&stored.replay_principal, &current.replay_principal) {
            (Some(stored), Some(current)) => stored.as_str() == current.as_str(),
            (None, None) => true,
            _ => false,
        }
}
