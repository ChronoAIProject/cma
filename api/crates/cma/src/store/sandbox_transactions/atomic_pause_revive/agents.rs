use crate::store::sandbox_mongo::{signed, MongoSandboxStore};
use crate::store::sandbox_transactions::ApplyError;
use cma_am_mongo_primitives::guarded::{preempt_with_fence, PreemptionOutcome, TransitionOutcome};
use cma_am_mongo_primitives::guarded_update;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::ClientSession;

use super::{conflict, corrupt, guarded_error, RetainedAgentPublication};

impl MongoSandboxStore {
    pub(super) async fn retained_agents_in_scope(
        &self,
        scope: &mut crate::store::agent_log_segments::transaction_scope::TransactionScope<'_>,
        filter: Document,
    ) -> Result<Vec<Document>, ApplyError> {
        use layer2_core::sandbox::store::MAX_SANDBOX_LIFECYCLE_AGENTS;

        let rows = scope
            .find_page(
                &self.agents,
                filter.clone(),
                doc! {"_id": 1},
                MAX_SANDBOX_LIFECYCLE_AGENTS as u32,
            )
            .await
            .map_err(ApplyError::Driver)?;
        if rows.len() < MAX_SANDBOX_LIFECYCLE_AGENTS {
            return Ok(rows);
        }
        let last_id = rows[MAX_SANDBOX_LIFECYCLE_AGENTS - 1]
            .get_str("_id")
            .map_err(|error| corrupt(error.to_string()))?;
        let overflow = scope
            .find_projected(
                &self.agents,
                doc! {"$and": [filter, doc! {"_id": {"$gt": last_id}}]},
                doc! {"_id": 1},
            )
            .await
            .map_err(ApplyError::Driver)?;
        if overflow.is_some() {
            return Err(corrupt(
                "too many Agents for a retained Sandbox operation".into(),
            ));
        }
        Ok(rows)
    }

