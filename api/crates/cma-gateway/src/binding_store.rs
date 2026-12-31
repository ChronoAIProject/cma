//! MongoDB reads for provider bindings and retained key history.
use crate::rules::binding_fence_rules::binding_fence_matched;
use crate::rules::binding_key_rules::{binding_conflict, unique_index};
use cma_kit_mongo::transactions::{is_duplicate_key, is_transient};
use layer2_core::sandbox::store::SandboxStoreError;

pub use crate::rules::binding_fence_rules::{
    binding_keep_alive, binding_reset_input, managed_tool_conversation_required, BindingKeepAlive,
    PendingBindingRecords,
    ToolAgentIdentity,
};

mod admission;
mod associations;
mod commands;
mod conversations;
mod document_read;
mod key_classification;
mod readback;
mod recovery;
mod recovery_error;
mod schema;
mod schema_assessment;
mod transaction_admission;

pub use associations::{
    association_page_filter, read_tool_agent_identity, tool_agent_identity_projection,
    tool_generation_agent_filter, tool_owner_agent_filter, BindingAssociationPage,
    OWNER_AGENT_ASSOCIATION_INDEX,
};
pub use commands::{binding_command_id, BindingFenceStore, FenceError};
pub use conversations::ConversationWriteContext;
pub use document_read::{read_binding_document, read_binding_record, read_conversation_record};
pub use key_classification::{
    require_history_barrier, BindingKeyHistory, BindingKeyReader, CurrentOrBarrier,
};
pub use readback::{
    binding_by_id, conversation_by_id, conversation_for_agent, conversation_page,
    PendingBindingPage,
};

// formal: core — Convert the verified startup index refusal to Layer 2 SandboxStoreError. | rules::binding_key_rules::unique_index
#[doc(hidden)]
pub fn require_unique_index(verified: bool) -> Result<(), SandboxStoreError> {
    index_check_result(unique_index(verified))
}

// formal: no decision — Carry the refusal text into the Layer 2 store error.
fn index_check_result(result: Result<(), &'static str>) -> Result<(), SandboxStoreError> {
    result.map_err(|reason| SandboxStoreError::Unavailable(reason.into()))
}

// formal: core — Use the Mongo Kit driver observations and preserve the conflict or original unavailable text. | rules::binding_key_rules::binding_conflict
#[doc(hidden)]
pub fn binding_driver_error(error: mongodb::error::Error) -> SandboxStoreError {
    let duplicate = is_duplicate_key(&error);
    let transient = !duplicate && is_transient(&error);
    if binding_conflict(duplicate, transient) {
        SandboxStoreError::Conflict
    } else {
        SandboxStoreError::Unavailable(error.to_string())
    }
}

/// Require the update to identify exactly one retained binding parent.
// formal: core — Map the verified matched-row check to the exact Layer 2 conflict. | rules::binding_fence_rules::binding_fence_matched
pub fn require_single_binding_match(matched: u64) -> Result<(), SandboxStoreError> {
    if binding_fence_matched(matched) {
        Ok(())
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

pub use recovery::{
    conflict as binding_recovery_conflict, preparation_matches_binding,
    preparation_parent_documents, RecoveryParents,
};
pub use recovery_error::BindingTransactionError;

pub use schema::BindingSafety;
pub use schema_assessment::{inspect_binding_schema, BindingSchemaAssessment, BindingSchemaFinding};
pub use transaction_admission::BindingTransactionAdmission;
