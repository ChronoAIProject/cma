//! BSON selectors for retained turn-timeout publication.

use cma_sandbox_domain::status::SandboxStatus;
use layer2_core::sandbox::agent_io::{AdmittedAgentCommand, AgentResponseStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Bson, Document};

use crate::agent_commands::command_row_rules::command_exact_mirror_matches;

pub mod rules;
pub use rules::RECEIPT_FIELD;

/// Qualify the observed parent and encode the original same-revision fence.
// formal: core — Apply the exact owner and status gate, signed revision, and parent fence plan. | turn_timeout_publication::rules::parent_allows
pub fn parent_write(
    id: &str,
    revision: u64,
    expected_owner: &str,
    parent_owner: &str,
    status: SandboxStatus,
) -> Option<(Document, Document)> {
    if !rules::parent_allows(expected_owner, parent_owner, status.as_str()) {
        return None;
    }
    let revision = cma_kit_mongo::integer::signed_value(revision)?;
    let plan = rules::parent_fence(id, revision);
    Some((
        doc! {"_id": plan.id, "revision": plan.revision},
        doc! {"$inc": {(plan.counter): plan.increment}},
    ))
}

/// Read only the identity of a competing non-message command.
// formal: core — Render the exact Agent, excluded command, active statuses, and excluded kind. | turn_timeout_publication::rules::competing_commands
pub fn competing_command_read(agent: &str, command: &str) -> (Document, Document) {
    let plan = rules::competing_commands(agent, command);
    (
        doc! {
            "agent_id": plan.agent,
            "_id": {"$ne": plan.command},
            "status": {"$in": plan.statuses.to_vec()},
            (plan.kind_field): {"$ne": plan.excluded_kind},
        },
        doc! {"_id": 1},
    )
}

/// Write the original receipt after the dispatch and signed-width checks.
// formal: core — Encode the exact version, action, fingerprint, Agent and signed sequence from the receipt rule. | turn_timeout_publication::rules::receipt_fields
pub fn receipt_document(
    action: &str,
    fingerprint: &str,
    agent: &str,
    turn_sequence: Option<u64>,
) -> Result<Document, SandboxStoreError> {
    let sequence = turn_sequence.ok_or(SandboxStoreError::Conflict)?;
    let sequence = cma_kit_mongo::signed(sequence, "turn policy sequence")
        .map_err(SandboxStoreError::Corrupt)?;
    let fields = rules::receipt_fields(action, fingerprint, agent, sequence);
    Ok(doc! {
        "version": fields.version,
        "action_id": fields.action,
        "fingerprint": fields.fingerprint,
        "agent_id": fields.agent,
        "turn_sequence": fields.sequence,
    })
}

/// Require the complete stored receipt with its original BSON field types.
// formal: core — Match a stored document using the original BSON equality. | agent_commands::command_row_rules::command_exact_mirror_matches
pub fn receipt_matches(stored: &Bson, expected: &Document) -> bool {
    command_exact_mirror_matches(Some(expected), stored.as_document(), |left, right| {
        left == right
    })
}

/// Require the two settlement markers to be absent before publication.
// formal: core — Pass exact stored key presence to the command admission rule. | turn_timeout_publication::rules::command_open
pub fn command_row_open(command: &Document) -> bool {
    rules::command_open(
        command.contains_key(RECEIPT_FIELD),
        command.contains_key("channel_history_seal"),
    )
}

/// Install the original receipt under the settled command revision and absent receipt.
// formal: core — Apply the exact receipt write plan using the canonical signed revision. | turn_timeout_publication::rules::receipt_write
pub fn receipt_update(
    command: &str,
    revision: u64,
    receipt: Document,
) -> Option<(Document, Document)> {
    let revision = cma_kit_mongo::integer::signed_value(revision)?;
    let plan = rules::receipt_write(command, revision);
    Some((
        doc! {
            "_id": plan.command,
            "revision": plan.revision,
            (plan.receipt_field): {"$exists": plan.exists},
        },
        doc! {"$set": {(plan.receipt_field): receipt}},
    ))
}

/// Require the command row of the proof, unchanged and without a settlement marker.
// formal: core — Compare the decoded record of the row with the one of the proof and read the exact stored key presence. | turn_timeout_publication::rules::command_current
pub fn command_row_current(
    row: &Document,
    stored: &AdmittedAgentCommand,
    expected: &AdmittedAgentCommand,
) -> bool {
    rules::command_current(
        stored,
        expected,
        |stored, expected| stored == expected,
        row.contains_key(RECEIPT_FIELD),
        row.contains_key("channel_history_seal"),
    )
}

/// Require the exact retained receipt and then the failed command that it settled.
// formal: core — Match the stored receipt before the command status is decoded. | turn_timeout_publication::rules::receipt_confirmed
pub fn receipt_confirmed(
    stored: &Bson,
    expected: &Document,
    status: impl FnOnce() -> Option<AgentResponseStatus>,
) -> bool {
    rules::receipt_confirmed(receipt_matches(stored, expected), status)
}