    pub(in crate::store) async fn publish_retained_agent_in_scope(
        &self,
        scope: &mut crate::store::agent_log_segments::transaction_scope::TransactionScope<'_>,
        lease: &ActiveOpLease,
        current: &layer2_core::sandbox::Agent,
        change: &layer2_core::sandbox::store::SandboxLifecycleAgentMutation,
        at: &str,
        publication: RetainedAgentPublication<'_>,
    ) -> Result<(), ApplyError> {
        use crate::store::agent_log_integrity::{AppendCapacity, TransactionLogError};
        use crate::store::agent_log_segments::{
            publication::{request_digest, result_digest, PublicationIdentity},
            writer_commit::{publish_existing, AggregateUpdate, PublicationInput},
        };
        use crate::store::agents::{agent_replacement_fields, read_agent};
        use layer2_core::sandbox::AgentLogEntry;

        let row = scope
            .find_one(&self.agents, doc! { "_id": current.id.as_str() })
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(conflict)?;
        if read_agent(&row).map_err(ApplyError::Domain)? != *current
            || change.expected_revision != current.revision
        {
            return Err(conflict());
        }
        let child_fence = row
            .get_document("op_lease")
            .ok()
            .and_then(|lease| lease.get("op_fence"));
        if !matches!(publication, RetainedAgentPublication::PauseAdmission)
            && child_fence
                .filter(|fence| {
                    matches!(fence,
                        Bson::Int32(value) if *value > 0
                    ) || matches!(fence, Bson::Int64(value) if *value > 0)
                })
                .is_none()
        {
            return Err(conflict());
        }
        let after = &change.agent;
        let logs = change
            .logs
            .iter()
            .enumerate()
            .map(|(index, kind)| {
                let seq = current
                    .conversation
                    .last_seq
                    .checked_add(index as u64 + 1)
                    .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
                Ok(AgentLogEntry {
                    agent_id: current.id.clone(),
                    seq,
                    appended_at: at.to_owned(),
                    kind: kind.clone(),
                })
            })
            .collect::<Result<Vec<_>, ApplyError>>()?;
        let mut fields = agent_replacement_fields(after).map_err(ApplyError::Domain)?;
        let (fingerprint, result) = match publication.attachment() {
            Some(attachment) => {
                if let Some(attachment) = attachment {
                    fields.insert("runtime_attachment", attachment.clone());
                }
                (
                    request_digest(&(current, after, &logs, attachment)),
                    result_digest(&(after, attachment)),
                )
            }
            None => (
                request_digest(&(current, after, &logs)),
                result_digest(after),
            ),
        };
        let operation = PublicationIdentity {
            key: lease
                .effect_keys(current.id.as_str())
                .supervisor_operation_key(publication.effect())
                .to_string(),
            fingerprint: fingerprint.map_err(ApplyError::Domain)?,
            appended_at: at.to_owned(),
        };
        crate::store::agent_conversation_store::carry_checkpoint_fields(
            &row,
            current,
            after,
            &mut fields,
        )
        .map_err(ApplyError::Domain)?;
        let child_fence = child_fence.cloned().unwrap_or(Bson::Null);
        let identity = doc! {
            "_id": current.id.as_str(),
            "sandbox_id": current.sandbox_id.as_str(),
            "owner": current.owner.as_str(),
            "op_lease.op_fence": child_fence,
        };
        let mut filter = identity.clone();
        filter.insert(
            "revision",
            signed(current.revision, "Agent revision").map_err(corrupt)?,
        );
        filter.insert("status", current.status.name());
        publish_existing(
            self,
            scope,
            PublicationInput {
                operation: &operation,
                current,
                next: after,
                logs: &logs,
                capacity: AppendCapacity::StopOrFailure,
                result_digest: result.map_err(ApplyError::Domain)?,
            },
            AggregateUpdate { filter, fields },
        )
        .await
        .map_err(|error| match error {
            TransactionLogError::Domain(error) => ApplyError::Domain(error),
            TransactionLogError::Driver(error) => ApplyError::Driver(error),
        })?;
        if publication.attachment() == Some(None) {
            let mut filter = identity;
            filter.insert(
                "revision",
                signed(after.revision, "Agent revision").map_err(corrupt)?,
            );
            filter.insert("status", after.status.name());
            let result = scope
                .update_one(
                    &self.agents,
                    filter,
                    doc! {"$unset": {"runtime_attachment": ""}},
                )
                .await
                .map_err(ApplyError::Driver)?;
            if result.matched_count != 1 {
                return Err(conflict());
            }
        }
        Ok(())
    }

