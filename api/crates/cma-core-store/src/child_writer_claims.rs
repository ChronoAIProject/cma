//! Runtime-writer claims serialized with the owning Sandbox capture marker.

use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::{
    AgentWorkClaimDetail as ClaimDetail, AgentWorkClaimError, SandboxStoreError,
};
use layer2_core::sandbox::{Agent, Sandbox, Workspace};
use layer2_core::AgentId;
use mongodb::bson::{doc, Bson, Document, Timestamp};
use mongodb::{options::ReadConcern, Client, ClientSession};

use crate::agent_log_segments::{writer_commit::rules::stored_exactly, Head, TransactionLogError};
use crate::agent_log_storage::legacy_append::carry_integrity_for_revision;
use crate::agent_title_state::record_title_value;
use crate::child_writer_claim_diagnostics::ClaimDiagnostics;
use crate::initial_worktree_claim;
use crate::sandbox_storage::{
    agent_records::agent_replacement_fields, retirement_receipt::TRANSACTION_ATTEMPTS, signed,
};
use crate::stale_turns::settlement::parent_fence_filter;
use crate::stored_value::{boolean, document, integer, readable, text, StoredNull};
use crate::transaction_terminal::publication::{
    commit_transaction, start_transaction, CommitOutcome,
};
use crate::transaction_terminal::{
    guarded::{with_member_permit, AdmittedTransaction, GuardedSession},
    GuardedTerminal as _,
};
use crate::work_publication::{self, FenceError};
use crate::work_schema::envelope::query;
use crate::worktrees::rules::cas_matched_one;
use crate::CoreStore;
use cma_kit_mongo::{retry::contention_backoff, transactions::is_transient};

pub mod rules;
use rules::{
    adoption_condition, child_claim_terms, child_is_current, claim_is_next, claim_term_path,
    inspection_is_held, parent_answer, start_waits_for_parent, AdoptionCondition, ClaimParent,
    ClaimTerm, ClaimedHead, ExhaustedClaim, InspectionMarker, ParentAnswer,
};

/// Why one attempt of a claim ended before its commit.
pub enum ClaimError {
    Domain(AgentWorkClaimError),
    Driver(mongodb::error::Error, ClaimDetail),
}

impl ClaimError {
    // formal: no decision — Wrap the refusal without a detail.
    pub fn domain(error: SandboxStoreError) -> Self {
        Self::Domain(error.into())
    }

    // formal: no decision — Keep the driver error of a write.
    pub fn driver(error: mongodb::error::Error) -> Self {
        Self::Driver(error, ClaimDetail::Driver)
    }

    // formal: no decision — Keep the driver error of a read.
    pub fn read(error: mongodb::error::Error) -> Self {
        Self::Driver(error, ClaimDetail::Read)
    }
}

/// Why no session was opened for a claim.
pub enum OpenFailure {
    /// The admission of the member took too long.
    Timeout,
    Driver(mongodb::error::Error),
}

/// Open a session for one attempt, with the admission of the member that writes.
pub type OpenClaimSession<C> =
    for<'a> fn(
        &'a C,
        Option<&'a str>,
    )
        -> BoxFuture<'a, Result<(GuardedSession, Option<AdmittedTransaction>), OpenFailure>>;

/// Fence the ownership of the Agent that the running work holds.
pub type FenceClaimOwner<C> =
    for<'a> fn(&'a C, &'a AgentId, &'a mut ClientSession) -> BoxFuture<'a, Result<(), ClaimError>>;

/// The ownership under which a writer claims its Agent. `C` is the store of the application.
pub struct ClaimOwner<C> {
    /// The member that writes for this Agent now.
    pub member: Option<String>,
    pub open: OpenClaimSession<C>,
    pub fence: FenceClaimOwner<C>,
    /// Add the owner to the fields of the claim.
    pub fields: fn(&C, &AgentId, &mut Document) -> Result<(), SandboxStoreError>,
}

/// Whether the adoption of a pending worker log allows a new writer.
pub type AdoptionAllows<C> = for<'a> fn(
    &'a C,
    &'a Document,
    &'a Agent,
    &'a Sandbox,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<bool, TransactionLogError>>;

/// Whether a recent refusal of the owner still holds the next attempt.
pub type RetryIsHeld<C> = for<'a> fn(
    &'a C,
    &'a Agent,
    &'a Sandbox,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<bool, SandboxStoreError>>;

