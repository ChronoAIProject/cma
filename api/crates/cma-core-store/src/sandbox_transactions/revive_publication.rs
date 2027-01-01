//! Publish a verified Revive with its Agents, its credential and its commands.
//!
//! The Agent log, the credential, the deleted directories, the stop of an
//! owner and the usage belong to other owners. They are passed as functions
//! and run in the same transaction.

use std::collections::{BTreeMap, BTreeSet};

use super::operation_completion::SandboxTerminalWrite;
use super::operation_completion_rules::terminal_replay;
use super::operation_phase::{SandboxPhaseStore, SandboxPhases};
use super::operation_phase_rules::fence_refusal;
use super::phase_write::{observe_write, store_error, unavailable};
use super::phase_write_rules::{phase_next, PhaseNext};
use super::retained_agents::rules::publishes_after_scope;
use super::retained_agents::{AgentChange, RetainedAgentCalls};
use super::revive_command_settlement::{
    settle_published_revive_commands, PublishedRevive, RevivedCommandWrites, REVIVE_TRIGGER_COMMAND,
};
use super::{conflict, corrupt, ApplyError};
use crate::agent_log_segments::read_format;
use crate::agent_log_segments::transaction_scope::TransactionScope;
use crate::guarded::check_fence;
use crate::lifecycle_transaction::readback_rules::first_match;
use crate::retained_provider_readback::revive_readback::{
    executing_before_deadline, read_revive_authority, RetainedReviveRecords,
};
use crate::retained_provider_readback::settlement_rules::{
    settled_commit, staged_terminal, SettledCommit, StagedTerminal,
};
use crate::retained_provider_readback::{ReviveBatchDispatch, ReviveCredentialRenewal};
use crate::retained_revive_agents::{retained_agents, RetainedAgentPublication};
use crate::sandbox_custody_validation::{allows_retained_revive_credential, ReviveCredentialCheck};
use crate::transaction_terminal::publication::commit_transaction;
use crate::transaction_terminal::GuardedTerminal as _;
use crate::work_schema::numbered_phase::operation_phase_filter;
use crate::CoreStore;
use cma_kit_mongo::signed;
use cma_operation_runner::fenced_timeout::revive_rules::revive_ready_notification_indices;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext};
use cma_sandbox_domain::home_restore_custody::revive_restore_pin;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::{
    SandboxLifecycleAgentMutation, SandboxLifecycleMutation, SandboxStoreError,
};
use layer2_core::sandbox::{
    Agent, Sandbox, SandboxCredentialAuthority, SandboxCredentialSource, SandboxEvent,
    SandboxEventKind,
};
use layer2_core::{AgentId, SandboxId, SubjectId};
use layer3_adapter::hosted::HostedAttachmentIdentity;
use layer3_adapter::wire::v4::{RetainedDirectoryTombstone, RuntimeIdentity};
use layer3_adapter::RuntimeHandle;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::ClientSession;

pub mod admission;
#[doc(hidden)]
pub mod attachments;
#[doc(hidden)]
pub mod rules;
use attachments::attachment_fields;
use rules::{
    attachment_matches_status, owner_stop_evidence, revive_publishes, revived_agent_is_own,
};

/// The proof that an owner stopped the Agents before the Pause.
pub const PAUSE_PROOF: &str = "op_revive_owner_stop_pause_proof";
const PREDECESSOR: &str = "op_revive_predecessor_operation";
const RECEIPT: &str = "op_revive_receipt_sha256";

type Step<'a, T> = BoxFuture<'a, Result<T, ApplyError>>;

/// The batch that was sent and the answer that came back.
#[derive(Clone, Copy)]
pub struct ReviveReceipt<'a> {
    pub dispatch_sha256: &'a str,
    pub receipt_sha256: &'a str,
}

/// The reviving rows as this publication reads them.
pub struct CurrentRevivePublication {
    pub lease: ActiveOpLease,
    pub sandbox: Sandbox,
    pub agents: Vec<Agent>,
    pub runtime: RuntimeHandle,
    pub receiver: RuntimeIdentity,
    pub credential_renewal: Option<u64>,
}

/// What the answer of the receiver makes of these rows.
pub struct VerifiedRevive {
    pub mutation: SandboxLifecycleMutation,
    pub tombstones: Vec<RetainedDirectoryTombstone>,
    pub attachments: Vec<(AgentId, HostedAttachmentIdentity)>,
    pub reopened: Option<BTreeSet<AgentId>>,
}

