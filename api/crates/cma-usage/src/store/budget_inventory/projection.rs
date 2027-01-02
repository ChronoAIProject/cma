use super::{Result, INVALID};
use crate::{
    budget_parent::TurnRecord,
    inventory_linkage::{inventory_linkage, AgentLink, AgentRead, ParentLink},
    inventory_snapshot_rules::{
        inventory_agent_source, inventory_decimal_number, InventoryAgentSource,
    },
};
use cma_sandbox_domain::status::AgentStatus;
use cma_types::{AgentId, SubjectId};
use mongodb::bson::Document;
use serde_json::{json, Value};

pub struct InventoryAgent {
    pub id: AgentId,
    pub owner: SubjectId,
    pub revision: u64,
    pub status: AgentStatus,
    pub active_turn: Option<u64>,
    pub runtime_generation: Option<u64>,
}

// formal: core — Apply the proved unsigned-number rule to each serde_json Number in the retained record. | inventory_snapshot_rules::inventory_decimal_number
pub fn exact_saved(saved: &TurnRecord) -> Result<Value> {
    let mut value = serde_json::to_value(saved).map_err(|_| INVALID)?;
    decimal(&mut value)?;
    Ok(value)
}

// formal: core — Traverse each serde_json container and preserve the proved exact unsigned value before decimal formatting. | inventory_snapshot_rules::inventory_decimal_number
fn decimal(value: &mut Value) -> Result<()> {
    match value {
        Value::Number(number) => {
            let units = inventory_decimal_number(number.as_u64()).map_err(|_| INVALID)?;
            *value = Value::String(units.to_string());
        }
        Value::Array(items) => {
            for item in items {
                decimal(item)?;
            }
        }
        Value::Object(fields) => {
            for item in fields.values_mut() {
                decimal(item)?;
            }
        }
        _ => {}
    }
    Ok(())
}

// formal: core — Pass the actual retained Agent and owner identifiers and the observed turn and generation to the proved linkage rule. | inventory_linkage::inventory_linkage
pub fn linkage(
    saved: &TurnRecord,
    document: Option<&Document>,
    quarantine_field: &str,
    decode_agent: fn(&Document) -> Option<InventoryAgent>,
) -> (&'static str, Value) {
    let mut decoded = None;
    let observed = match inventory_agent_source(
        document.is_some(),
        document.is_some_and(|row| row.contains_key(quarantine_field)),
    ) {
        InventoryAgentSource::Missing => AgentRead::Missing,
        InventoryAgentSource::Quarantined => AgentRead::Quarantined,
        InventoryAgentSource::Decode => match document.and_then(decode_agent) {
            Some(agent) => {
                let agent = decoded.insert(agent);
                AgentRead::Live(AgentLink {
                    agent: agent.id.as_str(),
                    owner: agent.owner.as_str(),
                    turn: agent.active_turn,
                    generation: agent.runtime_generation,
                })
            }
            None => AgentRead::Unreadable,
        },
    };
    let outcome = inventory_linkage(
        &ParentLink {
            agent: saved.agent_id.as_str(),
            owner: saved.owner.as_str(),
            turn: saved.turn_sequence,
            generation: saved.runtime_generation,
        },
        &observed,
    );
    let observation =
        decoded
            .filter(|_| outcome.includes_observation())
            .map_or(Value::Null, |agent| {
                json!({"revision": agent.revision.to_string(), "status": agent.status,
                "active_turn": agent.active_turn.map(|value| value.to_string()),
                "runtime_generation": agent.runtime_generation.map(|value| value.to_string())})
            });
    (outcome.tag(), observation)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_inventory_strings_keep_exact_unsigned_numbers_and_reject_other_numbers() {
        let mut value = json!({"nested": [u64::MAX, {"small": 1}, null, true, "2"]});
        decimal(&mut value).unwrap();
        assert_eq!(
            value,
            json!({"nested": ["18446744073709551615", {"small": "1"}, null, true, "2"]})
        );
        for mut corrupt in [json!(-1), json!(1.25)] {
            assert_eq!(decimal(&mut corrupt), Err(INVALID));
        }
    }
}
