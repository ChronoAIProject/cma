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
use rules::{agent_save_route, agent_save_terms, stored_list, AgentChange, AgentSaveRoute};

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
        if let Some(parent) = parent {
            let fence = self.fence_retirement_obligation(parent.as_str(), &mut *session, query);
            if !fence.await.map_err(ApplyError::Driver)? {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
        }
        let (observed, update) = (write.observed.clone(), write.update.clone());
        let agents = self.agents();
        let update = agents.update_one(observed, update).session(session);
        update.await.map_err(ApplyError::Driver)
    }
}

/// End a round that sent no commit. A round without a session has nothing to abort.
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

fn unsent_save(error: ApplyError) -> UnsentWrite<SandboxStoreError, Error> {
    match error {
        ApplyError::Driver(error) => UnsentWrite::Driver {
            transient: retryable_body_error(&error),
            error,
        },
        ApplyError::Domain(refusal) => UnsentWrite::Refused(refusal),
    }
}

fn observed_revision(expected: u64, next: u64) -> Result<i64, SandboxStoreError> {
    if !permits_save(expected, next) {
        return Err(SandboxStoreError::Conflict);
    }
    signed(expected, "expected agent revision").map_err(|_| SandboxStoreError::Conflict)
}

/// Select the Agent as the caller read it.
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

fn listed<T: Serialize>(items: &[T]) -> Result<Bson, SandboxStoreError> {
    let stored = stored_list(items.is_empty(), encoded(&items)?);
    Ok(stored.unwrap_or(Bson::Null))
}

fn encoded<T: Serialize>(value: &T) -> Result<Bson, SandboxStoreError> {
    record_bson(value).map_err(SandboxStoreError::Corrupt)
}

fn driver(error: Error) -> SandboxStoreError {
    if is_duplicate_key(&error) {
        SandboxStoreError::Duplicate
    } else {
        SandboxStoreError::Unavailable(error.to_string())
    }
}
