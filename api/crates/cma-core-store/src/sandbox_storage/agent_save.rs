//! The save of an Agent. It replaces only the row that its caller has read.

use cma_kit_mongo::transactions::is_duplicate_key;
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use layer2_core::{AgentId, SandboxId};
use mongodb::{
    bson::{doc, Bson, Document},
    error::Error,
    results::UpdateResult,
    ClientSession,
};
use serde::Serialize;

use super::agent_records::{
    agent_replacement_fields, classify_agent_miss, read_agent, AgentRowRepairs,
};
use super::retirement_child_writes::adds_obligation;
use super::retirement_receipt::rules::retirement_receipt_attempts;
use super::{record_bson, signed};
use crate::agent_log_storage::legacy_append::carry_integrity_for_revision;
use crate::agent_title_state::record_title_value;
use crate::confirmed_write::rules::{unsent_write_step, UnsentEnd, UnsentWrite};
use crate::sandbox_transactions::retirement_attempts::{
    retryable_body_error,
    rules::{retirement_commit_step, RetirementCommit},
    AttemptFuture,
};
use crate::sandbox_transactions::ApplyError;
use crate::transaction_terminal::guarded::{
    with_member_permit, AdmittedTransaction, GuardedSession,
};
use crate::transaction_terminal::publication::{
    commit_transaction, start_transaction, CommitOutcome,
};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::work_schema::envelope::query;
use crate::worktrees::rules::{cas_matched_one, permits_save};
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

pub mod rules;
use rules::{
    agent_save_route, agent_save_terms, cleanup_parent, stored_list, AgentChange, AgentSaveRoute,
    CleanupParent,
};

/// A session with the admission that its owner needs for a write.
pub type AdmittedSession = (GuardedSession, Option<AdmittedTransaction>);

/// The ownership of an Agent, which the application holds. `C` is its store.
pub struct OwnerScope<'c, C> {
    pub store: &'c C,
    /// Whether the caller works under the ownership of an Agent.
    pub scoped: bool,
    /// The member whose write needs an admission.
    pub member: Option<String>,
    pub open: for<'a> fn(&'a C, Option<&'a str>) -> AttemptFuture<'a, AdmittedSession, ApplyError>,
    pub fence:
        for<'a> fn(&'a C, &'a AgentId, &'a mut ClientSession) -> AttemptFuture<'a, (), ApplyError>,
}

/// The row as it was read, and its replacement.
struct AgentWrite<'a> {
    id: &'a AgentId,
    observed: Document,
    update: Document,
}

impl CoreStore {
    /// Save an Agent at the revision after `expected_revision`. New cleanup work also fences its Sandbox.
    // formal: core — Read the stored Agent, choose the way of its save, and confirm the one replaced row. | MongoDB driver and Layer 2 equality | A missing row is a conflict. The Layer 2 types decide when two timeouts or two debts are equal. | sandbox_storage::agent_save::rules::agent_save_route
    pub async fn save_agent<C: Sync>(
        &self,
        expected_revision: u64,
        agent: &Agent,
        repairs: AgentRowRepairs,
        owner: OwnerScope<'_, C>,
    ) -> Result<(), SandboxStoreError> {
        let revision = observed_revision(expected_revision, agent.revision)?;
        let observed = observed_agent(revision, agent)?;
        let agents = self.agents();
        let read = agents.find_one(doc! { "_id": agent.id.as_str() });
        let row = read.await.map_err(driver)?;
        let row = row.ok_or(SandboxStoreError::Conflict)?;
        let current = read_agent(&row, repairs)?;
        let route = agent_save_route(AgentChange {
            same_timeout: current.conversation.turn_timeout == agent.conversation.turn_timeout,
            adds_debt: adds_obligation(&current, agent),
            owner_scoped: owner.scoped,
        });
        let fences_parent = match route {
            AgentSaveRoute::Conflict => return Err(SandboxStoreError::Conflict),
            AgentSaveRoute::Plain => None,
            AgentSaveRoute::Fenced { parent } => Some(parent),
        };
        let mut fields = agent_replacement_fields(agent)?;
        carry_integrity_for_revision(&row, &current, agent, &mut fields)?;
        let write = AgentWrite {
            id: &agent.id,
            observed,
            update: doc! { "$set": fields },
        };
        let saved = match fences_parent {
            None => {
                let update = agents.update_one(write.observed, write.update);
                update.await.map_err(driver)?
            }
            Some(parent) => {
                let parent = parent.then_some(&current.sandbox_id);
                self.fenced_save(&write, parent, &owner).await?
            }
        };
        self.saved_agent(&agent.id, saved).await
    }

