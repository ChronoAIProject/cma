use cma_types::{AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};
use serde::{Deserialize, Serialize};

use super::transfer_identity::{same_transfer_receipt, ProfileTransferReceipt};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("conversation_identity_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum BindingConversationState {
    Provisioning,
    Ready,
    Failed,
    Retiring,
    Retired,
}

/// A generation-scoped external identifier has exactly one durable Agent/Worktree
/// pair, even when admission is retried after an unknown store result.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct BindingConversation {
    pub binding_id: String,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub profile_transfer: Option<Box<ProfileTransferReceipt>>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "std::ops::Not::not")
    )]
    pub borrowed: bool,
    pub generation: u64,
    pub conversation_id: String,
    pub owner: SubjectId,
    pub sandbox_id: SandboxId,
    pub workspace_id: WorkspaceId,
    pub agent_id: AgentId,
    pub worktree_id: WorktreeId,
    pub state: BindingConversationState,
    pub created_at: String,
    pub updated_at: String,
    pub revision: u64,
}

impl PartialEq for BindingConversation {
    // formal: core — Compare the exact concrete records through same_binding_conversation.
    fn eq(&self, other: &Self) -> bool {
        same_binding_conversation(self, other)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_conversation_equality_rule(left, right, result)))]
pub fn same_binding_conversation(left: &BindingConversation, right: &BindingConversation) -> bool {
    left.binding_id.as_str() == right.binding_id.as_str()
        && left.borrowed == right.borrowed
        && left.generation == right.generation
        && left.conversation_id.as_str() == right.conversation_id.as_str()
        && left.owner.as_str() == right.owner.as_str()
        && left.sandbox_id.as_str() == right.sandbox_id.as_str()
        && left.workspace_id.as_str() == right.workspace_id.as_str()
        && left.agent_id.as_str() == right.agent_id.as_str()
        && left.worktree_id.as_str() == right.worktree_id.as_str()
        && matches!(
            (left.state, right.state),
            (
                BindingConversationState::Provisioning,
                BindingConversationState::Provisioning
            ) | (
                BindingConversationState::Ready,
                BindingConversationState::Ready
            ) | (
                BindingConversationState::Failed,
                BindingConversationState::Failed
            ) | (
                BindingConversationState::Retiring,
                BindingConversationState::Retiring
            ) | (
                BindingConversationState::Retired,
                BindingConversationState::Retired
            )
        )
        && left.created_at.as_str() == right.created_at.as_str()
        && left.updated_at.as_str() == right.updated_at.as_str()
        && left.revision == right.revision
        && match (&left.profile_transfer, &right.profile_transfer) {
            (None, None) => true,
            (Some(left), Some(right)) => same_transfer_receipt(left, right),
            _ => false,
        }
}

/// Scope the creation digest to the original binding generation and conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(material => ensures binding_creation_material_rule(conversation, material)))]
pub fn binding_creation_material(conversation: &BindingConversation) -> (&String, u64, &String) {
    (
        &conversation.binding_id,
        conversation.generation,
        &conversation.conversation_id,
    )
}

/// Prefix the digest emitted by the existing serializer with its binding namespace.
#[cfg_attr(verus_keep_ghost, verus_spec(key => ensures binding_creation_namespace_rule(digest, &key)))]
pub fn binding_creation_namespace(digest: &str) -> String {
    let mut key = "binding:".to_owned();
    key.push_str(digest);
    key
}
