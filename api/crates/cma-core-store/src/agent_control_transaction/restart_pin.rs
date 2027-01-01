//! Pin the effect of a running Restart before the runtime gets it, and read the source of that Restart.
use cma_kit_mongo::record_bson;
use cma_operation_runner::fenced_timeout::RESTART_AGENT_ROLLBACK_HEADROOM_MS;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease,
    store::{AgentRestartAcceptance, AgentRestartSource, SandboxStoreError},
    Agent, AgentStatus,
};
use layer3_adapter::{
    wire::v4::{MutationProvenance, RestartAgentPayload, RestartAgentRequest},
    AgentOpenRequest,
};
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    ClientSession,
};

use super::{
    insert_renewed_lease_filter,
    restart_dispatch::unchanged,
    restart_rollback::{number, unavailable},
};
use crate::{
    agent_control_attempt::{Body, BodyError, Completion},
    agent_log_segments::transaction_scope::TransactionScope,
    agent_restart_dispatch::{
        live_lease_expression, PinnedRestartDispatch, PINNED_RESTART_DISPATCH,
    },
    agent_restart_predecessor::{
        qualified_restart_source, ACTIVE_RESTART_FIELD, FIELD as PREDECESSOR_FIELD,
    },
    agent_restart_work::read_work,
    agent_stop_evidence::{
        decoded, required,
        rules::{required_value, stop_source},
    },
    agent_worker_transaction::{
        owner_stop::{rules::stop_fence, FenceEffect},
        publication_parents::rules::lease_settled,
    },
    guarded::{check_fence, transition_with_fence_where},
    CoreStore,
};

pub mod rules;
use rules::{
    pin_admitted, pin_deadline, pin_end, running_restart_guard, same_runtime, EffectRuntime,
    PinEnd, PinRequest,
};

/// The effect that a worker wants to send for its Restart. Only [`RestartPin::admitted`] makes one.
pub struct RestartPin<'a> {
    agent: &'a Agent,
    lease: &'a ActiveOpLease,
    payload: &'a RestartAgentPayload,
    provenance: &'a MutationProvenance,
    attachment: &'a AgentOpenRequest,
}

/// Judge the owner of this Agent in the transaction of its first effect. The application owns the standing.
pub type CheckEffectCredit<S> =
    for<'a> fn(&'a S, &'a Agent, &'a mut ClientSession) -> BoxFuture<'a, Result<(), BodyError>>;

/// What the application adds to the transaction that pins an effect.
pub struct PinSteps<S> {
    pub fence_effect: FenceEffect<S>,
    pub check_credit: CheckEffectCredit<S>,
}

/// The effect that one transaction pinned, and the row that proves it.
pub struct PinnedWrite {
    pinned: PinnedRestartDispatch,
    row: Document,
}

/// Every condition on the row of a running Restart, and the lower bound of its lease.
// formal: core — Name the restarting Agent, its owner and revision under its renewed lease. | BSON and MongoDB filter | Retain the exact typed lease predicate. A revision beyond the signed range is corruption. Also decided by agent_control_transaction::rules::origin_guard. | agent_control_transaction::restart_pin::rules::running_restart_guard
fn running_restart(
    agent: &Agent,
    lease: &ActiveOpLease,
    revision: &str,
) -> Result<(Document, Document), SandboxStoreError> {
    let revision = number(agent.revision, revision)?;
    let guard = running_restart_guard(agent.id.as_str(), agent.owner.as_str(), revision);
    let mut row = doc! {
        "_id": guard.agent,
        "revision": guard.revision,
        "status": guard.status,
        "owner": guard.owner,
        "op_lease.lease_until_ms": {"$type": guard.lease_types},
    };
    let renewed = insert_renewed_lease_filter(&mut row, lease)?;
    Ok((row, renewed))
}

impl<'a> RestartPin<'a> {
    /// Accept a request of this Restart for this Agent, or report a conflict.
    // formal: core — Accept only the request of this executing Restart for its Agent. | Runtime Wire request | A request without the origin of its authority is a conflict. Also decided by agent_stop_evidence::rules::required_value. | agent_control_transaction::restart_pin::rules::pin_admitted
    pub fn admitted(
        agent: &'a Agent,
        lease: &'a ActiveOpLease,
        request: &'a RestartAgentRequest,
        attachment: &'a AgentOpenRequest,
    ) -> Result<Self, SandboxStoreError> {
        let payload = &request.request;
        let named = PinRequest {
            authority: request.authority_fence,
            payload_agent: payload.agent.agent_id.as_str(),
            attached_agent: attachment.options.slot.as_str(),
        };
        if !pin_admitted(&lease.observe(), agent.id.as_str(), &named) {
            return Err(SandboxStoreError::Conflict);
        }
        let provenance = request.provenance.as_ref();
        Ok(Self {
            agent,
            lease,
            payload,
            provenance: required_value(provenance, SandboxStoreError::Conflict)?,
            attachment,
        })
    }