    pub(in crate::store) async fn publish_legacy_retained_agent(
        &self,
        session: &mut ClientSession,
        row: &Document,
        current: &layer2_core::sandbox::Agent,
        change: &layer2_core::sandbox::store::SandboxLifecycleAgentMutation,
        at: &str,
        publication: RetainedAgentPublication<'_>,
    ) -> Result<(), ApplyError> {
        use crate::store::agent_log::scan_complete_log_with_session;
        use crate::store::agent_log_integrity::{
            audit_checkpoint, prepare_append, AppendCapacity, TransactionLogError,
        };
        use crate::store::agent_log_telemetry::ScanCaller;
        use crate::store::agents::{agent_replacement_fields, read_agent};
        use layer2_core::sandbox::AgentLogEntry;

        if read_agent(row).map_err(ApplyError::Domain)? != *current
            || change.expected_revision != current.revision
        {
            return Err(conflict());
        }
        let fence = row
            .get_document("op_lease")
            .ok()
            .and_then(|lease| lease.get("op_fence"))
            .and_then(|value| match value {
                Bson::Int32(fence) => u64::try_from(*fence).ok(),
                Bson::Int64(fence) => u64::try_from(*fence).ok(),
                _ => None,
            })
            .filter(|fence| *fence > 0)
            .ok_or_else(conflict)?;
        let map_log = |error| match error {
            TransactionLogError::Domain(error) => ApplyError::Domain(error),
            TransactionLogError::Driver(error) => ApplyError::Driver(error),
        };
        let mut previous_logs = Vec::new();
        let summary = scan_complete_log_with_session(
            ScanCaller::CommandAdmission,
            self,
            &current.id,
            current.conversation.last_seq,
            session,
            |entry| {
                previous_logs.push(entry);
                Ok(())
            },
        )
        .await
        .map_err(map_log)?;
        let previous = audit_checkpoint(self, current, &previous_logs, session)
            .await
            .map_err(map_log)?;
        let next = &change.agent;
        let logs = change
            .logs
            .iter()
            .enumerate()
            .map(|(index, kind)| {
                let seq = current
                    .conversation
                    .last_seq
                    .checked_add(index as u64 + 1)
                    .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
                Ok(AgentLogEntry {
                    agent_id: current.id.clone(),
                    seq,
                    appended_at: at.to_owned(),
                    kind: kind.clone(),
                })
            })
            .collect::<Result<Vec<_>, ApplyError>>()?;
        let semantic = previous
            .after_append(&logs, next)
            .map_err(ApplyError::Domain)?;
        let prepared = prepare_append(
            current,
            &summary,
            &logs,
            next.revision,
            semantic,
            AppendCapacity::StopOrFailure,
        )
        .map_err(ApplyError::Domain)?;
        let mut fields = agent_replacement_fields(next).map_err(ApplyError::Domain)?;
        if let Some(Some(attachment)) = publication.attachment() {
            fields.insert("runtime_attachment", attachment.clone());
        }
        crate::store::agent_conversation_store::carry_checkpoint_fields(
            row,
            current,
            next,
            &mut fields,
        )
        .map_err(ApplyError::Domain)?;
        fields.insert("agent_log_integrity_v1", prepared.integrity);
        fields.insert(
            "last_seq",
            signed(next.conversation.last_seq, "Agent log cursor").map_err(corrupt)?,
        );
        let mut update = doc! {"$set": fields};
        if publication.attachment() == Some(None) {
            update.insert("$unset", doc! {"runtime_attachment": ""});
        }
        let result = guarded_update!(
            &self.agents,
            session,
            current.id.as_str(),
            fence,
            current.status.name(),
            update,
        )
        .await
        .map_err(guarded_error)?;
        if result != TransitionOutcome::Applied {
            return Err(conflict());
        }
        for entry in prepared.documents {
            self.agent_log
                .clone_with_type::<mongodb::bson::RawDocumentBuf>()
                .insert_one(entry)
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?;
        }
        Ok(())
    }

    pub(super) async fn fence_paused_agent(
        &self,
        session: &mut ClientSession,
        row: &Document,
        previous: &layer2_core::sandbox::Agent,
        change: &layer2_core::sandbox::store::SandboxLifecycleAgentMutation,
        pause: &ActiveOpLease,
        at: &str,
        segmented: bool,
    ) -> Result<u64, ApplyError> {
        let prior = row
            .get("op_lease")
            .filter(|value| **value != Bson::Null)
            .map(|value| bson::deserialize_from_bson::<ActiveOpLease>(value.clone()))
            .transpose()
            .map_err(|error| corrupt(error.to_string()))?;
        let op = ActiveOpLease::successor(
            prior.as_ref(),
            pause.op_id.clone(),
            MajorOpKind::PauseSandbox,
            pause.owner_member.clone(),
            pause.deadline_at_ms - 30_000,
        )
        .ok_or_else(conflict)?;
        let child = previous.id.as_str();
        let lease = bson::serialize_to_document(&op).map_err(|error| corrupt(error.to_string()))?;
        let write = preempt_with_fence(&self.agents, session, child, lease, doc! {"$set": {}})
            .await
            .map_err(guarded_error)?;
        match write {
            PreemptionOutcome::Applied { fence } if fence == op.op_fence => {
                if !segmented {
                    let mut fenced = row.clone();
                    let mut current_lease = bson::serialize_to_document(&op)
                        .map_err(|error| corrupt(error.to_string()))?;
                    current_lease
                        .insert("op_fence", signed(fence, "Agent fence").map_err(corrupt)?);
                    fenced.insert("op_lease", current_lease);
                    self.publish_legacy_retained_agent(
                        session, &fenced, previous, change, at, None,
                    )
                    .await?;
                }
                Ok(fence)
            }
            _ => Err(conflict()),
        }
    }