/// The evidence that carries the stop of an owner over to the new receiver.
pub struct OwnerStop<'a> {
    pub current: &'a Sandbox,
    pub next: &'a Sandbox,
    pub reopened: &'a BTreeSet<AgentId>,
    pub pause_proof: &'a Bson,
    pub predecessor: &'a ActiveOpLease,
    pub revive: &'a ActiveOpLease,
    pub receipt: ReviveReceipt<'a>,
    pub home: &'a str,
    pub boot: &'a str,
    pub generation: u64,
}

/// A credential in custody without its secret.
pub struct CredentialCustody {
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub source: SandboxCredentialSource,
    pub authority: SandboxCredentialAuthority,
    pub source_is_valid: bool,
    pub connection_matches: bool,
}

/// The steps of the other owners. `C` keeps the credentials and `L` is an
/// audited Agent log.
pub struct RevivePublicationCalls<S, C, L> {
    pub agents: RetainedAgentCalls<S, L>,
    /// Keep the receiver that this Revive replaces in the fields of the row.
    pub keep_receiver: fn(&mut Document, &Sandbox, &ActiveOpLease) -> Result<(), ApplyError>,
    pub carry_owner_stop:
        for<'a, 's> fn(&'a S, &'a mut TransactionScope<'s>, OwnerStop<'a>) -> Step<'a, ()>,
    pub credential: for<'a> fn(
        &'a C,
        &'a mut ClientSession,
        &'a Sandbox,
        u64,
    ) -> Step<'a, Option<CredentialCustody>>,
    pub clear_tombstones: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        &'a Sandbox,
        u64,
        &'a [RetainedDirectoryTombstone],
    ) -> Step<'a, ()>,
    pub append_event: for<'a> fn(
        &'a S,
        &'a mut ClientSession,
        &'a SandboxId,
        String,
        SandboxEventKind,
    ) -> Step<'a, SandboxEvent>,
    /// Wake the workers and the ready Agents after a confirmed publication.
    pub wake: fn(&S, &SandboxId, Vec<AgentId>),
}

/// The reviving row, and the active row that proves an earlier publication.
#[doc(hidden)]
pub struct ReviveRows {
    pub current: Document,
    pub replay: Document,
}

/// The paused Agents of a reviving Sandbox with their rows.
struct PausedAgents {
    rows: Vec<Document>,
    agents: Vec<Agent>,
}

/// The Agents of one publication and what they are bound to.
struct RevivedAgents<'a> {
    current: &'a Sandbox,
    paused: &'a PausedAgents,
    attachments: &'a BTreeMap<AgentId, Document>,
    predecessor: Option<&'a ActiveOpLease>,
}

/// The staged write of the parent and what is reported after its commit.
struct StagedRevive {
    write: SandboxTerminalWrite,
    ready: Vec<AgentId>,
    requested: usize,
    tombstones: usize,
}

/// The reviving row that may be published, and the row of its replay.
#[doc(hidden)]
// formal: blocked — Name the held row before its deadline and the receipt of this answer. | BSON | No choice here. | revive_publication::a_replay_repeats_the_dispatch_and_the_answer
pub fn revive_rows(
    ctx: &OperationContext,
    receipt: ReviveReceipt<'_>,
) -> Result<ReviveRows, SandboxStoreError> {
    let phase = OpExecPhase::Executing;
    let mut replay = operation_phase_filter(SandboxStatus::Active.as_str(), ctx, phase, false)?;
    replay.insert("op_revive_dispatch.payload_sha256", receipt.dispatch_sha256);
    replay.insert(RECEIPT, receipt.receipt_sha256);
    let mut current = operation_phase_filter(SandboxStatus::Reviving.as_str(), ctx, phase, true)?;
    current.insert("$and", [executing_before_deadline()]);
    Ok(ReviveRows { current, replay })
}

/// The operation that parked the Agents, as the admission stored it.
#[doc(hidden)]
// formal: blocked — Decode the stored operation. A row without the field is a conflict. | BSON | No choice here. | revive_publication::a_publication_needs_the_stored_predecessor
pub fn stored_predecessor(row: &Document) -> Result<Option<ActiveOpLease>, ApplyError> {
    let stored = row.get(PREDECESSOR).cloned().ok_or_else(conflict)?;
    bson::deserialize_from_bson(stored).map_err(corrupt)
}