    /// Pin the effect in the row of its Agent, in the caller's transaction.
    // formal: core — Pin the effect only while the fence, the lease and the deadline of the Restart still hold. | MongoDB driver and BSON | The fence is read first and the owner is held before the row is read. A lost fence, row or write changes nothing, and neither does a refused owner. Also decided by agent_stop_evidence::rules::required_value and agent_worker_transaction::publication_parents::rules::lease_settled. | agent_worker_transaction::owner_stop::rules::stop_fence
    pub async fn write<S>(
        &self,
        (store, core): (&S, &CoreStore),
        steps: &PinSteps<S>,
        scope: TransactionScope<'_>,
    ) -> Result<Body<(), PinnedWrite>, BodyError> {
        let (id, fence) = (self.agent.id.as_str(), self.lease.op_fence);
        let (agents, tx) = (core.agents(), scope.release());
        if stop_fence(check_fence(&agents, tx, id, fence).await?).is_some() {
            return Ok(Body::Unchanged(()));
        }
        (steps.fence_effect)(store, &self.agent.id, tx).await?;
        let mut filter = self.live_row()?;
        let row = agents.find_one(filter.clone()).session(&mut *tx).await?;
        let Ok(row) = required_value(row, ()) else {
            return Ok(Body::Unchanged(()));
        };
        let pinned = self.effect(&row)?;
        self.check_first_effect(store, steps, &row, tx).await?;
        let stored = record_bson(&pinned).map_err(SandboxStoreError::Corrupt)?;
        let mut predicate = filter.clone();
        predicate.remove("_id");
        predicate.remove("status");
        let written = transition_with_fence_where(
            &agents,
            tx,
            id,
            fence,
            AgentStatus::Restarting.as_str(),
            predicate,
            doc! {"$set": {(PINNED_RESTART_DISPATCH): &stored}},
        )
        .await?;
        if !lease_settled(written) {
            return Ok(Body::Unchanged(()));
        }
        filter.insert(PINNED_RESTART_DISPATCH, stored);
        Ok(Body::Write(PinnedWrite {
            pinned,
            row: filter,
        }))
    }

    // formal: core — Pin before both the end of the renewed lease and the start of the rollback allowance. | BSON and MongoDB filter | The filter pins the deadline and compares its verified cutoff strictly to the clock of the server. | agent_control_transaction::restart_pin::rules::pin_deadline
    fn live_row(&self) -> Result<Document, SandboxStoreError> {
        let revision = "Restart Agent revision";
        let (mut row, renewed) = running_restart(self.agent, self.lease, revision)?;
        let cutoff = pin_deadline(
            self.lease.deadline_at_ms,
            RESTART_AGENT_ROLLBACK_HEADROOM_MS,
        )
        .ok_or(SandboxStoreError::Conflict)?;
        let before_cutoff = doc! {"$gt": [cutoff, {"$toLong": "$$NOW"}]};
        let conditions = [renewed, live_lease_expression(), before_cutoff];
        row.insert("$expr", doc! {"$and": conditions});
        Ok(row)
    }

    /// Judge the owner before the first effect. A stored effect may already be on its way.
    // formal: blocked — Ask for the standing of the owner only while the row holds no effect. | BSON and the standing port of the application | The field is the one that the effect is read from. | restart_pin::a_first_effect_needs_the_credit_of_its_owner
    async fn check_first_effect<S>(
        &self,
        store: &S,
        steps: &PinSteps<S>,
        row: &Document,
        session: &mut ClientSession,
    ) -> Result<(), BodyError> {
        if row.contains_key(PINNED_RESTART_DISPATCH) {
            return Ok(());
        }
        (steps.check_credit)(store, self.agent, session).await
    }