    /// A retained Paused Agent may predate numbered operations. Give it an
    /// initial fence in the same admission as its parent's Op 7.
    pub(super) async fn fence_retained_agents_without_a_lease(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        revive: &ActiveOpLease,
    ) -> Result<(), ApplyError> {
        use layer2_core::sandbox::store::MAX_SANDBOX_LIFECYCLE_AGENTS;

        let mut cursor = self
            .agents
            .find(doc! {
                "sandbox_id": sandbox.id.as_str(),
                "status": "paused",
                "op_lease": Bson::Null,
            })
            .projection(doc! {"_id": 1, "owner": 1})
            .limit(MAX_SANDBOX_LIFECYCLE_AGENTS as i64 + 1)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        let mut agents = Vec::new();
        while let Some(row) = cursor.next(&mut *session).await {
            let row = row.map_err(ApplyError::Driver)?;
            if row.get_str("owner").ok() != Some(sandbox.owner.as_str()) {
                return Err(conflict());
            }
            agents.push(
                row.get_str("_id")
                    .map_err(|error| corrupt(error.to_string()))?
                    .to_owned(),
            );
        }
        if agents.len() > MAX_SANDBOX_LIFECYCLE_AGENTS {
            return Err(corrupt("too many retained Agents for Op 7".into()));
        }
        if agents.is_empty() {
            return Ok(());
        }
        let duration_ms = i64::try_from(revive.op_kind.hard_deadline().as_millis())
            .map_err(|error| corrupt(error.to_string()))?;
        let admitted_at = revive
            .deadline_at_ms
            .checked_sub(duration_ms)
            .ok_or_else(conflict)?;
        let child = ActiveOpLease::successor(
            None,
            revive.op_id.clone(),
            revive.op_kind,
            revive.owner_member.clone(),
            admitted_at,
        )
        .ok_or_else(conflict)?;
        let lease =
            bson::serialize_to_document(&child).map_err(|error| corrupt(error.to_string()))?;
        for id in agents {
            let fenced =
                preempt_with_fence(&self.agents, session, &id, lease.clone(), doc! {"$set": {}})
                    .await
                    .map_err(guarded_error)?;
            if fenced
                != (PreemptionOutcome::Applied {
                    fence: child.op_fence,
                })
            {
                return Err(conflict());
            }
        }
        Ok(())
    }
}

pub(super) fn prepare_pause_agent(
    current: &layer2_core::sandbox::Agent,
    at: &str,
) -> Result<layer2_core::sandbox::store::SandboxLifecycleAgentMutation, ApplyError> {
    use layer2_core::sandbox::store::SandboxLifecycleAgentMutation;
    use layer2_core::sandbox::{AgentLogKind, AgentStatus, AgentWorkStep};

    let mut agent = current.clone();
    let mut logs = Vec::with_capacity(2);
    logs.extend(agent.conversation.interrupt_active_turn());
    agent.conversation.turn_timeout = None;
    agent
        .transition(AgentStatus::Paused, at.to_owned(), None)
        .map_err(|_| conflict())?;
    logs.push(AgentLogKind::StatusChanged {
        from: current.status,
        to: AgentStatus::Paused,
    });
    agent.conversation.last_seq = agent
        .conversation
        .last_seq
        .checked_add(logs.len() as u64)
        .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
    agent.work.lease = None;
    agent.work.step = AgentWorkStep::None;
    agent.work.next_fence = agent.work.next_fence.checked_add(1).ok_or_else(conflict)?;
    agent
        .validate_conversation()
        .map_err(|error| corrupt(error.to_string()))?;
    Ok(SandboxLifecycleAgentMutation {
        expected_revision: current.revision,
        agent,
        logs,
    })
}
