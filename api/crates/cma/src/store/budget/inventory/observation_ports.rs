use cma_usage::budget_inventory::InventoryAgent;
use mongodb::bson::Document;

use crate::store::agents::read_agent;

// formal: blocked — Use MongoDB BSON and the existing Layer 2 conversation decoder before the Usage inventory_linkage rule consumes these observed fields. | linkage_preserves_missing_conflicting_and_generation_evidence
pub(super) fn decode_agent(document: &Document) -> Option<InventoryAgent> {
    let agent = read_agent(document).ok()?;
    agent.validate_conversation().ok()?;
    Some(InventoryAgent {
        id: agent.id,
        owner: agent.owner,
        revision: agent.revision,
        status: agent.status,
        active_turn: agent.conversation.active_turn,
        runtime_generation: agent.conversation.runtime_generation,
    })
}

#[cfg(test)]
pub(super) use cma_usage::budget_inventory::exact_saved;

#[cfg(test)]
pub(super) fn linkage(
    saved: &super::super::TurnRecord,
    document: Option<&Document>,
) -> (&'static str, serde_json::Value) {
    cma_usage::budget_inventory::linkage(
        saved,
        document,
        crate::store::agent_log_integrity::QUARANTINE_FIELD,
        decode_agent,
    )
}
