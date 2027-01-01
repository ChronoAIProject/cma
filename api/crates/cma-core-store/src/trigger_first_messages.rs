//! The permanent binding of a first message to its Agent and its command. Every proof of an execution reads it again.
use cma_kit_mongo::{majority_collection, record_bson};
use layer2_core::{
    resource_access::{ResourceOwner, ResourcePolicyFence, ResourcePolicyRecord},
    sandbox::{
        agent_io::{AdmissionIntegrity as _, TriggerFirstMessageBinding},
        store::SandboxStoreError,
        Agent, AgentCreationProvenance, Sandbox,
    },
    trigger_domain::{Launch, LaunchFirstMessageCommand, LaunchStoreError},
};
use mongodb::{
    bson::{deserialize_from_bson, doc, Document},
    options::IndexOptions,
    Collection, Database, IndexModel,
};

use crate::{
    agent_log_segments::writer_commit::rules::stored_exactly,
    sandbox_storage::{
        agent_records::TRIGGER_BINDING_FIELD,
        records::{read_record, require_version},
    },
    DOCUMENT_SCHEMA_VERSION,
};

pub mod attachment;
pub mod execution;
pub mod projection;
pub mod replay;
#[doc(hidden)]
pub mod rules;
use rules::{is_unbound, launch_command, policy_revision, BoundCommand, LaunchRefusal};

pub const COLLECTION: &str = "trigger_first_message_bindings";

/// The rows that prove a first message, and the readers of the application for them.
#[derive(Clone, Copy)]
pub struct BindingRows<'a> {
    pub database: &'a Database,
    pub commands: &'a Collection<Document>,
    pub provenance: &'a Collection<Document>,
    pub read_provenance: fn(&Document) -> Result<AgentCreationProvenance, SandboxStoreError>,
    pub read_launch: fn(&Document) -> Result<Launch, LaunchStoreError>,
    /// Compare the stored input receipt of a Launch with the Launch itself.
    pub require_input: fn(&Launch, Option<Document>) -> Result<(), LaunchStoreError>,
}

// formal: no decision — Open the collection of the bindings with majority reads and writes.
pub fn collection(database: &Database) -> Collection<Document> {
    majority_collection(database, COLLECTION)
}

// formal: blocked — Allow one binding for each Agent and for each command. | MongoDB index model | No choice here. Both indexes are unique and keep their stored names. | trigger_first_messages::an_agent_and_a_command_have_one_binding
pub fn indexes() -> [IndexModel; 2] {
    [
        ("agent_id", "trigger_first_unique_agent"),
        ("command_id", "trigger_first_unique_command"),
    ]
    .map(|(field, name)| {
        let options = IndexOptions::builder()
            .name(name.to_owned())
            .unique(true)
            .build();
        IndexModel::builder()
            .keys(doc! {field: 1_i32})
            .options(options)
            .build()
    })
}