/// The write of the parent and the result that its receipt covers.
#[doc(hidden)]
// formal: blocked — Encode the active Sandbox and everything that its answer proves. | BSON and Layer 2 aggregates | No choice here. A value without a stored form is corrupt. | revive_publication::a_publication_stores_its_answer_and_clears_the_trigger
pub fn revive_write(
    receipt: ReviveReceipt<'_>,
    previous: &Sandbox,
    verified: &VerifiedRevive,
    attachments: &BTreeMap<AgentId, Document>,
    fields: Document,
) -> Result<(Document, Document), ApplyError> {
    let mutation = &verified.mutation;
    let outcomes = mutation
        .agents
        .iter()
        .map(|change| (&change.agent, change.expected_revision, &change.logs))
        .collect::<Vec<_>>();
    let attached = attachments
        .iter()
        .map(|(agent, identity)| {
            doc! {"agent_id": agent.as_str(), "runtime_attachment": identity}
        })
        .collect::<Vec<_>>();
    let update = doc! {"$set": fields, "$unset": {REVIVE_TRIGGER_COMMAND: ""}};
    let companion = doc! {
        "dispatch_sha256": receipt.dispatch_sha256,
        "receipt_sha256": receipt.receipt_sha256,
        "agents": bson::serialize_to_bson(&outcomes).map_err(corrupt)?,
        "attachments": attached,
        "tombstones": bson::serialize_to_bson(&verified.tombstones).map_err(corrupt)?,
        "events": bson::serialize_to_bson(&mutation.events).map_err(corrupt)?,
        "previous_revision": signed(previous.revision, "Sandbox revision").map_err(corrupt)?,
    };
    Ok((update, companion))
}

/// Refuse a credential that is not exactly the published one.
#[doc(hidden)]
// formal: core — Compare custody with the reviving Sandbox and with the authority that it will name. | sandbox_custody_validation::allows_retained_revive_credential
pub fn require_credential(
    stored: &CredentialCustody,
    (current, next): (&Sandbox, &Sandbox),
    authority: &SandboxCredentialAuthority,
) -> Result<(), ApplyError> {
    if allows_retained_revive_credential(
        (stored.sandbox_id.as_str(), stored.owner.as_str()),
        (current.id.as_str(), current.owner.as_str()),
        |check| match check {
            ReviveCredentialCheck::SourceIdentity => stored.source == current.credential.source,
            ReviveCredentialCheck::AuthorityIdentity => stored.authority == *authority,
            ReviveCredentialCheck::SourceMaterial => stored.source_is_valid,
            ReviveCredentialCheck::Connection => stored.connection_matches,
            ReviveCredentialCheck::NextAuthority => {
                next.credential.current.as_ref() == Some(authority)
            }
        },
    ) {
        Ok(())
    } else {
        Err(conflict())
    }
}

/// The rows that the answer of the receiver is compared with.
#[doc(hidden)]
// formal: blocked — Decode the lease of the row and name the receiver of the dispatch. | BSON | No choice here. | revive_publication::the_answer_is_compared_with_the_rows_that_were_read
pub fn current_revive(
    ctx: &OperationContext,
    row: &Document,
    current: &Sandbox,
    agents: &[Agent],
    dispatch: &ReviveBatchDispatch,
) -> Result<CurrentRevivePublication, ApplyError> {
    let lease = row.get_document("op_lease").map_err(corrupt)?.clone();
    Ok(CurrentRevivePublication {
        lease: bson::deserialize_from_document(lease).map_err(corrupt)?,
        sandbox: current.clone(),
        agents: agents.to_vec(),
        credential_renewal: ReviveCredentialRenewal::admitted(row, current)
            .map_err(ApplyError::Domain)?,
        runtime: RuntimeHandle::new(dispatch.runtime_id.clone()),
        receiver: RuntimeIdentity {
            sandbox_id: ctx.resource_id().to_owned(),
            generation: ctx.runtime_generation,
            home_identity: dispatch.home_identity.clone(),
            boot_id: dispatch.boot_id.clone(),
        },
    })
}

