//! Advance the Sandbox above a new Agent, and revive it first when it is paused.
use cma_kit_mongo::{signed, unsigned};
use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{AgentAdmission, SandboxStoreError},
        Sandbox, SandboxEvent, SandboxEventKind, SandboxReviveCause, Workspace,
    },
    DeterministicKeyTree, SandboxId,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};

use crate::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_admission_errors::ApplyError,
    agent_admission_parents::advance_sandbox,
    agent_log_segments::{
        startup_failure::{
            application::{AppendEvent, RecordSaved},
            projection::rules::row_written,
        },
        transaction_scope::TransactionScope,
    },
    sandbox_storage::event_records::{event_id, read_event},
    sandbox_transactions,
    workspace_revival::rules::revival_sequence,
    CoreStore,
};

#[doc(hidden)]
pub mod rules;
use rules::{child_revival_epoch, parent_step, ParentStep, StoredEpoch};

/// The operation that revives a paused Sandbox for its new child.
pub struct ChildRevival<'a> {
    pub operation_id: &'a str,
    pub owner_member: &'a str,
    pub owner_epoch: u64,
    pub cause: SandboxReviveCause,
    pub at: &'a str,
}

type Revived = Result<(Sandbox, ActiveOpLease), sandbox_transactions::ApplyError>;

/// The Sandbox above a new child, with the steps that its application supplies.
pub struct ChildParent<'a, S> {
    pub store: &'a S,
    pub core: &'a CoreStore,
    /// Encode the Sandbox for its replacement.
    pub replacement_fields: fn(&Sandbox) -> Result<Document, SandboxStoreError>,
    /// Name the member that owns the Sandbox now. It is asked only for a paused one.
    pub member: fn(&S, &SandboxId) -> Option<String>,
    /// Admit the revival on the caller's transaction, with its event.
    pub revive: for<'s> fn(
        &'s S,
        &'s mut ClientSession,
        &'s Sandbox,
        ChildRevival<'s>,
    ) -> BoxFuture<'s, Revived>,
    pub append_event: AppendEvent<S>,
    pub record_saved: RecordSaved<S>,
}

const CONFLICT: ApplyError = ApplyError::Domain(SandboxStoreError::Conflict);
const SEQUENCE: ApplyError = ApplyError::Domain(SandboxStoreError::SequenceConflict);

