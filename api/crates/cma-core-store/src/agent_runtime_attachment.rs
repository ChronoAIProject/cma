//! The receiver identity that is stored beside the conversation of an Agent. The snapshot that reads it stays with its caller.
use layer2_core::agent_ownership::OwnershipToken;
use layer2_core::sandbox::agent_io::AdmissionReceipt;
use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupReady, SandboxStoreError};
use layer2_core::sandbox::{Agent, RuntimeBinding, Sandbox, Worktree};
use layer3_adapter::wire::v4::MutationProvenance;
use mongodb::bson::{self, Bson, Document};
use rules::{
    AttachedRuntime, AttachmentNumbers, BoundRuntime, ClaimedStartup, OpenTarget,
    OpenedConversation, RepeatedValues, SettledStartup, StartupAgent, StartupReceipt, StoredStream,
};
use serde::{de::DeserializeOwned, Deserialize};
use uuid::Uuid;

pub mod rules;

pub const FIELD: &str = "runtime_attachment";

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeAttachment {
    version: i64,
    pub runtime_id: String,
    pub provision_generation: u64,
    pub boot_id: String,
    pub rt_op_id: String,
    pub authority_fence: u64,
    pub conversation_id: String,
    pub conversation_generation: u64,
    pub stream_id: Option<Uuid>,
}

impl RuntimeAttachment {
    // formal: core — Compare the runtime of a Sandbox with the attached one. | Layer 2 Sandbox | Borrow the names and the provisioning of both. | agent_runtime_attachment::rules::runtime_attached
    pub fn matches_runtime(&self, sandbox: &Sandbox) -> bool {
        let attached = AttachedRuntime {
            runtime: &self.runtime_id,
            provision: self.provision_generation,
            boot: &self.boot_id,
        };
        rules::runtime_attached(sandbox.runtime.as_ref().map(bound), &attached)
    }
}

// formal: blocked — Borrow the names and the provisioning of a bound runtime. | Layer 2 runtime binding and Rust String borrows | The two names are borrowed and the provisioning is copied. Decided by rules::runtime_attached. | runtime_attachment::a_runtime_is_compared_in_every_field
fn bound(runtime: &RuntimeBinding) -> BoundRuntime<'_> {
    BoundRuntime {
        runtime: &runtime.runtime_id,
        provision: runtime.provision_generation,
        boot: runtime.boot_id.as_deref(),
    }
}

impl<'a> From<Option<&'a Bson>> for StoredStream<'a> {
    // formal: blocked — Name the type of the stored stream field and borrow its text. | BSON value | The verifier does not see the value; the test stores every BSON type. | runtime_attachment::each_stored_type_is_read_as_its_stream
    fn from(field: Option<&'a Bson>) -> Self {
        match field {
            Some(Bson::Null) => Self::Null,
            Some(Bson::String(text)) => Self::Text(text),
            _ => Self::Other,
        }
    }
}