    // formal: core — Accept one matched row, and name the reason of a miss. | MongoDB driver | The miss is read after the write, outside its transaction. | worktrees::rules::cas_matched_one
    async fn saved_agent(
        &self,
        id: &AgentId,
        saved: UpdateResult,
    ) -> Result<(), SandboxStoreError> {
        if cas_matched_one(saved.matched_count) {
            return Ok(());
        }
        Err(classify_agent_miss(&self.agents(), id).await?)
    }

    // formal: core — Make at most five rounds, each in its own admitted session, then report a conflict. | the caller's admission | A round that ends is returned as it is. | sandbox_storage::retirement_receipt::rules::retirement_receipt_attempts
    async fn fenced_save<C: Sync>(
        &self,
        write: &AgentWrite<'_>,
        parent: Option<&SandboxId>,
        owner: &OwnerScope<'_, C>,
    ) -> Result<UpdateResult, SandboxStoreError> {
        for _ in retirement_receipt_attempts() {
            let opened = (owner.open)(owner.store, owner.member.as_deref()).await;
            let round = match opened {
                Ok((mut session, admission)) => {
                    let round = self.save_round(write, parent, owner, &mut session);
                    with_member_permit(admission, round).await?
                }
                Err(error) => unsent_round(None, error).await?,
            };
            if let Some(saved) = round {
                return Ok(saved);
            }
        }
        Err(SandboxStoreError::Conflict)
    }

    // formal: core — Return the saved row of a confirmed commit. A commit without a reply is reported and never repeated. | MongoDB driver | No stored result is read here. The caller's next save compares the revision. | sandbox_transactions::retirement_attempts::rules::retirement_commit_step
    async fn save_round<C: Sync>(
        &self,
        write: &AgentWrite<'_>,
        parent: Option<&SandboxId>,
        owner: &OwnerScope<'_, C>,
        session: &mut ClientSession,
    ) -> Result<Option<UpdateResult>, SandboxStoreError> {
        let written = self
            .save_in_transaction(write, parent, owner, session)
            .await;
        let saved = match written {
            Ok(saved) => saved,
            Err(error) => return unsent_round(Some(session), error).await,
        };
        let outcome: CommitOutcome = commit_transaction(session).await;
        match retirement_commit_step(outcome, saved) {
            RetirementCommit::Sealed(saved) => Ok(Some(saved)),
            RetirementCommit::Again => Ok(None),
            RetirementCommit::Confirm(_, error) | RetirementCommit::Unavailable(error) => {
                Err(driver(error))
            }
        }
    }