/// The Agents that wait for a wake after the commit.
#[doc(hidden)]
// formal: blocked — Select every Ready Agent in publication order. | cross-crate call | cma_operation_runner::fenced_timeout::revive_rules::revive_ready_notification_indices selects the exact indices from the full status sequence. | revive_publication::exactly_the_ready_agents_are_attached
pub fn ready_agents(agents: &[SandboxLifecycleAgentMutation]) -> Vec<AgentId> {
    let statuses: Vec<_> = agents.iter().map(|change| change.agent.status).collect();
    revive_ready_notification_indices(&statuses)
        .into_iter()
        .map(|index| agents[index].agent.id.clone())
        .collect()
}

impl PausedAgents {
    // formal: core — Decode every Agent and refuse one of another Sandbox or owner. | sandbox_transactions::revive_publication::rules::revived_agent_is_own
    fn of<S: RetainedReviveRecords>(
        store: &S,
        rows: Vec<Document>,
        sandbox: &Sandbox,
    ) -> Result<Self, ApplyError> {
        let agents = rows
            .iter()
            .map(|row| store.decode_agent(row))
            .collect::<Result<Vec<_>, _>>()
            .map_err(ApplyError::Domain)?;
        for agent in &agents {
            if !revived_agent_is_own(
                (agent.sandbox_id.as_str(), agent.owner.as_str()),
                (sandbox.id.as_str(), sandbox.owner.as_str()),
            ) {
                return Err(corrupt("retained reopen Agent lineage changed"));
            }
        }
        Ok(Self { rows, agents })
    }

    // formal: core — Find the first Agent with this ID and the row that it was read from. | lifecycle_transaction::readback_rules::first_match
    fn find(&self, id: &AgentId) -> Option<(&Document, &Agent)> {
        let index = first_match(&self.agents, id, |agent: &Agent, id: &AgentId| {
            agent.id == *id
        })?;
        self.rows.get(index).zip(self.agents.get(index))
    }
}

impl CoreStore {
    /// Make a reviving Sandbox active with everything that its receiver proved.
    // formal: blocked — Stage the publication, then commit it or read its unknown commit back. | MongoDB driver and async function | Decided by sandbox_transactions::revive_publication::rules::revive_publishes, retained_provider_readback::settlement_rules::staged_terminal and retained_provider_readback::settlement_rules::settled_commit. | revive_publication::a_foreign_operation_publishes_nothing
    pub async fn publish_retained_revive<S, C, L>(
        &self,
        store: &S,
        ctx: &OperationContext,
        receipt: ReviveReceipt<'_>,
        credential: Option<(&C, &SandboxCredentialAuthority)>,
        verify: impl FnOnce(CurrentRevivePublication) -> Result<VerifiedRevive, SandboxStoreError>,
        calls: &RevivePublicationCalls<S, C, L>,
    ) -> Result<Confirmed<()>, SandboxStoreError>
    where
        S: SandboxPhaseStore + RetainedReviveRecords + RevivedCommandWrites,
        C: Sync,
        L: Send,
    {
        if !revive_publishes(&ctx.resource, ctx.lease.op_kind, ctx.lease.phase) {
            return Ok(Confirmed::Superseded);
        }
        let rows = revive_rows(ctx, receipt)?;
        let phases = SandboxPhases {
            store,
            status: SandboxStatus::Reviving.as_str(),
        };
        let mut session = self
            .database()
            .client()
            .start_session()
            .await
            .map_err(unavailable)?;
        let scope = TransactionScope::start(&mut session)
            .await
            .map_err(unavailable)?;
        let staged = self
            .stage_published_revive(
                &phases,
                scope,
                ctx,
                (rows, receipt, credential),
                verify,
                calls,
            )
            .await;
        let (staged, terminal) = match staged {
            Ok((outcome, terminal)) => (Ok(outcome), terminal),
            Err(error) => (Err(error), None),
        };
        let terminal = match staged_terminal(staged, terminal) {
            StagedTerminal::Commit(terminal) => terminal,
            StagedTerminal::Abort(outcome) => {
                session.abort_guarded().await.map_err(unavailable)?;
                return outcome.map_err(store_error);
            }
        };
        let result = match settled_commit(commit_transaction(&mut session).await) {
            SettledCommit::Applied => Confirmed::Applied(()),
            SettledCommit::ReadBack(error) => {
                phases
                    .confirm_terminal_commit(&session, &terminal.write, error)
                    .await?
            }
            SettledCommit::Unavailable(error) => return Err(unavailable(error)),
        };
        let ready_count = terminal.ready.len();
        (calls.wake)(store, &ctx.sandbox_id, terminal.ready);
        tracing::info!(
            sandbox_id = %ctx.sandbox_id,
            operation_id = %ctx.lease.op_id,
            fence = ctx.lease.op_fence,
            generation = ctx.runtime_generation,
            ready_count,
            failed_count = terminal.requested - ready_count,
            tombstone_count = terminal.tombstones,
            receipt_sha256 = %receipt.receipt_sha256,
            "Revive publication confirmed"
        );
        Ok(result)
    }