// formal: core — Compare a startup with the stored Agent, its settled lease and the receipt that proves its open. | Layer 2 startup types and BSON | Decode each part of the receipt; a part that cannot be decoded is corrupt. Also decided by rules::startup_agent, rules::startup_receiver, rules::startup_opened, rules::startup_settled, rules::receipt_matches and rules::target_matches. | agent_runtime_attachment::rules::startup_proved
pub fn matches_startup(
    row: &Document,
    owner: &OwnershipToken,
    agent: &Agent,
    attachment: &RuntimeAttachment,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
) -> Result<bool, SandboxStoreError> {
    let stored = StartupAgent {
        agent: agent.id.as_str(),
        owner: agent.owner.as_str(),
        created_at: &agent.created_at,
        fingerprint: &agent.creation_fingerprint,
        workspace: agent.workspace_id.as_str(),
        worktree: agent.worktree_id.as_str(),
        sandbox: agent.sandbox_id.as_str(),
    };
    let claimed = StartupAgent {
        agent: claim.agent.id.as_str(),
        owner: claim.agent.owner.as_str(),
        created_at: &claim.agent.created_at,
        fingerprint: &claim.agent.creation_fingerprint,
        workspace: claim.workspace.id.as_str(),
        worktree: claim.worktree.id.as_str(),
        sandbox: claim.sandbox.id.as_str(),
    };
    let attached = OpenedConversation {
        agent: agent.id.as_str(),
        operation: &attachment.rt_op_id,
        fence: attachment.authority_fence,
        conversation: &attachment.conversation_id,
        generation: attachment.conversation_generation,
    };
    let proved = OpenedConversation {
        agent: proof.agent_id.as_str(),
        operation: &proof.effect_key,
        fence: proof.authority_fence,
        conversation: &proof.conversation_id,
        generation: proof.runtime_generation,
    };
    let (epoch, member) = (claim.receiver_epoch, claim.lease.owner_member.as_str());
    if !rules::startup_agent(&stored, &claimed)
        || !rules::startup_receiver(epoch, member, owner.epoch, &owner.instance_id)
        || !rules::startup_opened(&attached, &proved)
        || !attachment.matches_runtime(&claim.sandbox)
    {
        return Ok(false);
    }
    let Ok(lease) = row.get_document("op_lease") else {
        return Ok(false);
    };
    let Ok(settled) = row.get_document("agent_settled_operation") else {
        return Ok(false);
    };
    let settled = SettledStartup {
        lease_fence: generation(lease, "op_fence"),
        lease_has_operation: lease.contains_key("op_id"),
        settled_fence: generation(settled, "op_fence"),
        settled_operation: settled.get_str("operation_id").ok(),
    };
    if !rules::startup_settled(&settled, claim.lease.op_fence, &claim.lease.op_id) {
        return Ok(false);
    }
    let Ok(witness) = row.get_document("startup_ready_receipt") else {
        return Ok(false);
    };
    let Some(home_identity) = claim
        .sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .and_then(|home| home.identity().ok())
    else {
        return Ok(false);
    };
    let provenance: MutationProvenance = stored_part(witness, "open_provenance")?;
    let worktree: Worktree = stored_part(witness, "worktree_source")?;
    let stored_proof: AgentStartupReady = stored_part(witness, "proof")?;
    let first_command: Option<AdmissionReceipt> = stored_value(witness, "first_command")?;
    let first_command_hold: Option<String> = stored_value(witness, "first_command_hold")?;
    let receipt = StartupReceipt {
        operation: witness.get_str("operation_id").ok(),
        member: witness.get_str("owner_member").ok(),
        epoch: generation(witness, "receiver_epoch"),
        fence: generation(witness, "originating_fence"),
        created_at: witness.get_str("agent_created_at").ok(),
        request: witness.get_str("open_request_sha256").ok(),
    };
    let fence = claim.lease.originating_fence();
    let claimed = ClaimedStartup {
        operation: &claim.lease.op_id,
        member: &owner.instance_id,
        epoch: owner.epoch,
        fence,
        created_at: &agent.created_at,
        request: &proof.open_request_sha256,
    };
    let sent = OpenTarget {
        fence: provenance.originating_fence,
        sandbox: &provenance.runtime.sandbox_id,
        generation: provenance.runtime.generation,
        boot: &provenance.runtime.boot_id,
        home: &provenance.runtime.home_identity,
        workspace: provenance.workspace_id.as_deref(),
    };
    let expected = OpenTarget {
        fence,
        sandbox: claim.sandbox.id.as_str(),
        generation: attachment.provision_generation,
        boot: &attachment.boot_id,
        home: &home_identity,
        workspace: Some(claim.workspace.id.as_str()),
    };
    let repeated = RepeatedValues {
        worktree: worktree == claim.worktree,
        first_command: first_command == claim.first_command,
        first_command_hold: first_command_hold == claim.first_command_hold,
        proof: stored_proof == *proof,
    };
    Ok(rules::startup_proved(
        rules::receipt_matches(&receipt, &claimed),
        rules::target_matches(&sent, &expected),
        repeated,
    ))
}

