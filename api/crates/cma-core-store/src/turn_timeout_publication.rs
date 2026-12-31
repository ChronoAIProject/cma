//! BSON selectors for retained turn-timeout publication.

use cma_sandbox_domain::status::SandboxStatus;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Bson, Document};

use crate::agent_commands::command_row_rules::command_exact_mirror_matches;

pub mod rules;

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
