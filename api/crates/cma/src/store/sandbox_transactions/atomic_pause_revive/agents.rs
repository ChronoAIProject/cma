use crate::store::agent_log_segments::read_format;
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::sandbox_mongo::{signed, MongoSandboxStore};
use crate::store::sandbox_transactions::ApplyError;
use cma_am_mongo_primitives::guarded::{
    preempt_with_fence, transition_with_fence_where, PreemptionOutcome, TransitionOutcome,
};
use cma_core_store::retained_revive_agents::{
    self, ready_settlement, RetainedAgentReadScope, RetainedReviveAgentReadError,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::{ClientSession, Collection};

use super::{conflict, corrupt, guarded_error, RetainedAgentPublication};

#[path = "agents/retained_attachment.rs"]
pub(super) mod retained_attachment;
#[cfg(test)]
#[path = "agents/settlement_tests.rs"]
mod settlement;

impl RetainedAgentReadScope for TransactionScope<'_> {
    async fn read_page(
        &mut self,
        collection: &Collection<Document>,
        filter: Document,
        sort: Document,
        limit: u32,
    ) -> mongodb::error::Result<Vec<Document>> {
        self.find_page(collection, filter, sort, limit).await
    }

    async fn read_projected(
        &mut self,
        collection: &Collection<Document>,
        filter: Document,
        projection: Document,
    ) -> mongodb::error::Result<Option<Document>> {
        self.find_projected(collection, filter, projection).await
    }
}

fn retained_agent_read_error(error: RetainedReviveAgentReadError) -> ApplyError {
    match error {
        RetainedReviveAgentReadError::Domain(error) => ApplyError::Domain(error),
        RetainedReviveAgentReadError::Driver(error) => ApplyError::Driver(error),
    }
}

impl MongoSandboxStore {
    pub(in crate::store) async fn retained_agents_in_scope(
        &self,
        scope: &mut TransactionScope<'_>,
        filter: Document,
    ) -> Result<Vec<Document>, ApplyError> {
        retained_revive_agents::retained_agents(scope, &self.agents, filter)
            .await
            .map_err(retained_agent_read_error)
    }

    pub(in crate::store) async fn try_retained_agents_in_scope(
        &self,
        scope: &mut TransactionScope<'_>,
        filter: Document,
    ) -> Result<Option<Vec<Document>>, ApplyError> {
        retained_revive_agents::try_retained_agents(scope, &self.agents, filter)
            .await
            .map_err(retained_agent_read_error)
    }

    pub(super) async fn verify_pause_profile_roster(
        &self,
        scope: &mut TransactionScope<'_>,
        expected: &Sandbox,
    ) -> Result<(), ApplyError> {
        retained_revive_agents::verify_pause_profile_roster(
            scope,
            &self.workspaces,
            &self.agents,
            &expected.id,
            &expected.owner,
            crate::store::workspaces::read_workspace,
            crate::store::agents::read_agent,
        )
        .await
        .map_err(retained_agent_read_error)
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
        if !matches!(
            publication,
            RetainedAgentPublication::PauseAdmission | RetainedAgentPublication::UpdateAdmission
        ) && child_fence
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
        let settlement =
            ready_settlement(current, after, publication).map_err(ApplyError::Domain)?;
        if let Some(marker) = &settlement {
            fields.insert("agent_settled_operation", marker.clone());
        }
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
        if settlement.is_some() {
            filter.insert(
                "op_lease",
                row.get_document("op_lease")
                    .map_err(|_| conflict())?
                    .clone(),
            );
        }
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
            let child_fence = match identity.get("op_lease.op_fence") {
                Some(Bson::Int32(value)) => u64::try_from(*value).ok(),
                Some(Bson::Int64(value)) => u64::try_from(*value).ok(),
                _ => None,
            }
            .filter(|fence| *fence > 0)
            .ok_or_else(conflict)?;
            self.clear_retained_agent_attachment_in_scope(scope, after, child_fence)
                .await?;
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
        let mut predicate = Document::new();
        if let Some(marker) =
            ready_settlement(current, next, publication).map_err(ApplyError::Domain)?
        {
            fields.insert("agent_settled_operation", marker);
            predicate.insert(
                "op_lease",
                row.get_document("op_lease")
                    .map_err(|_| conflict())?
                    .clone(),
            );
            predicate.insert(
                "revision",
                signed(current.revision, "Agent revision").map_err(corrupt)?,
            );
        }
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
        let result = transition_with_fence_where(
            &self.agents,
            session,
            current.id.as_str(),
            fence,
            current.status.name(),
            predicate,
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
    ) -> Result<u64, ApplyError> {
        let segmented = read_format(row).map_err(ApplyError::Domain)?.is_some();
        let publication = match pause.op_kind {
            MajorOpKind::PauseSandbox => RetainedAgentPublication::PauseAdmission,
            MajorOpKind::UpdateSandboxImage => RetainedAgentPublication::UpdateAdmission,
            _ => return Err(conflict()),
        };
        let op = paused_agent_successor(row, pause)?;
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
                    let mut current = previous.clone();
                    current.hydrate_operation_lease(Some(op.clone()));
                    self.publish_legacy_retained_agent(
                        session,
                        &fenced,
                        &current,
                        change,
                        at,
                        publication,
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

pub(super) fn paused_agent_successor(
    row: &Document,
    pause: &ActiveOpLease,
) -> Result<ActiveOpLease, ApplyError> {
    let invalid = || corrupt("invalid Agent operation envelope".into());
    let (fence, prior) = match row.get("op_lease") {
        None | Some(Bson::Null) => (0, None),
        Some(Bson::Document(envelope)) => {
            let fence = envelope
                .get_i64("op_fence")
                .or_else(|_| envelope.get_i32("op_fence").map(i64::from))
                .ok()
                .filter(|fence| *fence > 0)
                .ok_or_else(invalid)?;
            let prior = (envelope.len() != 1)
                .then(|| bson::deserialize_from_document::<ActiveOpLease>(envelope.clone()))
                .transpose()
                .map_err(|_| invalid())?;
            (fence, prior)
        }
        Some(_) => return Err(invalid()),
    };
    let next = fence.checked_add(1).ok_or_else(conflict)?;
    let duration =
        i64::try_from(pause.op_kind.hard_deadline().as_millis()).map_err(|_| conflict())?;
    let admitted_at = pause
        .deadline_at_ms
        .checked_sub(duration)
        .ok_or_else(conflict)?;
    let mut lease = ActiveOpLease::successor(
        prior.as_ref(),
        pause.op_id.clone(),
        pause.op_kind,
        pause.owner_member.clone(),
        admitted_at,
    )
    .ok_or_else(conflict)?;
    lease.op_fence = u64::try_from(next).map_err(|_| conflict())?;
    Ok(lease)
}
