//! Same-session inspection and release of an exact parked command.

use layer2_core::sandbox::{
    agent_io::{AdmittedAgentCommand, CommandLedgerError},
    store::SandboxStoreError,
    Agent,
};

use super::{
    retry_plan::{
        park_retry_action, park_retry_admitted, park_retry_identity, park_retry_without_authority,
        ParkRetryAction, ParkRetryEffect, ParkRetryEvidence, ParkRetryRead, ParkRetryUpdate,
    },
    write_plan::park_modified_once,
    *,
};
use crate::agent_commands::records;

const UNAVAILABLE: &str = "command reconciliation park recovery unavailable";

impl CoreStore {
    // formal: core — Check the retained park, command and Agent before consuming the displayed token. | MongoDB driver, Serde JSON and SHA-256 | Read through the active marker and cancellation gates, serialize the ordered retry identity and run the exact plan in the original session. park_retry_admitted joins the park with its retained cancellation. | agent_commands::reconciliation_park::retry_plan::park_retry_action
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
            return Ok(without_authority(retry, None));
        };
        let marker = row.get_document(FIELD).map_err(|_| UNAVAILABLE)?;
        let mut receipt = serde_json::json!({
            "park_id": marker.get_str("id").map_err(|_| UNAVAILABLE)?,
            "reason": marker.get_str("reason").map_err(|_| UNAVAILABLE)?,
            "parked": marker.get_bool("parked").map_err(|_| UNAVAILABLE)?,
        });
        let parked = marker.get_bool("parked").map_err(|_| UNAVAILABLE)?;
        if !parked {
            return Ok(without_authority(retry, Some(&receipt)));
        }
        let Ok(command) = records::read(&row) else {
            return Ok(without_authority(retry, Some(&receipt)));
        };
        if !park_retry_admitted(parked, command.status.is_terminal(), || {
            validate_retained_cancel(&row, &command)
        }) {
            return Ok(without_authority(retry, Some(&receipt)));
        }
        let Some(agent_row) = agents
            .find_one(doc! {"_id": command.receipt.envelope.agent_id.as_str()})
            .session(&mut *session)
            .await
            .map_err(|_| UNAVAILABLE)?
        else {
            return Ok(without_authority(retry, Some(&receipt)));
        };
        let Ok(agent) = read_agent(&agent_row) else {
            return Ok(without_authority(retry, Some(&receipt)));
        };
        let identity = serde_json::to_vec(&park_retry_identity(ParkRetryEvidence {
            marker: marker.get_str("id").map_err(|_| UNAVAILABLE)?,
            command: &command.receipt.envelope.command_id,
            command_revision: command.revision,
            dispatch: &command.work.dispatch,
            agent: &agent.id,
            agent_revision: agent.revision,
            runtime_generation: agent.conversation.runtime_generation,
        }))
        .map_err(|_| UNAVAILABLE)?;
        let token = format!("{:x}", Sha256::digest(identity));
        match park_retry_action(&token, retry, &agent_row, &row, stop_response_recheck(&row)) {
            ParkRetryAction::ShowToken(token) => {
                receipt["retry_token"] = token.into();
                Ok(receipt)
            }
            ParkRetryAction::Refuse => Ok(serde_json::json!({"requeued": false})),
            ParkRetryAction::Requeue { effects } => {
                let mut requeued = false;
                // A concurrent Agent generation change, command settlement or second
                // retry must conflict with this snapshot before consuming the token.
                for effect in effects {
                    match effect {
                        ParkRetryEffect::FenceAgent(agent) => {
                            fence_dependency(&agents, agent, &mut *session)
                                .await
                                .map_err(|_| UNAVAILABLE)?;
                        }
                        ParkRetryEffect::UpdateCommand { row, update } => {
                            let update = match update {
                                ParkRetryUpdate::RetainRecheck(reason) => doc! {"$set": {
                                    format!("{FIELD}.{STOP_RESPONSE_RECHECK}"): reason.code(),
                                    format!("{FIELD}.parked"): false,
                                    format!("{FIELD}.retry_after"): Bson::Null,
                                }},
                                ParkRetryUpdate::RemoveMarker => doc! {"$unset": {FIELD: ""}},
                            };
                            let result = commands
                                .update_one(exact(row).map_err(|_| UNAVAILABLE)?, update)
                                .session(&mut *session)
                                .await
                                .map_err(|_| UNAVAILABLE)?;
                            requeued = park_modified_once(result.modified_count);
                        }
                    }
                }
                Ok(serde_json::json!({"requeued": requeued}))
            }
        }
    }
}

// formal: core — Report the original inspection result without retry authority. | Serde JSON | Encode the original visible marker or false requeue for the request. | agent_commands::reconciliation_park::retry_plan::park_retry_without_authority
fn without_authority(
    retry: Option<&str>,
    receipt: Option<&serde_json::Value>,
) -> serde_json::Value {
    match park_retry_without_authority(retry, receipt) {
        ParkRetryRead::Missing => serde_json::Value::Null,
        ParkRetryRead::Display(receipt) => receipt.clone(),
        ParkRetryRead::Unchanged => serde_json::json!({"requeued": false}),
    }
}