    // formal: core — Fence the owner, then the Sandbox of new cleanup work, then replace the Agent. | MongoDB driver and the caller's fence | Each step ends the round when it fails. A refusal of the Sandbox is a conflict. | sandbox_storage::agent_save::rules::cleanup_parent
    async fn save_in_transaction<C: Sync>(
        &self,
        write: &AgentWrite<'_>,
        parent: Option<&SandboxId>,
        owner: &OwnerScope<'_, C>,
        session: &mut ClientSession,
    ) -> Result<UpdateResult, ApplyError> {
        let started = start_transaction(&mut *session).await;
        started.map_err(ApplyError::Driver)?;
        (owner.fence)(owner.store, write.id, &mut *session).await?;
        let accepted = match parent {
            None => None,
            Some(parent) => {
                let fence = self.fence_retirement_obligation(parent.as_str(), &mut *session, query);
                Some(fence.await.map_err(ApplyError::Driver)?)
            }
        };
        if let CleanupParent::Refuses = cleanup_parent(accepted) {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        let (observed, update) = (write.observed.clone(), write.update.clone());
        let agents = self.agents();
        let update = agents.update_one(observed, update).session(session);
        update.await.map_err(ApplyError::Driver)
    }
}

/// End a round that sent no commit. A round without a session has nothing to abort.
// formal: core — Abort a started round, repeat a lost one and return every other error. | MongoDB driver | An error of the abort call is ignored, as before. | confirmed_write::rules::unsent_write_step
async fn unsent_round(
    session: Option<&mut ClientSession>,
    error: ApplyError,
) -> Result<Option<UpdateResult>, SandboxStoreError> {
    let step = unsent_write_step(unsent_save(error));
    if let (true, Some(session)) = (step.abort, session) {
        let _ = session.abort_guarded().await;
    }
    match step.end {
        UnsentEnd::Again(_) => Ok(None),
        UnsentEnd::Unavailable(error) => Err(driver(error)),
        UnsentEnd::Refused(refusal) => Err(refusal),
    }
}

// formal: blocked — Keep the error, and ask the shared test whether its round may run again. | MongoDB driver error | One word for each kind. | agent_save::a_lost_round_is_repeated_at_most_five_times
fn unsent_save(error: ApplyError) -> UnsentWrite<SandboxStoreError, Error> {
    match error {
        ApplyError::Driver(error) => UnsentWrite::Driver {
            transient: retryable_body_error(&error),
            error,
        },
        ApplyError::Domain(refusal) => UnsentWrite::Refused(refusal),
    }
}

// formal: core — Save only the revision after the one that the caller read. | BSON | An expected revision that BSON cannot hold is a conflict. | worktrees::rules::permits_save
fn observed_revision(expected: u64, next: u64) -> Result<i64, SandboxStoreError> {
    if !permits_save(expected, next) {
        return Err(SandboxStoreError::Conflict);
    }
    signed(expected, "expected agent revision").map_err(|_| SandboxStoreError::Conflict)
}

/// Select the Agent as the caller read it.
// formal: core — Compare the lineage and the values that other writers own, beside the revision and the log position. | BSON | Each compared field gets the value of the Agent to save. | sandbox_storage::agent_save::rules::agent_save_terms
fn observed_agent(revision: i64, agent: &Agent) -> Result<Document, SandboxStoreError> {
    let terms = agent_save_terms();
    let last_seq = signed(agent.conversation.last_seq, "agent log sequence");
    let mut observed = doc! {
        "_id": agent.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": revision,
        "last_seq": last_seq.map_err(SandboxStoreError::Corrupt)?,
    };
    for marker in terms.absent {
        observed.insert(marker, doc! { "$exists": false });
    }
    let lineage = [
        agent.owner.as_str(),
        agent.sandbox_id.as_str(),
        agent.workspace_id.as_str(),
        agent.worktree_id.as_str(),
    ];
    for ((column, record), id) in terms.lineage.into_iter().zip(lineage) {
        observed.insert(column, id);
        observed.insert(record, id);
    }
    let (work, conversation) = (&agent.work, &agent.conversation);
    let kept = [
        record_title_value(agent),
        listed(&work.worktree_recoveries)?,
        encoded(&agent.profile)?,
        encoded(&conversation.settings)?,
        encoded(&work.resolved_skills)?,
        listed(&work.live_skills)?,
    ];
    observed.extend(terms.kept.into_iter().map(String::from).zip(kept));
    Ok(observed)
}

// formal: core — Expect no stored field for an empty list. | BSON | The caller's encoder supplies the value. | sandbox_storage::agent_save::rules::stored_list
fn listed<T: Serialize>(items: &[T]) -> Result<Bson, SandboxStoreError> {
    let stored = stored_list(items.is_empty(), encoded(&items)?);
    Ok(stored.unwrap_or(Bson::Null))
}

// formal: blocked — Encode one value of the record. | BSON | A value that cannot be encoded is corrupt. | agent_save::an_ordinary_save_is_one_update_of_the_observed_row
fn encoded<T: Serialize>(value: &T) -> Result<Bson, SandboxStoreError> {
    record_bson(value).map_err(SandboxStoreError::Corrupt)
}

// formal: blocked — Report a taken unique value as a duplicate and every other driver error as unavailable. | MongoDB driver error | The kit reads the code. | agent_save::a_failed_round_keeps_its_error
fn driver(error: Error) -> SandboxStoreError {
    if is_duplicate_key(&error) {
        SandboxStoreError::Duplicate
    } else {
        SandboxStoreError::Unavailable(error.to_string())
    }
}