#[doc(hidden)]
// formal: blocked — Encode a binding under its own key. | BSON and Serde | No choice here. The Agent and the command stand beside the record for the two indexes. | trigger_first_messages::a_binding_is_read_only_from_its_exact_row
pub fn binding_document(
    binding: &TriggerFirstMessageBinding,
) -> Result<Document, SandboxStoreError> {
    Ok(doc! {
        "_id": binding.document_key(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "agent_id": binding.agent_id().as_str(),
        "command_id": binding.receipt().envelope.command_id.as_str(),
        "record": record_bson(binding).map_err(SandboxStoreError::Corrupt)?,
    })
}

#[doc(hidden)]
// formal: core — Read a binding only from the exact row that it is written to. | BSON and Serde | An unreadable record is damage. A readable one is written again, and a row with another key, another index field or one field more is a conflict. | agent_log_segments::writer_commit::rules::stored_exactly
pub fn read_binding(document: &Document) -> Result<TriggerFirstMessageBinding, SandboxStoreError> {
    require_version(document).map_err(SandboxStoreError::Corrupt)?;
    let binding: TriggerFirstMessageBinding =
        read_record(document).map_err(SandboxStoreError::Corrupt)?;
    let written = binding_document(&binding)?;
    if !stored_exactly(Some(document), &written, <Document as PartialEq>::eq) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(binding)
}

// formal: blocked — Put the binding beside an Agent back on its first message. | BSON and the Layer 2 binding | An Agent without one stays as it is. A binding of another Agent is damage. | trigger_first_messages::an_agent_takes_back_only_its_own_binding
pub fn bind_first_message(document: &Document, agent: &mut Agent) -> Result<(), SandboxStoreError> {
    let Some(value) = document.get(TRIGGER_BINDING_FIELD) else {
        return Ok(());
    };
    let binding: TriggerFirstMessageBinding =
        deserialize_from_bson(value.clone()).map_err(corrupt)?;
    binding.require_agent(agent).map_err(corrupt)?;
    let message = agent.conversation.first_message.as_mut();
    message.ok_or(SandboxStoreError::Conflict)?.common_binding = Some(binding);
    Ok(())
}

// formal: core — Require that an Agent has no binding at all. | MongoDB driver | Read the stored binding by the Agent. | trigger_first_messages::rules::is_unbound
pub async fn require_unbound(database: &Database, agent: &Agent) -> Result<(), SandboxStoreError> {
    let stored = collection(database)
        .find_one(doc! {"agent_id": agent.id.as_str()})
        .await
        .map_err(unavailable)?;
    if is_unbound(stored.is_some(), named_binding(agent).is_some()) {
        Ok(())
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

// formal: core — Read the command of the first message of a Launch from its stored binding. | BSON and the Layer 2 binding | Compare the binding with the Launch and prove its receipt before the owner is read. | trigger_first_messages::rules::launch_command
pub fn require_launch_binding(
    launch: &Launch,
    stored: Option<&Document>,
) -> Result<Option<LaunchFirstMessageCommand>, SandboxStoreError> {
    let binding = stored.map(read_binding).transpose()?;
    if let Some(binding) = &binding {
        binding.require_launch(launch).map_err(corrupt)?;
        binding.receipt().validate_integrity().map_err(corrupt)?;
    }
    let owner = ResourceOwner::Person {
        subject: launch.owner.clone(),
    };
    let receipt = binding.as_ref().map(TriggerFirstMessageBinding::receipt);
    let bound = receipt.map(|receipt| BoundCommand {
        of_owner: receipt.envelope.owner == owner,
        has_response: receipt.response_id.is_some(),
    });
    launch_command(bound, launch.input_binding_sha256.is_some()).map_err(launch_refusal)?;
    Ok(receipt.and_then(|receipt| {
        Some(LaunchFirstMessageCommand {
            agent_id: receipt.envelope.agent_id.clone(),
            command_id: receipt.envelope.command_id.clone(),
            response_id: receipt.response_id.clone()?,
        })
    }))
}

#[doc(hidden)]
// formal: blocked — Name what is damaged about the command of a Launch. | Layer 2 store errors | Every refusal keeps its own stored text. | trigger_first_messages::a_launch_has_a_command_only_from_its_own_binding
pub fn launch_refusal(refusal: LaunchRefusal) -> SandboxStoreError {
    corrupt(match refusal {
        LaunchRefusal::Owner => "Trigger command owner differs",
        LaunchRefusal::Response => "Trigger command has no response",
        LaunchRefusal::Missing => "Launch command binding is missing",
    })
}

// formal: core — Name who owns a Sandbox, and the policy that its commands are admitted under. | Layer 2 resource policy | A Sandbox without a stored policy belongs to the person who owns it. | trigger_first_messages::rules::policy_revision
fn parent_policy(
    parent: &Sandbox,
    policy: Option<&ResourcePolicyRecord>,
) -> (ResourceOwner, ResourcePolicyFence) {
    let person = || ResourceOwner::Person {
        subject: parent.owner.clone(),
    };
    let owner = policy.map_or_else(person, |policy| policy.owner.clone());
    let fence = ResourcePolicyFence {
        sandbox_id: parent.id.clone(),
        sandbox_created_at: parent.created_at.clone(),
        policy_revision: policy_revision(policy.map(|policy| policy.revision)),
    };
    (owner, fence)
}

// formal: no decision — Read the binding that the first message of an Agent names.
fn named_binding(agent: &Agent) -> Option<&TriggerFirstMessageBinding> {
    let message = agent.conversation.first_message.as_ref()?;
    message.common_binding.as_ref()
}

// formal: no decision — Report damaged binding data with its own text.
fn corrupt(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}

// formal: no decision — Report a failed read with its own text.
fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
