//! Hold or renew the lease of a starting Agent, and confirm a lease whose commit had no answer.
use cma_kit_mongo::record_bson;
use futures_util::TryStreamExt as _;
use layer2_core::{
    agent_ownership::execution_authority,
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{AgentStartupClaim, SandboxStoreError},
        Agent,
    },
};
use mongodb::{
    bson::{deserialize_from_document, doc, Bson, Document},
    options::{ReadConcern, ReadPreference},
    ClientSession,
};

use super::startup_parents::{
    fence_startup_receiver, rules::NamedReceiver, same_startup_parents, FenceOwner, ReadSandbox,
};
use crate::{
    agent_log_segments::startup_failure::lineage::{same_startup_operation, startup_write_filter},
    guarded::{
        check_fence, transition_with_fence, FenceCheck, GuardedWriteError, TransitionOutcome,
    },
    worktrees::rules::cas_matched_one,
    CoreStore,
};

pub mod rules;
use rules::{
    claimed_parents, custody_step, lease_confirmed, postimage_still_live, renewal_committed,
    startup_claimed, CustodyClock, CustodyStep, Postimage, StoredEpoch,
};

/// How the application reads the rows of a startup and fences its receiver.
pub struct StartupReads<S> {
    pub read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    pub read_sandbox: ReadSandbox,
    /// Compare the stored Agent with the claimed one under the skill policy of the application.
    pub same_record: fn(&Document, &Agent, &AgentStartupClaim) -> Result<bool, SandboxStoreError>,
    /// Present while every Agent belongs to one instance.
    pub fence_owner: Option<FenceOwner<S>>,
}

impl CoreStore {
    /// Read or renew this startup. The second part says whether the caller commits.
    // formal: core — Commit only the renewal of a held startup. | MongoDB driver | The lease is read or renewed first. | agent_worker_transaction::startup_custody::rules::renewal_committed
    pub async fn hold_startup<S: Sync>(
        &self,
        source: (&S, &StartupReads<S>),
        claim: &AgentStartupClaim,
        renew: Option<&ActiveOpLease>,
        clock: CustodyClock,
        session: &mut ClientSession,
    ) -> Result<(Option<ActiveOpLease>, bool), GuardedWriteError> {
        let held = self.read_or_renew_startup(source, claim, renew, clock, session);
        let lease = held.await?;
        let commits = renewal_committed(lease.is_some(), renew.is_some());
        Ok((lease, commits))
    }

    /// The lease of this startup while its claim still holds, renewed for the incumbent. The
    /// caller commits a renewal and ends every other read.
    // formal: core — Hold the claimed startup below its unchanged parents, and renew it only for the member that has it. | MongoDB driver, BSON and typed records | Also decided by agent_worker_transaction::startup_custody::rules::startup_claimed, agent_worker_transaction::startup_custody::rules::claimed_parents, worktrees::rules::cas_matched_one. | agent_worker_transaction::startup_custody::rules::custody_step
    pub async fn read_or_renew_startup<S: Sync>(
        &self,
        (store, reads): (&S, &StartupReads<S>),
        claim: &AgentStartupClaim,
        renew: Option<&ActiveOpLease>,
        clock: CustodyClock,
        session: &mut ClientSession,
    ) -> Result<Option<ActiveOpLease>, GuardedWriteError> {
        let agents = self.agents();
        let (id, fence) = (claim.agent.id.as_str(), claim.lease.op_fence);
        let checked = check_fence(&agents, session, id, fence).await?;
        if !matches!(checked, FenceCheck::Current) {
            return Ok(None);
        }
        let epoch = record_bson(&claim.receiver_epoch).map_err(invalid)?;
        let mut cursor = agents
            .aggregate([
                doc! {"$match": claimed_startup(claim, &epoch, clock)},
                doc! {"$set": {"custody_time": "$$NOW"}},
            ])
            .session(&mut *session)
            .await?;
        let Some(row) = cursor.stream(session).try_next().await? else {
            return Ok(None);
        };
        let current = (reads.read_agent)(&row).map_err(invalid)?;
        if !(reads.same_record)(&row, &current, claim).map_err(invalid)? {
            return Ok(None);
        }
        let lease = row.get_document("op_lease").map_err(invalid)?.clone();
        let lease: ActiveOpLease = deserialize_from_document(lease).map_err(invalid)?;
        let stored = row.get("startup_receiver_epoch");
        let same = same_startup_operation(&lease, &claim.lease);
        if !startup_claimed(same, stored_epoch(stored), stored_epoch(Some(&epoch))) {
            return Ok(None);
        }
        let Some(hierarchy) = self
            .startup_hierarchy(&current, reads.read_sandbox, session)
            .await?
        else {
            return Ok(None);
        };
        let same = same_startup_parents(&hierarchy, claim);
        if !claimed_parents(
            same,
            &hierarchy.worktree,
            &claim.worktree,
            |held, claimed| held == claimed,
        ) {
            return Ok(None);
        }
        let receiver = NamedReceiver {
            agent: current.id.as_str(),
            member: &lease.owner_member,
            epoch: claim.receiver_epoch,
        };
        if !fence_startup_receiver(store, reads.fence_owner, receiver, session).await? {
            return Ok(None);
        }
        match custody_step(&lease, renew, |stored, incumbent| stored == incumbent) {
            CustodyStep::Keep => return Ok(Some(lease)),
            CustodyStep::Refuse => return Ok(None),
            CustodyStep::Renew => {}
        }
        if !self.pin_startup_hierarchy(&hierarchy, session).await? {
            return Ok(None);
        }
        let now = row.get_datetime("custody_time").map_err(invalid)?;
        let Some(lease) = lease.renew(now.timestamp_millis()) else {
            return Ok(None);
        };
        let pin = doc! {"$inc": {"agent_startup_claim_revision": 1_i64}};
        let pinned = agents
            .update_one(startup_write_filter(&row, claim)?, pin)
            .session(&mut *session)
            .await?;
        if !cas_matched_one(pinned.matched_count) {
            return Ok(None);
        }
        let renewal = doc! {"$set": {"op_lease.lease_until_ms": lease.lease_until_ms}};
        let renewed =
            transition_with_fence(&agents, session, id, lease.op_fence, "starting", renewal);
        let renewed = matches!(renewed.await?, TransitionOutcome::Applied);
        Ok(renewed.then_some(lease))
    }

