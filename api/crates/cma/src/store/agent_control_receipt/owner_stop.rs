//! Qualify and persist the receiver acknowledgement for a retained Agent Stop.

use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use cma_am_mongo_primitives::guarded::GuardedWriteError;
#[cfg(test)]
use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
};
use cma_core_store::sandbox_transactions::stop_receipt_rules::{
    stop_receipt_kept, StopOperation, StoppedRuntime,
};
use cma_core_store::sandbox_transactions::stop_settlement::{
    stop_effect_matches, StopAuthority, StopEffect, StopWriteOverflow,
};
use cma_core_store::sandbox_transactions::stop_settlement_query::{self, StopWriteIdentity};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{
    AgentRuntimeLineage, AgentStopReceipt, SandboxStore, SandboxStoreError,
};
use layer2_core::sandbox::{Agent, AgentStatus, AgentStopReason, Sandbox};
use layer3_adapter::wire::v4::{MutationProvenance, StopAgentResponse};
use mongodb::bson::{doc, Document};
use mongodb::options::ReadConcern;
use serde::{Deserialize, Serialize};

use crate::store::agent_control_transaction::restart::plan::read_rollback_stop_evidence;
use crate::store::sandbox_mongo::{record_bson, signed, MongoSandboxStore};

pub(in crate::store) const OWNER_STOP_ACKNOWLEDGEMENT: &str = "owner_stop_acknowledgement";

pub(in crate::store) fn matches_stop_effect(
    agent: &Agent,
    lease: &ActiveOpLease,
    provenance: &MutationProvenance,
    response: &StopAgentResponse,
) -> bool {
    let effect = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("stop_agent");
    stop_effect_matches(
        StopAuthority {
            sandbox: agent.sandbox_id.as_str(),
            workspace: agent.workspace_id.as_str(),
            origin_fence: lease.originating_fence(),
            write_fence: lease.op_fence,
            effect: effect.as_str(),
            agent: agent.id.as_str(),
        },
        StopEffect {
            sandbox: &provenance.runtime.sandbox_id,
            workspace: provenance.workspace_id.as_deref(),
            origin_fence: provenance.originating_fence,
            authority_fence: response.authority_fence,
            effect: &response.receipt.rt_op_id,
            slot: response.receipt.slot.as_str(),
            live_processes: response.receipt.live_processes,
        },
    )
}