// formal: core — Read a stored generation or fence. | BSON | Take only a 64-bit number. | agent_runtime_attachment::rules::stored_generation
fn generation(row: &Document, key: &str) -> Option<u64> {
    rules::stored_generation(row.get_i64(key).ok())
}

// formal: blocked — Decode one document of the startup receipt. | BSON document decoder | A missing document and one that cannot be decoded are the same corruption. | runtime_attachment::a_settled_startup_is_proved_by_its_receipt
fn stored_part<T: DeserializeOwned>(row: &Document, key: &str) -> Result<T, SandboxStoreError> {
    let part = row.get_document(key).map_err(|_| invalid())?.clone();
    bson::deserialize_from_document(part).map_err(|_| invalid())
}

// formal: blocked — Decode one value of the startup receipt. | BSON value decoder | A missing value and one that cannot be decoded are the same corruption. | runtime_attachment::a_settled_startup_is_proved_by_its_receipt
fn stored_value<T: DeserializeOwned>(row: &Document, key: &str) -> Result<T, SandboxStoreError> {
    let value = row.get(key).ok_or_else(invalid)?.clone();
    bson::deserialize_from_bson(value).map_err(|_| invalid())
}

// formal: core — Read a stored runtime attachment. | BSON document decoder | Take the four numbers and the stream by their type and decode the rest without unknown fields. Also decided by rules::stream_field, rules::name_accepted and rules::hex_accepted. | agent_runtime_attachment::rules::numbers_accepted
pub fn decode(row: &Document) -> Result<RuntimeAttachment, SandboxStoreError> {
    let number = |key: &str| row.get_i64(key).ok();
    if !rules::numbers_accepted(&AttachmentNumbers {
        version: number("version"),
        provision_generation: number("provision_generation"),
        authority_fence: number("authority_fence"),
        conversation_generation: number("conversation_generation"),
    }) {
        return Err(invalid());
    }
    let stream_id = rules::stream_field(row.get("stream_id").into())
        .map_err(|()| invalid())?
        .map(parse_stream)
        .transpose()?;
    let mut fields = row.clone();
    fields.remove("stream_id");
    let mut attachment: RuntimeAttachment =
        bson::deserialize_from_document(fields).map_err(|_| invalid())?;
    attachment.stream_id = stream_id;
    if !named(&attachment.runtime_id)
        || !named(&attachment.conversation_id)
        || !rules::hex_accepted(attachment.boot_id.as_bytes(), 32)
        || !rules::hex_accepted(attachment.rt_op_id.as_bytes(), 64)
    {
        return Err(invalid());
    }
    Ok(attachment)
}

// formal: core — Check the name of a runtime or a conversation. | Unicode text | Measure the text and look for white space at its ends and for control characters. | agent_runtime_attachment::rules::name_accepted
fn named(value: &str) -> bool {
    let trimmed = value.trim() == value;
    rules::name_accepted(value.len(), trimmed, value.chars().any(char::is_control))
}

// formal: core — Read the identity of a stream. | UUID parser | Parse the text and compare it with the canonical one. | agent_runtime_attachment::rules::stream_accepted
pub fn parse_stream(stream: &str) -> Result<Uuid, SandboxStoreError> {
    match Uuid::parse_str(stream) {
        Ok(id) if rules::stream_accepted(id.as_u128(), id.to_string() == stream) => Ok(id),
        _ => Err(invalid()),
    }
}

// formal: blocked — Return the fixed corruption error of a stored attachment. | Layer 2 store error | The error has one fixed text. | runtime_attachment::runtime_attachment_rejects_bad_shape_and_stream
pub fn invalid() -> SandboxStoreError {
    SandboxStoreError::Corrupt("invalid persisted Agent runtime attachment".into())
}