    /// Confirm the exact postimage of the claim or renewal using the primary's clock.
    // formal: core — Confirm an unanswered startup write only with the complete live postimage and, for owned Agents, a served receiver. | MongoDB driver and BSON | Preserve the exact indexed filter and majority primary read. Compare the fields from that same result. Also decided by agent_worker_transaction::startup_custody::rules::lease_confirmed. | agent_worker_transaction::startup_custody::rules::postimage_still_live
    pub async fn confirm_startup_commit<E>(
        &self,
        claim: &AgentStartupClaim,
        lease: &ActiveOpLease,
        owned: bool,
        encoding_error: impl FnOnce(String) -> E,
    ) -> Result<bool, E>
    where
        E: From<SandboxStoreError>,
    {
        let encoded =
            (|| Ok::<_, String>((record_bson(lease)?, record_bson(&claim.receiver_epoch)?)))()
                .map_err(encoding_error)?;
        let (lease, epoch) = encoded;
        let filter = postimage_filter(claim, &lease, &epoch);
        let agents = self.agents();
        let mut result = agents
            .aggregate([
                doc! {"$match": filter},
                doc! {"$project": {
                    "_id": 1, "status": 1, "owner": 1, "sandbox_id": 1,
                    "workspace_id": 1, "worktree_id": 1, "op_lease": 1,
                    "startup_receiver_epoch": 1, "custody_time": "$$NOW",
                }},
                doc! {"$limit": 1_i64},
            ])
            .read_concern(ReadConcern::majority())
            .selection_criteria(ReadPreference::Primary.into())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let actual = result
            .try_next()
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let expected = Postimage {
            agent: claim.agent.id.as_str(),
            owner: claim.agent.owner.as_str(),
            sandbox: claim.sandbox.id.as_str(),
            workspace: claim.workspace.id.as_str(),
            worktree: claim.worktree.id.as_str(),
            epoch: stored_epoch(Some(&epoch)),
            lease: &lease,
        };
        let matches = match &actual {
            Some(actual) => matching_postimage(actual, &expected),
            None => false,
        };
        Ok(lease_confirmed(matches, owned, || {
            execution_authority().is_some_and(|authority| authority.is_current())
        }))
    }

    /// Whether the lease of a commit without an answer is stored, and its receiver still served.
    /// `owned` says that every Agent belongs to one instance.
    // formal: core — Read the stored lease from the primary, and ask for the receiver only when it is there. | MongoDB driver and Rust task-local authority | The read concern is majority. | agent_worker_transaction::startup_custody::rules::lease_confirmed
    pub async fn confirm_starting_lease(
        &self,
        postimage: Document,
        owned: bool,
    ) -> Result<bool, SandboxStoreError> {
        let stored = self
            .agents()
            .find_one(postimage)
            .read_concern(ReadConcern::majority())
            .selection_criteria(ReadPreference::Primary.into())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        Ok(lease_confirmed(stored.is_some(), owned, || {
            execution_authority().is_some_and(|authority| authority.is_current())
        }))
    }
}