/// What may keep the Agent from a new writer.
pub struct ClaimHolds<C> {
    pub adoption: AdoptionAllows<C>,
    /// The marker of a pending log adoption, and whether this step of the Agent may be adopted.
    pub adoption_marker: fn(&Agent) -> (&'static str, bool),
    pub retry: RetryIsHeld<C>,
    /// The marker of a parked inspection, when this application parks inspections.
    pub inspection_field: Option<&'static str>,
    /// Whether the start of an Agent waits for its parent.
    pub waits_for_parent: bool,
}

/// Prove the segmented log of the Agent. An ordinary log has no head.
pub type ProveLogHead<C> = for<'a> fn(
    &'a C,
    &'a Agent,
    &'a Document,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<Option<Head>, TransactionLogError>>;

/// Carry the proof of this head from the Agent that was read to the claimed one.
pub type CarryLogProof<C> = for<'a> fn(
    &'a C,
    &'a Head,
    &'a Agent,
    &'a Agent,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), TransactionLogError>>;

/// The proof of the segmented log that a claim keeps.
pub struct ClaimLog<C> {
    pub head: ProveLogHead<C>,
    pub carry: CarryLogProof<C>,
}

/// Read the stored records of a claim.
#[derive(Clone, Copy)]
pub struct ClaimReaders {
    pub agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    pub sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    pub create_owns_workspace: fn(&Document, &Workspace) -> bool,
    /// Select the Agent as it was read, with its envelope.
    pub envelope_filter: fn(&Agent, &Document) -> Result<Document, SandboxStoreError>,
}

/// Finish the proof of an uncertain commit even when the caller goes away.
pub type SettleClaim = fn(
    BoxFuture<'static, Result<bool, AgentWorkClaimError>>,
) -> BoxFuture<'static, Result<Result<bool, AgentWorkClaimError>, String>>;

/// What one writer claim borrows from the application. `C` is its store.
pub struct WriterClaim<'c, C> {
    pub store: &'c C,
    pub owner: ClaimOwner<C>,
    pub holds: ClaimHolds<C>,
    pub log: ClaimLog<C>,
    pub readers: ClaimReaders,
    pub settle: SettleClaim,
}

// formal: no decision — Report a failure as unavailable, with its detail.
fn unavailable(error: impl std::fmt::Display, detail: ClaimDetail) -> AgentWorkClaimError {
    AgentWorkClaimError::with_detail(SandboxStoreError::Unavailable(error.to_string()), detail)
}