pub(in crate::store) async fn observe_owner_stop_receipt(
    store: &MongoSandboxStore,
    agent: &Agent,
) -> Result<bool, SandboxStoreError> {
    let Some(acknowledgement) = store.read_owner_stop_acknowledgement(agent).await? else {
        return Ok(false);
    };
    let sandbox = store.get_sandbox(&agent.sandbox_id).await?;
    Ok(sandbox.is_some_and(|sandbox| {
        crate::sandbox::agent_process_proof::stop_matches_runtime(&acknowledgement.stop, &sandbox)
    }))
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OwnerStopAcknowledgement {
    pub stop: AgentStopReceipt,
    pub worktree_id: layer2_core::WorktreeId,
    pub conversation_id: String,
    receipt: DurableAgentControlReceipt,
}

impl OwnerStopAcknowledgement {
    // formal: core — Qualify the Stop receipt before retaining its original nonblank conversation. | fenced_timeout::control_helper_rules::stop_acknowledgement_step
    pub(crate) fn from_effect(
        agent: &Agent,
        lease: &ActiveOpLease,
        acknowledgement: &DurableAgentControlReceipt,
        completed_at: String,
    ) -> Result<Self, SandboxStoreError> {
        use cma_operation_runner::fenced_timeout::control_helper_rules::{
            stop_acknowledgement_step, StopAcknowledgementStep,
        };
        let stop = match acknowledgement {
            DurableAgentControlReceipt::Stop {
                provenance,
                response,
            } => Some((provenance, response)),
            _ => None,
        };
        let StopAcknowledgementStep::CheckReceipt((provenance, response)) =
            stop_acknowledgement_step(stop, None, None)
        else {
            return Err(SandboxStoreError::Conflict);
        };
        let runtime = &provenance.runtime;
        let kept = stop_receipt_kept(
            StopOperation {
                kind: lease.op_kind,
                phase: lease.phase,
            },
            StoppedRuntime {
                generation: runtime.generation,
                boot: &runtime.boot_id,
                home: &runtime.home_identity,
            },
            || matches_stop_effect(agent, lease, provenance, response),
            || layer2_core::seconds_from_rfc3339(&completed_at),
        );
        let StopAcknowledgementStep::ReadConversation =
            stop_acknowledgement_step(stop, Some(kept), None)
        else {
            return Err(SandboxStoreError::Conflict);
        };
        let conversation = agent
            .conversation
            .conversation_id
            .as_deref()
            .map(|id| (id, id.trim()));
        let StopAcknowledgementStep::Retain(conversation_id) =
            stop_acknowledgement_step(stop, Some(kept), Some(conversation))
        else {
            return Err(SandboxStoreError::Conflict);
        };
        Ok(Self {
            stop: AgentStopReceipt {
                agent_id: agent.id.clone(),
                workspace_id: agent.workspace_id.clone(),
                runtime: AgentRuntimeLineage {
                    sandbox_id: agent.sandbox_id.clone(),
                    generation: runtime.generation,
                    boot_id: runtime.boot_id.clone(),
                    home_identity: runtime.home_identity.clone(),
                },
                operation_id: lease.op_id.clone(),
                originating_fence: lease.originating_fence(),
                completed_at,
            },
            worktree_id: agent.worktree_id.clone(),
            conversation_id: conversation_id.to_owned(),
            receipt: acknowledgement.clone(),
        })
    }

    /// Add the receipt to the update that settles this operation under its live fence.
    pub(crate) fn settlement_fields(&self) -> Result<Document, SandboxStoreError> {
        let acknowledgement = record_bson(self).map_err(SandboxStoreError::Corrupt)?;
        Ok(doc! {(OWNER_STOP_ACKNOWLEDGEMENT): acknowledgement})
    }
}

impl MongoSandboxStore {
    /// Publish a Stop and its receipt in the caller's settlement transaction.
    /// The caller must fence the retained runtime and the owning parent records.
    #[cfg(test)]
    pub(crate) async fn publish_owner_stop_with_acknowledgement(
        &self,
        session: &mut mongodb::ClientSession,
        agent: &Agent,
        lease: &ActiveOpLease,
        acknowledgement: &DurableAgentControlReceipt,
        completed_at: String,
        mut fields: Document,
    ) -> Result<TransitionOutcome, GuardedWriteError> {
        let id = agent.id.as_str();
        match check_fence(&self.agents, session, id, lease.op_fence).await? {
            FenceCheck::StaleFence => return Ok(TransitionOutcome::StaleFence),
            FenceCheck::Superseded => return Ok(TransitionOutcome::Superseded),
            FenceCheck::Current => {}
        }
        if !matches!(fields.get_str("status"), Ok("stopped")) {
            return Err(GuardedWriteError::Invalid(
                "owner Stop must publish Stopped".into(),
            ));
        }
        if agent.requested_stop_reason != Some(AgentStopReason::Owner) {
            return Ok(TransitionOutcome::Superseded);
        }
        let terminal = fields.get("record").cloned().ok_or_else(|| {
            GuardedWriteError::Invalid("owner Stop Agent record is missing".into())
        })?;
        let stopped: Agent = mongodb::bson::deserialize_from_bson(terminal)
            .map_err(|error| GuardedWriteError::Invalid(error.to_string()))?;
        let stopped_revision = signed(stopped.revision, "stopped Agent revision")
            .map_err(GuardedWriteError::Invalid)?;
        if stopped.id != agent.id
            || stopped.owner != agent.owner
            || stopped.sandbox_id != agent.sandbox_id
            || stopped.workspace_id != agent.workspace_id
            || stopped.worktree_id != agent.worktree_id
            || stopped.conversation.conversation_id != agent.conversation.conversation_id
            || stopped.status != AgentStatus::Stopped
            || stopped.stop_reason != Some(AgentStopReason::Owner)
            || stopped.requested_stop_reason.is_some()
            || stopped.stopped_at.as_deref() != Some(completed_at.as_str())
            || agent.revision.checked_add(1) != Some(stopped.revision)
            || !matches!(fields.get_i64("revision"), Ok(revision) if revision == stopped_revision)
        {
            return Err(GuardedWriteError::Invalid(
                "owner Stop publication disagrees with the admitted Agent".into(),
            ));
        }
        if fields
            .keys()
            .any(|field| field == "op_lease" || field.starts_with("op_lease."))
        {
            return Err(GuardedWriteError::Invalid(
                "owner Stop must retain the admitted lease".into(),
            ));
        }
        let recorded =
            OwnerStopAcknowledgement::from_effect(agent, lease, acknowledgement, completed_at)
                .map_err(|error| GuardedWriteError::Invalid(error.to_string()))?;
        fields.extend(
            recorded
                .settlement_fields()
                .map_err(|error| GuardedWriteError::Invalid(error.to_string()))?,
        );
        transition_with_fence_where(
            &self.agents,
            session,
            id,
            lease.op_fence,
            "stopping",
            settlement_predicate(agent, lease)?,
            doc! {"$set": fields},
        )
        .await
    }

    pub(crate) async fn read_owner_stop_acknowledgement(
        &self,
        agent: &Agent,
    ) -> Result<Option<OwnerStopAcknowledgement>, SandboxStoreError> {
        let row = self.read_stop_snapshot(agent).await?;
        read_stop_evidence(&row, agent)
    }

    pub(crate) async fn read_restart_stop(
        &self,
        agent: &Agent,
        sandbox: &Sandbox,
    ) -> Result<Option<(OwnerStopAcknowledgement, Option<AgentRuntimeLineage>)>, SandboxStoreError>
    {
        let mut row = self.read_stop_snapshot(agent).await?;
        let Some(acknowledgement) = read_stop_evidence(&row, agent)? else {
            return Ok(None);
        };
        self.restore_rollback_closure(&mut row, agent, sandbox, &acknowledgement.stop, None)
            .await?;
        let runtime = super::super::agent_stop_runtime::qualify_restart_runtime(
            &row,
            agent,
            sandbox,
            &acknowledgement.stop,
        )?;
        Ok(Some((acknowledgement, runtime)))
    }

    async fn read_stop_snapshot(&self, agent: &Agent) -> Result<Document, SandboxStoreError> {
        let revision =
            signed(agent.revision, "owner Stop revision").map_err(SandboxStoreError::Corrupt)?;
        self.agents
            .find_one(doc! {"_id": agent.id.as_str(), "owner": agent.owner.as_str(), "revision": revision})
            .projection(doc! {
                (OWNER_STOP_ACKNOWLEDGEMENT): 1,
                (super::super::agent_stop_runtime::FIELD): 1,
                "op_lease": 1,
                "agent_restart_rollback_finality": 1,
                "agent_settled_operation": 1,
            })
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .ok_or(SandboxStoreError::Conflict)
    }
}

pub(in crate::store) fn read_stop_evidence(
    row: &Document,
    agent: &Agent,
) -> Result<Option<OwnerStopAcknowledgement>, SandboxStoreError> {
    if row.contains_key(OWNER_STOP_ACKNOWLEDGEMENT) {
        return read_owner_stop_acknowledgement(row, agent);
    }
    let Some((stop, receipt)) = read_rollback_stop_evidence(row, agent)? else {
        return Ok(None);
    };
    let conversation_id = agent
        .conversation
        .conversation_id
        .clone()
        .ok_or(SandboxStoreError::Conflict)?;
    Ok(Some(OwnerStopAcknowledgement {
        stop,
        worktree_id: agent.worktree_id.clone(),
        conversation_id,
        receipt,
    }))
}

pub(in crate::store) fn settlement_predicate(
    agent: &Agent,
    lease: &ActiveOpLease,
) -> Result<Document, GuardedWriteError> {
    stop_settlement_query::settlement_predicate(
        StopWriteIdentity {
            owner: agent.owner.as_str(),
            workspace: agent.workspace_id.as_str(),
            sandbox: agent.sandbox_id.as_str(),
            worktree: agent.worktree_id.as_str(),
        },
        agent.revision,
        lease,
    )
    .map_err(|overflow| {
        let field = match overflow {
            StopWriteOverflow::Revision => "owner Stop revision",
            StopWriteOverflow::OriginFence => "originating Stop fence",
        };
        GuardedWriteError::Invalid(format!("{field} exceeds the BSON integer range"))
    })
}

/// Qualify the Stop acknowledgement from the snapshot used for Restart admission.
pub(in crate::store) fn read_owner_stop_acknowledgement(
    row: &Document,
    agent: &Agent,
) -> Result<Option<OwnerStopAcknowledgement>, SandboxStoreError> {
    let Some(value) = row.get(OWNER_STOP_ACKNOWLEDGEMENT) else {
        return Ok(None);
    };
    let evidence: OwnerStopAcknowledgement = mongodb::bson::deserialize_from_bson(value.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let Some(raw_lease) = row.get("op_lease") else {
        return Err(SandboxStoreError::Conflict);
    };
    let lease: ActiveOpLease = mongodb::bson::deserialize_from_bson(raw_lease.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    if agent
        .requested_stop_reason
        .as_ref()
        .or(agent.stop_reason.as_ref())
        != Some(&AgentStopReason::Owner)
        || (agent.status == AgentStatus::Stopped
            && agent.stopped_at.as_deref() != Some(evidence.stop.completed_at.as_str()))
        || OwnerStopAcknowledgement::from_effect(
            agent,
            &lease,
            &evidence.receipt,
            evidence.stop.completed_at.clone(),
        )? != evidence
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(Some(evidence))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::agent_access_fixtures::{admission, sandbox, workspace};
    use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
    use layer3_adapter::wire::v4::{MutationProvenance, RuntimeIdentity, StopAgentReceipt};
    use layer3_adapter::wire::FencedReceipt;
    use layer3_adapter::AgentSlot;
    use mongodb::bson::serialize_to_bson;

    #[test]
    fn owner_stop_receipt_preserves_original_nonblank_conversation() {
        let sandbox = sandbox("receipt");
        let workspace = workspace(&sandbox, "receipt");
        let mut agent = admission(&workspace, "receipt")
            .materialize(&workspace)
            .unwrap()
            .agent;
        let lease = ActiveOpLease::successor(
            None,
            "stop".into(),
            MajorOpKind::StopAgent,
            "owner".into(),
            0,
        )
        .unwrap();
        let action = lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("stop_agent");
        let receipt = DurableAgentControlReceipt::Stop {
            provenance: MutationProvenance {
                originating_fence: lease.originating_fence(),
                runtime: RuntimeIdentity {
                    sandbox_id: agent.sandbox_id.to_string(),
                    generation: 7,
                    boot_id: "retained-boot".into(),
                    home_identity: "retained-home".into(),
                },
                workspace_id: Some(agent.workspace_id.to_string()),
            },
            response: FencedReceipt::new(
                lease.op_fence,
                StopAgentReceipt {
                    rt_op_id: action.to_string(),
                    slot: AgentSlot::new(agent.id.as_str()),
                    live_processes: 0,
                },
            ),
        };
        let completed = "2026-09-05T00:00:45Z";
        for invalid in [None, Some(""), Some("  ")] {
            agent.conversation.conversation_id = invalid.map(str::to_owned);
            assert!(matches!(
                OwnerStopAcknowledgement::from_effect(&agent, &lease, &receipt, completed.into()),
                Err(SandboxStoreError::Conflict)
            ));
        }
        agent.conversation.conversation_id = Some(" original ".into());
        let recorded =
            OwnerStopAcknowledgement::from_effect(&agent, &lease, &receipt, completed.into())
                .map_err(|error| error.to_string())
                .unwrap();
        assert_eq!(recorded.conversation_id, " original ");
        assert_eq!(recorded.stop.operation_id, lease.op_id);
        assert_eq!(recorded.stop.completed_at, completed);
        let DurableAgentControlReceipt::Stop { provenance, .. } = receipt else {
            unreachable!();
        };
        let restart = DurableAgentControlReceipt::Restart {
            provenance,
            response: FencedReceipt::new(
                lease.op_fence,
                layer3_adapter::wire::v4::RestartAgentReceipt {
                    rt_op_id: action.to_string(),
                    reopened: layer3_adapter::wire::v4::Reopened {
                        agent_id: AgentSlot::new(agent.id.as_str()),
                        conversation_id: layer3_adapter::ConversationId::new(
                            " original ".to_owned(),
                        ),
                    },
                },
            ),
        };
        assert!(matches!(
            OwnerStopAcknowledgement::from_effect(&agent, &lease, &restart, completed.into()),
            Err(SandboxStoreError::Conflict)
        ));
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at an isolated local replica set"]
    async fn persisted_restart_rollback_qualifies_a_subsequent_restart() {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        let client = mongodb::Client::with_uri_str(uri).await.unwrap();
        let database = client.database(&format!(
            "cma_restart_rollback_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let store = MongoSandboxStore::open(&client, database.name())
            .await
            .unwrap();
        let sandbox = sandbox("rollback-restart");
        let workspace = workspace(&sandbox, "rollback-restart");
        let mut agent = admission(&workspace, "rollback-restart")
            .materialize(&workspace)
            .unwrap()
            .agent;
        let completed_at = "2026-09-05T00:00:45Z";
        let conversation = "retained-conversation";
        agent.status = AgentStatus::Stopped;
        agent.stop_reason = Some(AgentStopReason::Owner);
        agent.stopped_at = Some(completed_at.into());
        agent.conversation.conversation_id = Some(conversation.into());
        agent.revision += 1;
        let completed_at_ms =
            i64::try_from(layer2_core::seconds_from_rfc3339(completed_at).unwrap() * 1000).unwrap();

        let mut lease = ActiveOpLease::successor(
            None,
            "first-restart".into(),
            MajorOpKind::RestartAgent,
            "first-member".into(),
            completed_at_ms - 46_000,
        )
        .unwrap()
        .take_over("rollback-member".into(), completed_at_ms - 500)
        .unwrap();
        lease.phase = OpExecPhase::FencingRollback;
        let write_fence = i64::try_from(lease.op_fence).unwrap();
        let origin = lease.originating_fence();
        let authority = lease.op_fence + 1;
        lease.op_fence = authority;
        agent.hydrate_operation_fence(authority);
        let action = lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("restart_rollback_stop");
        let runtime = RuntimeIdentity {
            sandbox_id: agent.sandbox_id.to_string(),
            generation: 4,
            boot_id: "retained-boot".into(),
            home_identity: "retained-home".into(),
        };
        let receipt = DurableAgentControlReceipt::Stop {
            provenance: MutationProvenance {
                originating_fence: origin,
                runtime: runtime.clone(),
                workspace_id: Some(agent.workspace_id.to_string()),
            },
            response: FencedReceipt::new(
                authority,
                StopAgentReceipt {
                    rt_op_id: action.to_string(),
                    slot: AgentSlot::new(agent.id.as_str()),
                    live_processes: 0,
                },
            ),
        };
        let revision = i64::try_from(agent.revision).unwrap();
        let target = doc! {"_id": agent.id.as_str()};
        let mut row = target.clone();
        row.extend(doc! {
            "owner": agent.owner.as_str(), "revision": revision, "status": "stopped",
            "op_lease": serialize_to_bson(&lease).unwrap(),
            "record": serialize_to_bson(&agent).unwrap(),
            "agent_settled_operation": {
                "operation_id": &lease.op_id, "op_fence": i64::try_from(authority).unwrap(),
                "observation_generation": revision,
            },
            "agent_restart_rollback_finality": {
                "reservation": {
                    "operation_id": &lease.op_id, "originating_fence": i64::try_from(origin).unwrap(),
                    "write_fence": write_fence, "authority_fence": i64::try_from(authority).unwrap(),
                    "action_key": action.as_str(),
                },
                "receipt": serialize_to_bson(&receipt).unwrap(),
                "conversation_id": conversation, "completed_at": completed_at,
            },
        });
        let mut missing = row.clone();
        missing.remove("agent_restart_rollback_finality");
        let mut wrong_fence = row.clone();
        wrong_fence
            .get_document_mut("agent_settled_operation")
            .unwrap()
            .insert("op_fence", write_fence);
        let mut malformed = row.clone();
        malformed.insert("agent_restart_rollback_finality", "malformed");
        store.agents.insert_one(missing.clone()).await.unwrap();
        assert!(store
            .read_owner_stop_acknowledgement(&agent)
            .await
            .unwrap()
            .is_none());
        assert!(read_rollback_stop_evidence(&missing, &agent)
            .unwrap()
            .is_none());
        store
            .agents
            .replace_one(target.clone(), wrong_fence.clone())
            .await
            .unwrap();
        assert!(matches!(
            store.read_owner_stop_acknowledgement(&agent).await,
            Err(SandboxStoreError::Conflict),
        ));
        assert!(matches!(
            read_rollback_stop_evidence(&wrong_fence, &agent),
            Err(SandboxStoreError::Conflict),
        ));
        store
            .agents
            .replace_one(target.clone(), malformed.clone())
            .await
            .unwrap();
        assert!(matches!(
            store.read_owner_stop_acknowledgement(&agent).await,
            Err(SandboxStoreError::Corrupt(_)),
        ));
        assert!(matches!(
            read_rollback_stop_evidence(&malformed, &agent),
            Err(SandboxStoreError::Corrupt(_)),
        ));
        store.agents.replace_one(target.clone(), row).await.unwrap();
        let stored = store.agents.find_one(target).await.unwrap().unwrap();
        let preflight = store.read_owner_stop_acknowledgement(&agent).await.unwrap();
        let admission = read_rollback_stop_evidence(&stored, &agent).unwrap();
        database.drop().await.unwrap();

        assert!(
            preflight.is_some() && admission.is_some(),
            "Restart qualification discarded persisted rollback finality (preflight: {}, admission: {})",
            preflight.is_some(),
            admission.is_some(),
        );
        let read = preflight.unwrap();
        assert!(admission == Some((read.stop.clone(), read.receipt.clone())));
        assert_eq!(read.stop.operation_id, lease.op_id);
        assert_eq!(read.stop.originating_fence, origin);
        assert_eq!(read.stop.completed_at, completed_at);
        assert_eq!(read.stop.agent_id, agent.id);
        assert_eq!(read.stop.workspace_id, agent.workspace_id);
        assert_eq!(read.stop.runtime.sandbox_id, agent.sandbox_id);
        assert_eq!(read.stop.runtime.generation, runtime.generation);
        assert_eq!(read.stop.runtime.boot_id, runtime.boot_id);
        assert_eq!(read.stop.runtime.home_identity, runtime.home_identity);
        assert_eq!(read.worktree_id, agent.worktree_id);
        assert_eq!(read.conversation_id, conversation);
    }
}