/// The claimed row while its lease is live and, for a running Start, its deadline is ahead.
// formal: blocked — Match the claimed row, its member and its receiver by the clock of the server. | BSON | A running Start adds its deadline to the clock. | startup_custody::a_startup_is_read_by_the_clock_of_its_claim
fn claimed_startup(claim: &AgentStartupClaim, epoch: &Bson, clock: CustodyClock) -> Document {
    let mut live = vec![doc! {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]}];
    if matches!(clock, CustodyClock::UntilDeadline) {
        live.push(doc! {"$gt": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]});
    }
    doc! {
        "_id": claim.agent.id.as_str(),
        "status": "starting",
        "owner": claim.agent.owner.as_str(),
        "sandbox_id": claim.sandbox.id.as_str(),
        "workspace_id": claim.workspace.id.as_str(),
        "worktree_id": claim.worktree.id.as_str(),
        "op_lease.op_id": &claim.lease.op_id,
        "op_lease.owner_member": &claim.lease.owner_member,
        "startup_receiver_epoch": epoch,
        "$expr": {"$and": live},
    }
}

/// The live row that a claim or a renewal with this lease leaves behind.
// formal: blocked — Match the exact lease and receiver of the write whose answer is missing. | BSON | The lease must still be live by the clock of the server. | startup_custody::an_unknown_lease_is_kept_only_with_its_receiver
pub fn starting_postimage(
    claim: &AgentStartupClaim,
    lease: &ActiveOpLease,
) -> Result<Document, String> {
    let lease = record_bson(lease)?;
    let epoch = record_bson(&claim.receiver_epoch)?;
    Ok(postimage_filter(claim, &lease, &epoch))
}

// formal: blocked — Encode the exact startup postimage as a server predicate. | BSON and MongoDB server clock | The readback is checked against the same expected fields. | startup_custody::an_unknown_lease_is_kept_only_with_its_receiver
fn postimage_filter(claim: &AgentStartupClaim, lease: &Bson, epoch: &Bson) -> Document {
    doc! {
        "_id": claim.agent.id.as_str(),
        "$expr": {"$and": [
            {"$eq": ["$_id", {"$literal": claim.agent.id.as_str()}]},
            {"$eq": ["$status", {"$literal": "starting"}]},
            {"$eq": ["$owner", {"$literal": claim.agent.owner.as_str()}]},
            {"$eq": ["$sandbox_id", {"$literal": claim.sandbox.id.as_str()}]},
            {"$eq": ["$workspace_id", {"$literal": claim.workspace.id.as_str()}]},
            {"$eq": ["$worktree_id", {"$literal": claim.worktree.id.as_str()}]},
            {"$eq": ["$op_lease", {"$literal": lease}]},
            {"$eq": [{"$type": "$startup_receiver_epoch"}, {"$type": {"$literal": epoch}}]},
            {"$eq": ["$startup_receiver_epoch", {"$literal": epoch}]},
            {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
        ]},
    }
}

// formal: core — Judge the returned startup fields and liveness. | BSON values and server clock | Read only the returned row and compare whole BSON lease values. | agent_worker_transaction::startup_custody::rules::postimage_still_live
fn matching_postimage(row: &Document, expected: &Postimage<'_, Bson>) -> bool {
    let [Ok(agent), Ok(owner), Ok(sandbox), Ok(workspace), Ok(worktree), Ok(status)] = [
        "_id",
        "owner",
        "sandbox_id",
        "workspace_id",
        "worktree_id",
        "status",
    ]
    .map(|field| row.get_str(field)) else {
        return false;
    };
    let Some(lease) = row.get("op_lease") else {
        return false;
    };
    let epoch = stored_epoch(row.get("startup_receiver_epoch"));
    let until = lease
        .as_document()
        .and_then(|lease| match lease.get("lease_until_ms") {
            Some(Bson::Int64(until)) => Some(*until),
            Some(Bson::Int32(until)) => Some(i64::from(*until)),
            _ => None,
        });
    let now = row
        .get_datetime("custody_time")
        .ok()
        .map(|now| now.timestamp_millis());
    postimage_still_live(
        &Postimage {
            agent,
            owner,
            sandbox,
            workspace,
            worktree,
            epoch,
            lease,
        },
        expected,
        status,
        until.zip(now),
        <Bson as PartialEq>::eq,
    )
}

// formal: blocked — Name the stored form of a receiver epoch. | BSON variants | An absent epoch is not a stored null, and only a long is a number. | startup_custody::a_receiver_is_the_claimed_one_only_in_the_same_form
pub fn stored_epoch(stored: Option<&Bson>) -> StoredEpoch {
    match stored {
        None => StoredEpoch::Absent,
        Some(Bson::Null) => StoredEpoch::Null,
        Some(Bson::Int64(epoch)) => StoredEpoch::Number(*epoch),
        Some(_) => StoredEpoch::Other,
    }
}

// formal: blocked — Report an unreadable startup with the text of its reader. | Rust formatting | The text is kept. | startup_custody::a_damaged_startup_keeps_the_text_of_its_reader
fn invalid(error: impl std::fmt::Display) -> GuardedWriteError {
    GuardedWriteError::Invalid(error.to_string())
}
