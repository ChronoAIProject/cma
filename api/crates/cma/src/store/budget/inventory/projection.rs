use super::{Result, Value, INVALID};
use crate::store::{agent_log_integrity::QUARANTINE_FIELD, agents::read_agent};
use cma_usage::inventory_linkage::{inventory_linkage, AgentLink, AgentRead, ParentLink};
use mongodb::bson::Document;
use serde_json::json;

pub(super) fn exact_saved(saved: &super::super::TurnRecord) -> Result<Value> {
    fn decimal(value: &mut Value) -> Result<()> {
        match value {
            Value::Number(number) => {
                *value = Value::String(number.as_u64().ok_or(INVALID)?.to_string())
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
    let mut value = serde_json::to_value(saved).map_err(|_| INVALID)?;
    decimal(&mut value)?;
    Ok(value)
}

pub(super) fn linkage(
    saved: &super::super::TurnRecord,
    document: Option<&Document>,
) -> (&'static str, Value) {
    let mut decoded = None;
    let observed = match document {
        None => AgentRead::Missing,
        Some(document) if document.contains_key(QUARANTINE_FIELD) => AgentRead::Quarantined,
        Some(document) => match read_agent(document) {
            Ok(agent) if agent.validate_conversation().is_ok() => {
                let agent = decoded.insert(agent);
                AgentRead::Live(AgentLink {
                    agent: agent.id.as_str(),
                    owner: agent.owner.as_str(),
                    turn: agent.conversation.active_turn,
                    generation: agent.conversation.runtime_generation,
                })
            }
            _ => AgentRead::Unreadable,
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
    let observation = decoded
        .filter(|_| outcome.includes_observation())
        .map_or(Value::Null, |agent| {
            json!({"revision": agent.revision.to_string(), "status": agent.status,
                "active_turn": agent.conversation.active_turn.map(|value| value.to_string()),
                "runtime_generation": agent.conversation.runtime_generation.map(|value| value.to_string())})
        });
    (outcome.tag(), observation)
}