    /// Write the parent first. Only its applied write lets the companions follow.
    // formal: blocked — Read the reviving row, verify the answer against it, then write the parent and every companion in order. | MongoDB driver and async function | Decided by sandbox_transactions::operation_phase_rules::fence_refusal, sandbox_transactions::operation_completion_rules::terminal_replay, sandbox_transactions::revive_publication::rules::owner_stop_evidence and cma_sandbox_domain::home_restore_custody::revive_restore_pin. | revive_publication::an_unanswered_read_publishes_nothing
    async fn stage_published_revive<S, C, L>(
        &self,
        phases: &SandboxPhases<'_, S>,
        mut scope: TransactionScope<'_>,
        ctx: &OperationContext,
        (rows, receipt, credential): (
            ReviveRows,
            ReviveReceipt<'_>,
            Option<(&C, &SandboxCredentialAuthority)>,
        ),
        verify: impl FnOnce(CurrentRevivePublication) -> Result<VerifiedRevive, SandboxStoreError>,
        calls: &RevivePublicationCalls<S, C, L>,
    ) -> Result<(Confirmed<()>, Option<StagedRevive>), ApplyError>
    where
        S: SandboxPhaseStore + RetainedReviveRecords + RevivedCommandWrites,
        C: Sync,
        L: Send,
    {
        let store = phases.store;
        let (sandboxes, id) = (self.sandboxes(), ctx.resource_id());
        let row = scope
            .find_one(&sandboxes, rows.current)
            .await
            .map_err(ApplyError::Driver)?;
        let Some(row) = row else {
            // Only a miss needs separate stale-fence classification before replay.
            let fence = check_fence(&sandboxes, scope.session(), id, ctx.lease.op_fence).await?;
            if let Some(refused) = fence_refusal(fence) {
                return Ok((refused, None));
            }
            let replay = scope
                .find_projected(&sandboxes, rows.replay, doc! {"_id": 1})
                .await
                .map_err(ApplyError::Driver)?;
            return Ok((terminal_replay(replay), None));
        };
        let (current, dispatch) = read_revive_authority(
            &row,
            ctx.runtime_generation,
            receipt.dispatch_sha256,
            |row| store.decode_sandbox(row),
        )?;
        if revive_restore_pin(
            current
                .lifecycle
                .home_restore
                .as_deref()
                .map(|restore| (restore.operation_id.as_str(), restore.receipt.is_some())),
            &ctx.lease.op_id,
        ) {
            return Ok((Confirmed::Superseded, None));
        }
        let paused = retained_agents(
            &mut scope,
            &self.agents(),
            doc! {"sandbox_id": id, "status": "paused"},
        )
        .await?;
        let paused = PausedAgents::of(store, paused, &current)?;
        let mut verified = verify(current_revive(
            ctx,
            &row,
            &current,
            &paused.agents,
            &dispatch,
        )?)
        .map_err(ApplyError::Domain)?;
        let answers = std::mem::take(&mut verified.attachments);
        let attachments =
            attachment_fields(&paused.rows, &paused.agents, &verified.mutation, answers)?;
        let predecessor = stored_predecessor(&row)?;
        let next = &verified.mutation.sandbox;
        let mut fields = store.replacement_fields(next).map_err(ApplyError::Domain)?;
        fields.insert(RECEIPT, receipt.receipt_sha256);
        (calls.keep_receiver)(&mut fields, &current, &ctx.lease)?;
        let (update, companion) = revive_write(receipt, &current, &verified, &attachments, fields)?;
        let write = phases
            .prepare_phase_c(ctx, update, companion)
            .map_err(ApplyError::Domain)?;
        let outcome = phases
            .publish_terminal_in_session(&write, scope.session())
            .await?;
        if phase_next(observe_write(&Ok(outcome))) != PhaseNext::Commit {
            return Ok((outcome, None));
        }
        let proof = row.get(PAUSE_PROOF).filter(|proof| **proof != Bson::Null);
        if let Some((reopened, predecessor, pause_proof)) =
            owner_stop_evidence(verified.reopened.as_ref(), predecessor.as_ref(), proof)
        {
            let stop = OwnerStop {
                current: &current,
                next,
                reopened,
                pause_proof,
                predecessor,
                revive: &ctx.lease,
                receipt,
                home: &dispatch.home_identity,
                boot: &dispatch.boot_id,
                generation: ctx.runtime_generation,
            };
            (calls.carry_owner_stop)(store, &mut scope, stop).await?;
        }
        let mutation = &verified.mutation;
        let agents = RevivedAgents {
            current: &current,
            paused: &paused,
            attachments: &attachments,
            predecessor: predecessor.as_ref(),
        };
        let session = self
            .publish_revived_agents(store, scope, ctx, mutation, (agents, credential), calls)
            .await?;
        (calls.clear_tombstones)(
            store,
            session,
            next,
            ctx.lease.op_fence,
            &verified.tombstones,
        )
        .await?;
        let revive = PublishedRevive {
            sandbox_id: &ctx.sandbox_id,
            op_id: &ctx.lease.op_id,
            op_fence: ctx.lease.op_fence,
        };
        settle_published_revive_commands(store, session, revive, mutation, &row).await?;
        store.record_saved(session, next, current.revision).await?;
        for event in &mutation.events {
            let at = mutation.appended_at.clone();
            (calls.append_event)(store, session, &next.id, at, event.clone()).await?;
        }
        let staged = StagedRevive {
            write,
            ready: ready_agents(&mutation.agents),
            requested: mutation.agents.len(),
            tombstones: verified.tombstones.len(),
        };
        Ok((outcome, Some(staged)))
    }

