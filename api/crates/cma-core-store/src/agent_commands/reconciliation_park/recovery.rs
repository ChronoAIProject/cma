//! Same-session inspection and release of an exact parked command.

use layer2_core::sandbox::{
    agent_io::{AdmittedAgentCommand, CommandLedgerError},
    store::SandboxStoreError,
    Agent,
};

use super::*;
use crate::agent_commands::records;

const UNAVAILABLE: &str = "command reconciliation park recovery unavailable";

impl CoreStore {
    // formal: open — Check the exact retained park, command and Agent before consuming the displayed retry token.
    pub async fn inspect_reconciliation_block_in_session(
        &self,
        id: &str,
        retry: Option<&str>,
        session: &mut ClientSession,
        read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
        validate_retained_cancel: fn(
            &Document,
            &AdmittedAgentCommand,
        ) -> Result<(), CommandLedgerError>,
    ) -> Result<serde_json::Value, &'static str> {
        let commands = self.command_rows();
        let agents = self.agents();
        let filter = doc! {"_id": id, "$expr": active()};
        let Some(row) = commands
            .find_one(filter)
            .session(&mut *session)
            .await
            .map_err(|_| UNAVAILABLE)?
        else {
            return Ok(if retry.is_some() {
                serde_json::json!({"requeued": false})
            } else {
                serde_json::Value::Null
            });
        };
        let marker = row.get_document(FIELD).map_err(|_| UNAVAILABLE)?;
        let mut receipt = serde_json::json!({
            "park_id": marker.get_str("id").map_err(|_| UNAVAILABLE)?,
            "reason": marker.get_str("reason").map_err(|_| UNAVAILABLE)?,
            "parked": marker.get_bool("parked").map_err(|_| UNAVAILABLE)?,
        });
        let without_authority = || {
            if retry.is_some() {
                serde_json::json!({"requeued": false})
            } else {
                receipt.clone()
            }
        };
        if !marker.get_bool("parked").map_err(|_| UNAVAILABLE)? {
            return Ok(without_authority());
        }
        let Ok(command) = records::read(&row) else {
            return Ok(without_authority());
        };
        if command.status.is_terminal() || validate_retained_cancel(&row, &command).is_err() {
            return Ok(without_authority());
        }
        let Some(agent_row) = agents
            .find_one(doc! {"_id": command.receipt.envelope.agent_id.as_str()})
            .session(&mut *session)
            .await
            .map_err(|_| UNAVAILABLE)?
        else {
            return Ok(without_authority());
        };
        let Ok(agent) = read_agent(&agent_row) else {
            return Ok(without_authority());
        };
        let identity = serde_json::to_vec(&(
            marker.get_str("id").map_err(|_| UNAVAILABLE)?,
            &command.receipt.envelope.command_id,
            command.revision,
            &command.work.dispatch,
            &agent.id,
            agent.revision,
            agent.conversation.runtime_generation,
        ))
        .map_err(|_| UNAVAILABLE)?;
        let token = format!("{:x}", Sha256::digest(identity));
        let Some(retry) = retry else {
            receipt["retry_token"] = token.into();
            return Ok(receipt);
        };
        if token != retry {
            return Ok(serde_json::json!({"requeued": false}));
        }
        // A concurrent Agent generation change, command settlement, or second retry
        // must conflict with this snapshot before it can consume the token.
        fence_dependency(&agents, &agent_row, &mut *session)
            .await
            .map_err(|_| UNAVAILABLE)?;
        let update = if let Some(original) = stop_response_recheck(&row) {
            doc! {"$set": {
                format!("{FIELD}.{STOP_RESPONSE_RECHECK}"): original.code(),
                format!("{FIELD}.parked"): false,
                format!("{FIELD}.retry_after"): Bson::Null,
            }}
        } else {
            doc! {"$unset": {FIELD: ""}}
        };
        let result = commands
            .update_one(exact(&row).map_err(|_| UNAVAILABLE)?, update)
            .session(session)
            .await
            .map_err(|_| UNAVAILABLE)?;
        Ok(serde_json::json!({"requeued": result.modified_count == 1}))
    }
}