    /// The effect as this member may send it: the stored one, or a new one without it.
    // formal: core — Use the stored effect again, and make a new one only without it, on the runtime that the Restart came from. | BSON and Serde decoder, Runtime Wire digest | The runtime is compared before the stored effect is read. Another authority and an effect of another Restart are conflicts. The effect gets the fence of this lease and no output stream. Also decided by agent_stop_evidence::rules::required_value, agent_stop_evidence::rules::stop_source and agent_log_segments::writer_commit::rules::stored_exactly. | agent_control_transaction::restart_pin::rules::same_runtime
    fn effect(&self, row: &Document) -> Result<PinnedRestartDispatch, SandboxStoreError> {
        let conflict = || SandboxStoreError::Conflict;
        let work = read_work(row, self.agent)?;
        let source = required_value(work.acceptance.source.as_ref(), conflict())?;
        let (named, came_from) = (&self.provenance.runtime, source.runtime());
        let named = EffectRuntime {
            sandbox: &named.sandbox_id,
            generation: named.generation,
            home: &named.home_identity,
            boot: &named.boot_id,
        };
        let came_from = EffectRuntime {
            sandbox: came_from.sandbox_id.as_str(),
            generation: came_from.generation,
            home: &came_from.home_identity,
            boot: &came_from.boot_id,
        };
        if !same_runtime(&named, &came_from) {
            return Err(conflict());
        }
        let mut pinned: PinnedRestartDispatch =
            stop_source(row.get(PINNED_RESTART_DISPATCH), decoded, || {
                self.requested()
            })?;
        unchanged(Some(&pinned.provenance), self.provenance)?;
        if !pinned.matches(self.agent, self.lease) {
            return Err(conflict());
        }
        pinned.write_fence = self.lease.op_fence;
        // The Restart opens a new conversation incarnation with a fresh output stream.
        // An effect that was pinned before this change may still hold the stream before it.
        pinned.stream_id = None;
        Ok(pinned)
    }

    // formal: blocked — Build the effect from this request. | Runtime Wire types and SHA-256 | Every part is copied, and the digest of the payload is computed. | restart_pin::the_effect_of_a_running_restart_is_pinned_once
    fn requested(&self) -> Result<PinnedRestartDispatch, SandboxStoreError> {
        let digest = layer2_core::profiles::content_digest(self.payload);
        Ok(PinnedRestartDispatch {
            operation_id: self.lease.op_id.clone(),
            write_fence: self.lease.op_fence,
            payload_sha256: digest
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
            payload: self.payload.clone(),
            provenance: self.provenance.clone(),
            attachment: self.attachment.clone(),
            stream_id: None,
        })
    }
}

/// Answer the caller with the pinned effect, and look for it after a commit without an answer.
// formal: core — Return an effect without an answer only when its row still holds it. | MongoDB driver | One majority read names the live row and the stored effect. Without it the caller gets the error of the commit. Also decided by agent_stop_evidence::rules::required_value. | agent_control_transaction::restart_pin::rules::pin_end
pub async fn finish(
    core: &CoreStore,
    completion: Completion<(), PinnedWrite>,
) -> Result<Option<PinnedRestartDispatch>, SandboxStoreError> {
    let (PinnedWrite { pinned, row }, error) = match pin_end(completion) {
        PinEnd::Unpinned => return Ok(None),
        PinEnd::Pinned(write) => return Ok(Some(write.pinned)),
        PinEnd::ReadBack { write, error } => (write, error),
    };
    let stored = core
        .agents()
        .find_one(row)
        .projection(doc! {"_id": 1})
        .read_concern(ReadConcern::majority())
        .await
        .map_err(unavailable)?;
    required_value(stored, unavailable(error))?;
    Ok(Some(pinned))
}

/// Read what this running Restart came from.
// formal: core — Return the source only of the Restart that this lease runs. | MongoDB driver, BSON and Serde decoder | One majority read names the Agent and its lease. A missing row, a missing acceptance and an unqualified source are conflicts. Also decided by agent_restart_predecessor::rules::restart_source. | agent_stop_evidence::rules::required_value
pub async fn running_source(
    core: &CoreStore,
    agent: &Agent,
    lease: &ActiveOpLease,
) -> Result<AgentRestartSource, SandboxStoreError> {
    let conflict = || SandboxStoreError::Conflict;
    let (mut filter, renewed) = running_restart(agent, lease, "Agent revision")?;
    filter.insert("$expr", renewed);
    let row = core
        .agents()
        .find_one(filter)
        .projection(doc! {(ACTIVE_RESTART_FIELD): 1, (PREDECESSOR_FIELD): 1})
        .read_concern(ReadConcern::majority())
        .await
        .map_err(unavailable)?;
    let row = required_value(row, conflict())?;
    let accepted: AgentRestartAcceptance = required(&row, ACTIVE_RESTART_FIELD)?;
    let source = qualified_restart_source(&row, agent, lease, &accepted);
    required_value(source.cloned(), conflict())
}