// formal: core — Claim the Agent in a bounded number of transactions and prove an uncertain commit. | MongoDB session, member admission and driver errors | A conflict of the driver starts again, everything else ends the claim. Also decided by child_writer_claims::rules::start_waits_for_parent. | child_writer_claims::rules::claim_is_next
pub async fn persist_observed<C: Sync>(
    client: &Client,
    store: &CoreStore,
    expected_revision: u64,
    agent: Box<Agent>,
    claim: WriterClaim<'_, C>,
) -> Result<bool, AgentWorkClaimError> {
    if !claim_is_next(expected_revision, agent.revision) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let mut last_transient = None;
    let mut diagnostics = ClaimDiagnostics::start();
    let member = claim.owner.member.as_deref();
    for attempt in 0..TRANSACTION_ATTEMPTS {
        // The previous session has been aborted/dropped before this delay.
        // Keep exhaustion Unavailable: outer claim loops retry domain conflicts
        // and must not multiply this known-abort transaction budget.
        contention_backoff(attempt).await;
        diagnostics.attempt(attempt + 1);
        let (mut session, admission) = match (claim.owner.open)(claim.store, member).await {
            Ok(opened) => opened,
            Err(OpenFailure::Timeout) => {
                return Err(unavailable(
                    "member write admission deadline exceeded",
                    ClaimDetail::Driver,
                ));
            }
            Err(OpenFailure::Driver(error)) => {
                return Err(unavailable(error, ClaimDetail::Driver));
            }
        };
        let outcome = with_member_permit(admission, async {
            if let Err(error) = start_transaction(&mut session).await {
                if is_transient(&error) {
                    last_transient = Some(diagnostics.transient(&error));
                    return Ok(None);
                }
                return Err(unavailable(error, ClaimDetail::Driver));
            }
            match apply(
                store,
                &claim,
                expected_revision,
                &agent,
                &mut session,
                &mut diagnostics,
            )
            .await
            {
                Ok(true) => {}
                Ok(false) => {
                    let _ = session.abort_guarded().await;
                    return Ok(Some(Ok(false)));
                }
                Err(ClaimError::Domain(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(error);
                }
                Err(ClaimError::Driver(error, _)) if is_transient(&error) => {
                    let _ = session.abort_guarded().await;
                    last_transient = Some(diagnostics.transient(&error));
                    return Ok(None);
                }
                Err(ClaimError::Driver(error, detail)) => {
                    let _ = session.abort_guarded().await;
                    return Err(unavailable(error, detail));
                }
            }
            diagnostics.phase = "commit";
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Some(Ok(true))),
                CommitOutcome::Retry(error) => {
                    last_transient = Some(diagnostics.transient(&error));
                    Ok(None)
                }
                CommitOutcome::Unknown(error) => Ok(Some(Err((error, session.operation_time())))),
                CommitOutcome::Failed(error) => Err(unavailable(error, ClaimDetail::Driver)),
            }
        })
        .await?;
        match outcome {
            None => continue,
            Some(Ok(applied)) => return Ok(applied),
            Some(Err((error, operation_time))) => {
                let snapshot_time = operation_time.ok_or_else(|| {
                    unavailable(
                        format!("writer claim commit has no operation time: {error}"),
                        ClaimDetail::Driver,
                    )
                })?;
                let (client, store) = (client.clone(), store.clone());
                let read_agent = claim.readers.agent;
                return (claim.settle)(Box::pin(async move {
                    if reconcile(&client, &store, read_agent, &agent, snapshot_time).await? {
                        Ok(true)
                    } else {
                        Err(unavailable(
                            format!("writer claim commit remained unknown: {error}"),
                            ClaimDetail::Driver,
                        ))
                    }
                }))
                .await
                .map_err(|error| unavailable(error, ClaimDetail::Driver))?;
            }
        }
    }
    let exhausted = ExhaustedClaim {
        waits_for_parent: claim.holds.waits_for_parent,
        only_parent_conflicts: diagnostics.exhausted_on_parent_write_conflicts(),
        status: agent.status,
        untouched: agent.has_no_runtime_effects(),
        operation: agent
            .operation_lease()
            .map(|lease| (lease.op_kind, lease.phase)),
    };
    let detail = if start_waits_for_parent(exhausted) {
        ClaimDetail::WorkspaceWaitParentFenceExhausted {
            revision: expected_revision,
        }
    } else {
        ClaimDetail::RetryExhausted
    };
    Err(unavailable(
        format!(
            "writer claim exhausted its retry budget: {}",
            last_transient.unwrap_or_else(|| "no driver result".into())
        ),
        detail,
    ))
}

