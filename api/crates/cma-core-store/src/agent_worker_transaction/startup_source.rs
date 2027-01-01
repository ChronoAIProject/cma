//! Read and fence everything that the publication of a started Agent depends on.
use cma_kit_mongo::record_bson;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease,
    store::{AgentStartupClaim, AgentStartupPublication, AgentStartupReady},
    Agent,
};
use mongodb::{
    bson::{deserialize_from_document, doc, Document},
    ClientSession,
};

use super::{
    startup_custody::{rules::claimed_parents, StartupReads},
    startup_parents::{fence_startup_receiver, rules::NamedReceiver, same_startup_parents},
    startup_readback::{readable, ReadbackSteps},
    startup_ready::{invalid, rules::ReadyAnswer, READY_RECEIPT},
};
use crate::{
    agent_log_segments::{
        log_store::AgentLogs,
        read_observation::ReadPort,
        startup_failure::{claim::StartupHierarchy, lineage::same_startup_operation},
    },
    guarded::GuardedWriteError,
    CoreStore,
};

pub mod rules;
use rules::{claim_held, command_waits, record_accepted, start_continues};

/// The rows that a publication may build on.
pub struct StartupSnapshot {
    pub row: Document,
    pub current: Agent,
    pub hierarchy: StartupHierarchy,
}

/// The source of a publication, or the answer that ends it.
pub enum StartupSource {
    Fresh(Box<StartupSnapshot>),
    Refused(AgentStartupPublication),
}

impl From<ReadyAnswer> for StartupSource {
    // formal: no decision — Refuse the publication with this answer.
    fn from(answer: ReadyAnswer) -> Self {
        Self::Refused(answer.into())
    }
}

/// Whether an Agent differs from its claim only by the titles that its owner set.
pub type OwnerTitles<A> = for<'a> fn(
    &'a A,
    (&'a Document, &'a Agent),
    &'a AgentStartupClaim,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<bool, GuardedWriteError>>;

/// What the application reads before the publication of a started Agent.
pub struct SourceSteps<A> {
    pub reads: StartupReads<A>,
    pub readback: ReadbackSteps<A>,
    pub titled: OwnerTitles<A>,
}

impl CoreStore {
    /// Read the source of a publication and hold its receiver and its parents.
    ///
    /// An Agent that already has a receipt answers from it.
    // formal: core — Admit a start only from the claimed row, below the claimed parents, with its waiting first command. | MongoDB driver, BSON and typed records | Check the fence, the row, the receipt, the time, the operation, the record, the command, the receiver and the parents in this order, and stop at the first refusal. Also decided by agent_worker_transaction::startup_source::rules::claim_held, agent_worker_transaction::startup_source::rules::record_accepted, agent_worker_transaction::startup_source::rules::command_waits, agent_worker_transaction::startup_custody::rules::claimed_parents. | agent_worker_transaction::startup_source::rules::start_continues
    pub async fn verify_startup_source<A: Sync, P: ReadPort>(
        &self,
        (store, steps): (AgentLogs<'_, A, P>, &SourceSteps<A>),
        claim: &AgentStartupClaim,
        proof: &AgentStartupReady,
        session: &mut ClientSession,
    ) -> Result<StartupSource, GuardedWriteError> {
        if let Some(refused) = self.startup_fenced_out(claim, session).await? {
            return Ok(StartupSource::Refused(refused));
        }
        let row = self
            .agents()
            .find_one(doc! {"_id": claim.agent.id.as_str()})
            .session(&mut *session)
            .await?;
        let Some(row) = row else {
            return Ok(ReadyAnswer::Superseded.into());
        };
        let current = (steps.reads.read_agent)(&row).map_err(invalid)?;
        if row.contains_key(READY_RECEIPT) {
            let source = (store, &steps.readback);
            let answer = self
                .read_startup_receipt(source, claim, proof, (&row, &current), session)
                .await?;
            return Ok(StartupSource::Refused(answer));
        }
        // Numbered operation custody permits renewals independently of Agent writes.
        let stop_asked = current.requested_stop_reason.is_some();
        let live = !stop_asked && self.startup_live(&current, session).await?;
        if !start_continues(stop_asked, live) {
            return Ok(ReadyAnswer::Superseded.into());
        }
        let stored = row.get_document("op_lease").map_err(invalid)?.clone();
        let stored: ActiveOpLease = deserialize_from_document(stored).map_err(invalid)?;
        let receiver = record_bson(&claim.receiver_epoch).map_err(invalid)?;
        let receiver = row.get("startup_receiver_epoch") == Some(&receiver);
        if !claim_held(same_startup_operation(&stored, &claim.lease), receiver) {
            return Ok(ReadyAnswer::Superseded.into());
        }
        let same = (steps.reads.same_record)(&row, &current, claim).map_err(invalid)?;
        let titled =
            !same && (steps.titled)(store.application, (&row, &current), claim, session).await?;
        if !record_accepted(same, titled) {
            return Ok(ReadyAnswer::Superseded.into());
        }
        let first =
            (steps.readback.first_command)(store.application, &row, &current, session).await;
        let Some(first) = readable(first)? else {
            return Ok(ReadyAnswer::Unresolved.into());
        };
        let asked = NamedReceiver {
            agent: current.id.as_str(),
            member: &stored.owner_member,
            epoch: claim.receiver_epoch,
        };
        if !fence_startup_receiver(store.application, steps.reads.fence_owner, asked, session)
            .await?
        {
            return Ok(ReadyAnswer::Superseded.into());
        }
        let parents = self.startup_hierarchy(&current, steps.reads.read_sandbox, session);
        let Some(hierarchy) = parents.await? else {
            return Ok(ReadyAnswer::Superseded.into());
        };
        let same_parents = same_startup_parents(&hierarchy, claim);
        let same_tree = |held: &_, claimed: &_| held == claimed;
        if !claimed_parents(
            same_parents,
            &hierarchy.worktree,
            &claim.worktree,
            same_tree,
        ) {
            return Ok(ReadyAnswer::Superseded.into());
        }
        if !self.pin_startup_hierarchy(&hierarchy, session).await? {
            return Ok(ReadyAnswer::Superseded.into());
        }
        let same = first.receipt == claim.first_command;
        let hold = first.hold == claim.first_command_hold;
        if !command_waits(same, first.receipt.is_some(), first.pending, hold) {
            return Ok(ReadyAnswer::Superseded.into());
        }
        Ok(StartupSource::Fresh(Box::new(StartupSnapshot {
            row,
            current,
            hierarchy,
        })))
    }

    // formal: blocked — Find the unchanged starting Agent before the end of its lease and its deadline. | MongoDB driver and BSON | The clock of the server decides. | startup_source::a_start_ends_by_the_clock_of_the_server
    async fn startup_live(
        &self,
        current: &Agent,
        session: &mut ClientSession,
    ) -> Result<bool, GuardedWriteError> {
        let filter = doc! {
            "_id": current.id.as_str(),
            "revision": i64::try_from(current.revision).map_err(invalid)?,
            "status": "starting",
            "channel_reuse_cleanup_execution": {"$exists": false},
            "channel_history_seal": {"$exists": false},
            "$expr": {"$and": [
                {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.lease_until_ms"]},
                {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
            ]},
        };
        let live = self
            .agents()
            .find_one(filter)
            .projection(doc! {"_id": 1})
            .session(session)
            .await?;
        Ok(live.is_some())
    }
}