    /// Publish the segmented Agents in the scope, check the credential, and
    /// then publish the other Agents in the session that the scope returns.
    // formal: blocked — Publish every Agent with the attachment that its status requires. | MongoDB transaction | Decided by sandbox_transactions::revive_publication::rules::attachment_matches_status and sandbox_transactions::retained_agents::rules::publishes_after_scope. | revive_publication::exactly_the_ready_agents_are_attached
    async fn publish_revived_agents<'session, S, C, L>(
        &self,
        store: &S,
        mut scope: TransactionScope<'session>,
        ctx: &OperationContext,
        mutation: &SandboxLifecycleMutation,
        (agents, credential): (RevivedAgents<'_>, Option<(&C, &SandboxCredentialAuthority)>),
        calls: &RevivePublicationCalls<S, C, L>,
    ) -> Result<&'session mut ClientSession, ApplyError>
    where
        S: SandboxPhaseStore + RetainedReviveRecords,
        C: Sync,
        L: Send,
    {
        let (lease, next) = (&ctx.lease, &mutation.sandbox);
        let mut later = Vec::new();
        for change in &mutation.agents {
            let (row, current) = agents.paused.find(&change.agent.id).ok_or_else(conflict)?;
            let attachment = agents.attachments.get(&current.id);
            if !attachment_matches_status(attachment.is_some(), change.agent.status) {
                return Err(conflict());
            }
            let publication =
                RetainedAgentPublication::Revive(attachment, &lease.op_id, agents.predecessor);
            let agent = AgentChange {
                current,
                change,
                at: &mutation.appended_at,
            };
            if publishes_after_scope(read_format(row).map_err(ApplyError::Domain)?) {
                later.push((row, agent, publication));
            } else {
                self.publish_retained_agent(
                    store,
                    &mut scope,
                    lease,
                    agent,
                    publication,
                    &calls.agents,
                )
                .await?;
            }
        }
        let session = scope.release();
        if let Some((credentials, authority)) = credential {
            let sandboxes = (agents.current, next);
            let generation = authority.generation;
            let stored = (calls.credential)(credentials, session, agents.current, generation)
                .await?
                .ok_or_else(conflict)?;
            require_credential(&stored, sandboxes, authority)?;
        }
        for (row, agent, publication) in later {
            self.publish_unsegmented_agent(store, session, row, agent, publication, &calls.agents)
                .await?;
        }
        Ok(session)
    }
}