// formal: core — Fence the owner, the work and the parent, compare the Agent and write the claim. | MongoDB transaction and BSON | The order of the fences decides which conflict is reported. Also decided by child_writer_claims::rules::child_is_current, worktrees::rules::cas_matched_one. | child_writer_claims::rules::parent_answer
async fn apply<C: Sync>(
    store: &CoreStore,
    claim: &WriterClaim<'_, C>,
    expected_revision: u64,
    agent: &Agent,
    session: &mut ClientSession,
    diagnostics: &mut ClaimDiagnostics,
) -> Result<bool, ClaimError> {
    let WriterClaim {
        store: application,
        owner,
        holds,
        log,
        readers,
        ..
    } = claim;
    (owner.fence)(application, &agent.id, session).await?;
    let sandbox_id = &agent.sandbox_id;
    work_publication::fence_transaction(
        store,
        session,
        readers.create_owns_workspace,
        readers.sandbox,
    )
    .await
    .map_err(fence_error)?;
    diagnostics.phase = "parent_read";
    let parent = store
        .sandboxes()
        .find_one(doc! { "_id": sandbox_id.as_str() })
        .session(&mut *session)
        .await
        .map_err(ClaimError::read)?
        .as_ref()
        .map(readers.sandbox)
        .transpose()
        .map_err(ClaimError::domain)?
        .ok_or(ClaimError::domain(SandboxStoreError::NotFound))?;
    let observed = ClaimParent {
        owner: parent.owner.as_str(),
        agent_owner: agent.owner.as_str(),
        archive_pending: parent.retirement_archive_pending(),
        captured: parent.lifecycle.checkpoint_capture.is_some(),
        status: parent.status,
    };
    match parent_answer(observed) {
        ParentAnswer::NotFound => return Err(ClaimError::domain(SandboxStoreError::NotFound)),
        ParentAnswer::Hold => return Ok(false),
        ParentAnswer::Admit => {}
    }
    let fence = parent_fence_filter(sandbox_id.as_str(), parent.revision)
        .map_err(|_| ClaimError::domain(SandboxStoreError::Conflict))?;
    diagnostics.phase = "parent_fence";
    let fence =
        work_publication::sandbox(fence, sandbox_id.as_str()).map_err(ClaimError::domain)?;
    let locked = store
        .sandboxes()
        .update_one(
            query(fence),
            doc! { "$inc": { "runtime_writer_claim_fence": 1_i64 } },
        )
        .session(&mut *session)
        .await
        .map_err(ClaimError::driver)?;
    if !cas_matched_one(locked.matched_count) {
        return Err(ClaimError::domain(SandboxStoreError::Conflict));
    }
    signed(expected_revision, "writer claim revision")
        .map_err(|_| ClaimError::domain(SandboxStoreError::Conflict))?;
    diagnostics.phase = "child_read";
    let current_row = store
        .agents()
        .find_one(doc! { "_id": agent.id.as_str() })
        .session(&mut *session)
        .await
        .map_err(ClaimError::read)?
        .ok_or(ClaimError::domain(SandboxStoreError::NotFound))?;
    let current = (readers.agent)(&current_row).map_err(ClaimError::domain)?;
    let adopted = (holds.adoption)(application, &current_row, &current, &parent, session)
        .await
        .map_err(custody_error)?;
    if !adopted {
        return Ok(false);
    }
    let held = (holds.retry)(application, &current, &parent, session).await;
    if held.map_err(|error| {
        ClaimError::Domain(AgentWorkClaimError::with_detail(error, ClaimDetail::Read))
    })? {
        return Ok(false);
    }
    let head = ClaimedHead {
        revision: current.revision,
        observed_revision: expected_revision,
        sequence: current.conversation.last_seq,
        claimed_sequence: agent.conversation.last_seq,
    };
    if !child_is_current(head) {
        return Err(ClaimError::domain(SandboxStoreError::Conflict));
    }
    // The numbered claim advances the lease and consumes the inspection
    // marker together. This writer cannot establish that successor.
    if let Some(field) = holds.inspection_field {
        if has_numbered_inspection_hold(&current_row, field).map_err(ClaimError::domain)? {
            return Ok(false);
        }
    }
    diagnostics.phase = "child_validation";
    let head = (log.head)(application, &current, &current_row, session)
        .await
        .map_err(|error| log_error(error, ClaimDetail::Read))?;
    if let Some(head) = head {
        diagnostics.phase = "active_proof_carry";
        (log.carry)(application, &head, &current, agent, session)
            .await
            .map_err(|error| log_error(error, ClaimDetail::Driver))?;
    }
    let envelope = (readers.envelope_filter)(&current, &current_row).map_err(ClaimError::domain)?;
    let filter = child_claim_filter(
        envelope,
        agent,
        &current_row,
        (holds.adoption_marker)(agent),
    )
    .map_err(ClaimError::domain)?;
    let replacement = agent_replacement_fields(agent).map_err(ClaimError::domain)?;
    let mut fields = initial_worktree_claim::fields(agent, Some(&current_row), replacement)
        .map_err(ClaimError::domain)?;
    (owner.fields)(application, &agent.id, &mut fields).map_err(ClaimError::domain)?;
    carry_integrity_for_revision(&current_row, &current, agent, &mut fields)
        .map_err(ClaimError::domain)?;
    diagnostics.phase = "child_write";
    let advanced = store
        .agents()
        .update_one(filter, doc! {"$set": fields})
        .session(session)
        .await
        .map_err(ClaimError::driver)?;
    if !cas_matched_one(advanced.matched_count) {
        return Err(ClaimError::domain(SandboxStoreError::Conflict));
    }
    Ok(true)
}

// formal: blocked — Report a refused work fence without a detail, and keep its driver error. | MongoDB driver errors | Both sides carry errors of other crates. | child_writer_claims::each_failed_step_keeps_its_detail
pub fn fence_error(error: FenceError) -> ClaimError {
    match error {
        FenceError::Domain(error) => ClaimError::domain(error),
        FenceError::Driver(error) => ClaimError::driver(error),
    }
}

// formal: blocked — Mark both failures of the adoption witness as custody of the publication. | MongoDB driver errors | Both sides carry errors of other crates. | child_writer_claims::each_failed_step_keeps_its_detail
pub fn custody_error(error: TransactionLogError) -> ClaimError {
    let detail = ClaimDetail::PublicationCustody;
    match error {
        TransactionLogError::Domain(error) => {
            ClaimError::Domain(AgentWorkClaimError::with_detail(error, detail))
        }
        TransactionLogError::Driver(error) => ClaimError::Driver(error, detail),
    }
}

