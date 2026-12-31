//! BSON selectors for retained turn-timeout publication.

use cma_sandbox_domain::status::SandboxStatus;
use mongodb::bson::{doc, Document};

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