impl<S> ChildParent<'_, S> {
    /// Advance the Sandbox that this admission has read. The event is the one of a status change.
    // formal: core — Revive only a paused Sandbox, and raise the revision of every other one. | Layer 2 Sandbox and MongoDB driver | Layer 2 records the admission on the Sandbox; the row, its usage and its event follow in this order. | agent_admission::parent::rules::parent_step
    pub async fn advance(
        &self,
        admission: &AgentAdmission,
        current: &Sandbox,
        workspace: &Workspace,
        cause: SandboxReviveCause,
        scope: &mut TransactionScope<'_>,
    ) -> Result<(Sandbox, Option<SandboxEvent>), ApplyError> {
        if parent_step(current.status) == ParentStep::Revive {
            let (next, event) = self.revive(admission, current, cause, scope).await?;
            return Ok((next, Some(event)));
        }
        let mut next = current.clone();
        let changed = admission
            .record_parent_admission(&mut next, workspace, cause, None)
            .map_err(ApplyError::Domain)?;
        let (fields, session) = (self.replacement_fields, scope.session());
        advance_sandbox(self.core, current, &next, fields, session).await?;
        let (record_saved, append_event) = (self.record_saved, self.append_event);
        record_saved(self.store, scope.session(), &next, current.revision).await?;
        let Some(kind) = changed else {
            return Ok((next, None));
        };
        let at = admission.event_at.clone();
        let event = append_event(self.store, scope.session(), &current.id, at, kind);
        Ok((next, Some(event.await?)))
    }

    // formal: core — Revive the Sandbox at the owner epoch of the row that this admission read. | BSON, key library and MongoDB driver | The member is found before the first read, and a damaged epoch is a conflict. | agent_admission::parent::rules::child_revival_epoch
    async fn revive(
        &self,
        admission: &AgentAdmission,
        current: &Sandbox,
        cause: SandboxReviveCause,
        scope: &mut TransactionScope<'_>,
    ) -> Result<(Sandbox, SandboxEvent), ApplyError> {
        let member = (self.member)(self.store, &current.id).ok_or_else(|| {
            ApplyError::Domain(SandboxStoreError::Unavailable(
                "Sandbox placement unavailable".into(),
            ))
        })?;
        let revision = signed(current.revision, "Sandbox revision").map_err(|_| CONFLICT)?;
        let row = self
            .core
            .sandboxes()
            .find_one(doc! {"_id": current.id.as_str(), "revision": revision})
            .projection(doc! {"owner_epoch": 1, "last_seq": 1})
            .session(scope.session())
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(CONFLICT)?;
        let owner_epoch = child_revival_epoch(match row.get("owner_epoch") {
            Some(Bson::Int32(epoch)) => StoredEpoch::Number(i64::from(*epoch)),
            Some(Bson::Int64(epoch)) => StoredEpoch::Number(*epoch),
            None | Some(Bson::Null) => StoredEpoch::Absent,
            Some(_) => StoredEpoch::Other,
        })
        .ok_or(CONFLICT)?;
        let owner = admission.owner.as_str();
        let key = format!("{}:{}", current.id, admission.creation_key);
        let operation_id =
            DeterministicKeyTree::ingress_scope_key(owner, "agent-child-revive", &key);
        let revival = ChildRevival {
            operation_id: &operation_id,
            owner_member: &member,
            owner_epoch,
            cause,
            at: &admission.event_at,
        };
        let revived = (self.revive)(self.store, scope.session(), current, revival).await;
        let (next, lease) = revived.map_err(|error| match error {
            sandbox_transactions::ApplyError::Domain(error) => ApplyError::Domain(error),
            sandbox_transactions::ApplyError::Driver(error) => ApplyError::Driver(error),
        })?;
        self.record_activity(admission, current, next, &lease, &row, scope)
            .await
    }

    // formal: core — Keep the creation activity on the Sandbox whose revival took the next event position. | BSON and MongoDB driver | The filter names the revision and the operation of the revival; exactly one row must match. | workspace_revival::rules::revival_sequence
    async fn record_activity(
        &self,
        admission: &AgentAdmission,
        current: &Sandbox,
        mut next: Sandbox,
        lease: &ActiveOpLease,
        row: &Document,
        scope: &mut TransactionScope<'_>,
    ) -> Result<(Sandbox, SandboxEvent), ApplyError> {
        let position = revival_sequence(row.get_i64("last_seq").ok()).ok_or(SEQUENCE)?;
        let update = self
            .core
            .sandboxes()
            .update_one(
                doc! {
                    "_id": next.id.as_str(), "status": "reviving", "last_seq": position,
                    "revision": signed(next.revision, "Sandbox revision").map_err(|_| CONFLICT)?,
                    "op_lease.op_id": &lease.op_id,
                    "op_lease.op_fence": signed(lease.op_fence, "Revive fence").map_err(|_| CONFLICT)?,
                },
                doc! {"$set": {"record.last_activity_at": &admission.event_at}},
            )
            .session(scope.session())
            .await
            .map_err(ApplyError::Driver)?;
        if !exactly_one_match(update.matched_count) {
            return Err(CONFLICT);
        }
        next.last_activity_at.clone_from(&admission.event_at);
        let event = self
            .revival_event(admission, current, &next, position, scope)
            .await?;
        Ok((next, event))
    }

    /// Revive already appended this event in our transaction. Its exact sequence
    /// remains part of the fresh creation receipt for unknown-commit readback.
    // formal: core — Return the event only when it is the status change of this revival. | BSON and MongoDB driver | The key of the row names the Sandbox and the position. | agent_log_segments::startup_failure::projection::rules::row_written
    async fn revival_event(
        &self,
        admission: &AgentAdmission,
        current: &Sandbox,
        next: &Sandbox,
        position: i64,
        scope: &mut TransactionScope<'_>,
    ) -> Result<SandboxEvent, ApplyError> {
        let seq = unsigned(position, "Sandbox event sequence").map_err(|_| SEQUENCE)?;
        let stored = self
            .core
            .sandbox_events()
            .find_one(doc! {"_id": event_id(&next.id, seq)})
            .session(scope.session())
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(SEQUENCE)?;
        let stored = read_event(&stored).map_err(ApplyError::Domain)?;
        let own = SandboxEvent {
            sandbox_id: next.id.clone(),
            seq,
            appended_at: admission.event_at.clone(),
            kind: SandboxEventKind::StatusChanged {
                from: current.status,
                to: next.status,
            },
        };
        if !row_written(Some(&stored), &own, |stored, own| stored == own) {
            return Err(SEQUENCE);
        }
        Ok(stored)
    }
}