// formal: blocked — Report a refusal of the Agent log without a detail, and keep its driver error with the given one. | MongoDB driver errors | Both sides carry errors of other crates. | child_writer_claims::each_failed_step_keeps_its_detail
pub fn log_error(error: TransactionLogError, detail: ClaimDetail) -> ClaimError {
    match error {
        TransactionLogError::Domain(error) => ClaimError::domain(error),
        TransactionLogError::Driver(error) => ClaimError::Driver(error, detail),
    }
}

// formal: core — Add each term of the claim to the envelope of the row. | BSON Document | The marker is the adoption field and whether this step may be adopted. Also decided by child_writer_claims::rules::claim_term_path, child_writer_claims::rules::adoption_condition. | child_writer_claims::rules::child_claim_terms
pub fn child_claim_filter(
    mut filter: Document,
    agent: &Agent,
    row: &Document,
    marker: (&'static str, bool),
) -> Result<Document, SandboxStoreError> {
    let sequence = signed(agent.conversation.last_seq, "writer claim Agent log head")
        .map_err(SandboxStoreError::Corrupt)?;
    for term in child_claim_terms() {
        let value = match term {
            ClaimTerm::LastSequence => Bson::from(sequence),
            ClaimTerm::Title => record_title_value(agent),
            ClaimTerm::Absent(_) => doc! {"$exists": false}.into(),
        };
        filter.insert(claim_term_path(term), value);
    }
    let (field, pending) = marker;
    match adoption_condition(pending, row.get(field)) {
        AdoptionCondition::Free => {}
        AdoptionCondition::Same(marker) => {
            filter.insert(field, marker.clone());
        }
        AdoptionCondition::Absent => {
            filter.insert(field, doc! {"$exists": false});
        }
    }
    Ok(filter)
}

/// A claim goes on only when the parked inspection can be read.
// formal: core — Compare the operation of the row with the one that its marker was parked for. | BSON Document | A missing field is absent, a field that cannot be read is corrupt and ends the claim. Also decided by stored_value::rules::readable. | child_writer_claims::rules::inspection_is_held
pub fn has_numbered_inspection_hold(
    row: &Document,
    field: &str,
) -> Result<bool, SandboxStoreError> {
    inspection_marker(row, field)
        .map(inspection_is_held)
        .map_err(|()| SandboxStoreError::Corrupt("invalid parked Agent inspection".into()))
}

/// An ended operation leaves Null in place of its lease. Both stored widths hold a fence.
// formal: core — Read both identities of a parked inspection. | BSON Document | Every unreadable field is refused alike. | stored_value::rules::readable
fn inspection_marker<'a>(row: &'a Document, field: &str) -> Result<InspectionMarker<'a>, ()> {
    const NULL: StoredNull = StoredNull::IsMalformed;
    let lease = readable(document(row.get("op_lease"), StoredNull::IsAbsent), ())?;
    let marker = readable(document(row.get(field), NULL), ())?;
    let held = |name: &str| lease.and_then(|lease| lease.get(name));
    let parked = |name: &str| marker.and_then(|marker| marker.get(name));
    Ok(InspectionMarker {
        operation: readable(text(held("op_id"), NULL), ())?,
        parked_operation: readable(text(parked("operation"), NULL), ())?,
        fence: readable(integer(held("op_fence"), NULL), ())?,
        parked_fence: readable(integer(parked("fence"), NULL), ())?,
        confirmed: readable(boolean(parked("inspection_confirmed"), NULL), ())?,
    })
}

// formal: core — Read the Agent at the time of the commit and compare it with the claim. | MongoDB snapshot session and domain equality | A corrupt row stays an error. | agent_log_segments::writer_commit::rules::stored_exactly
async fn reconcile(
    client: &Client,
    store: &CoreStore,
    read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
    agent: &Agent,
    snapshot_time: Timestamp,
) -> Result<bool, AgentWorkClaimError> {
    let mut session = client
        .start_session()
        .snapshot(true)
        .snapshot_time(snapshot_time)
        .await
        .map_err(|error| unavailable(error, ClaimDetail::Driver))?;
    let document = store
        .agents()
        .find_one(doc! { "_id": agent.id.as_str() })
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(|error| unavailable(error, ClaimDetail::Read))?;
    let stored = document.as_ref().map(read_agent).transpose()?;
    Ok(stored_exactly(
        stored.as_ref(),
        agent,
        <Agent as PartialEq>::eq,
    ))
}
