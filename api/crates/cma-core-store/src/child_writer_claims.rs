//! Runtime-writer claims serialized with the owning Sandbox capture marker.

use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    AgentWorkClaimDetail as ClaimDetail, AgentWorkClaimError, SandboxStoreError,
};
use layer2_core::sandbox::{Agent, AgentStatus, Sandbox, SandboxStatus, Workspace};
use layer2_core::AgentId;
use mongodb::bson::{doc, Bson, Document, Timestamp};
use mongodb::{options::ReadConcern, Client, ClientSession};

use crate::agent_log_segments::{Head, TransactionLogError};
use crate::agent_title_state::record_title_value;
use crate::child_writer_claim_diagnostics::ClaimDiagnostics;
use crate::initial_worktree_claim;
use crate::sandbox_storage::{
    agent_records::agent_replacement_fields, retirement_receipt::TRANSACTION_ATTEMPTS, signed,
};
use crate::stale_turns::settlement::parent_fence_filter;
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
    inspection_is_held, parent_answer, start_waits_for_parent, stored_agent_proves_claim,
    AdoptionCondition, ClaimParent, ClaimTerm, ClaimedHead, ExhaustedClaim, InspectionMarker,
    ParentAnswer,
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

/// What the application lends: the admission of its member, its fences, its log proofs and its readers.
pub trait WriterClaimPort: Clone + Send + Sync + 'static {
    /// The member that writes for this Agent now.
    fn owner_member(&self, agent: &AgentId) -> Option<String>;
    fn open_session<'a>(
        &'a self,
        member: Option<&'a str>,
    ) -> BoxFuture<'a, Result<(GuardedSession, Option<AdmittedTransaction>), OpenFailure>>;
    fn read_agent(document: &Document) -> Result<Agent, SandboxStoreError>;
    fn read_sandbox(document: &Document) -> Result<Sandbox, SandboxStoreError>;
    fn create_owns_workspace(row: &Document, workspace: &Workspace) -> bool;
    /// Fence the ownership of the Agent that the running work holds.
    fn fence_effect<'a>(
        &'a self,
        agent: &'a AgentId,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), ClaimError>>;
    /// Whether the adoption of a pending worker log allows a new writer.
    fn fence_adoption<'a>(
        &'a self,
        row: &'a Document,
        current: &'a Agent,
        parent: &'a Sandbox,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<bool, TransactionLogError>>;
    /// Whether a recent refusal of the owner still holds the next attempt.
    fn retry_is_held<'a>(
        &'a self,
        current: &'a Agent,
        parent: &'a Sandbox,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<bool, SandboxStoreError>>;
    /// The marker of a parked inspection, when this application parks inspections.
    fn inspection_field(&self) -> Option<&'static str>;
    /// Whether the start of an Agent waits for its parent.
    fn waits_for_parent(&self) -> bool;
    /// Prove the segmented log of the Agent. An ordinary log has no head.
    fn log_head<'a>(
        &'a self,
        current: &'a Agent,
        row: &'a Document,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<Head>, TransactionLogError>>;
    fn carry_log_proof<'a>(
        &'a self,
        head: &'a Head,
        current: &'a Agent,
        claimed: &'a Agent,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), TransactionLogError>>;
    /// Select the Agent as it was read, with its envelope.
    fn envelope_filter(current: &Agent, row: &Document) -> Result<Document, SandboxStoreError>;
    /// The marker of a pending log adoption, and whether this step of the Agent may be adopted.
    fn adoption_marker(claimed: &Agent) -> (&'static str, bool);
    fn owner_fields(&self, agent: &AgentId, fields: &mut Document)
        -> Result<(), SandboxStoreError>;
    fn carry_integrity(
        row: &Document,
        current: &Agent,
        claimed: &Agent,
        fields: &mut Document,
    ) -> Result<(), SandboxStoreError>;
    /// Finish the proof of an uncertain commit even when the caller goes away.
    fn settle(
        proof: BoxFuture<'static, Result<bool, AgentWorkClaimError>>,
    ) -> BoxFuture<'static, Result<Result<bool, AgentWorkClaimError>, String>>;
}

// formal: no decision — Report a failure as unavailable, with its detail.
fn unavailable(error: impl std::fmt::Display, detail: ClaimDetail) -> AgentWorkClaimError {
    AgentWorkClaimError::with_detail(SandboxStoreError::Unavailable(error.to_string()), detail)
}

// formal: core — Claim the Agent in a bounded number of transactions and prove an uncertain commit. | MongoDB session, member admission and driver errors | A conflict of the driver starts again, everything else ends the claim. Also decided by child_writer_claims::rules::start_waits_for_parent. | child_writer_claims::rules::claim_is_next
pub async fn persist_observed<P: WriterClaimPort>(
    client: &Client,
    store: &CoreStore,
    port: &P,
    expected_revision: u64,
    agent: Box<Agent>,
) -> Result<bool, AgentWorkClaimError> {
    if !claim_is_next(expected_revision, agent.revision) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let mut last_transient = None;
    let mut diagnostics = ClaimDiagnostics::start();
    let member = port.owner_member(&agent.id);
    for attempt in 0..TRANSACTION_ATTEMPTS {
        // The previous session has been aborted/dropped before this delay.
        // Keep exhaustion Unavailable: outer claim loops retry domain conflicts
        // and must not multiply this known-abort transaction budget.
        contention_backoff(attempt).await;
        diagnostics.attempt(attempt + 1);
        let (mut session, admission) = match port.open_session(member.as_deref()).await {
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
                port,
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
                return P::settle(Box::pin(async move {
                    if reconcile::<P>(&client, &store, &agent, snapshot_time).await? {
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
        waits_for_parent: port.waits_for_parent(),
        only_parent_conflicts: diagnostics.exhausted_on_parent_write_conflicts(),
        starting: agent.status == AgentStatus::Starting,
        untouched: agent.has_no_runtime_effects(),
        executes_start: agent.operation_lease().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::StartAgent && lease.phase == OpExecPhase::Executing
        }),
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
async fn apply<P: WriterClaimPort>(
    store: &CoreStore,
    port: &P,
    expected_revision: u64,
    agent: &Agent,
    session: &mut ClientSession,
    diagnostics: &mut ClaimDiagnostics,
) -> Result<bool, ClaimError> {
    port.fence_effect(&agent.id, session).await?;
    let sandbox_id = &agent.sandbox_id;
    work_publication::fence_transaction(store, session, P::create_owns_workspace, P::read_sandbox)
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
        .map(P::read_sandbox)
        .transpose()
        .map_err(ClaimError::domain)?
        .ok_or(ClaimError::domain(SandboxStoreError::NotFound))?;
    let observed = ClaimParent {
        same_owner: parent.owner == agent.owner,
        archive_pending: parent.retirement_archive_pending(),
        captured: parent.lifecycle.checkpoint_capture.is_some(),
        rotating: parent.status == SandboxStatus::Rotating,
        restored: parent.restored_connection_is_ready(agent),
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
    let current = P::read_agent(&current_row).map_err(ClaimError::domain)?;
    let adopted = port
        .fence_adoption(&current_row, &current, &parent, session)
        .await
        .map_err(custody_error)?;
    if !adopted {
        return Ok(false);
    }
    let held = port.retry_is_held(&current, &parent, session).await;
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
    if let Some(field) = port.inspection_field() {
        if has_numbered_inspection_hold(&current_row, field) {
            return Ok(false);
        }
    }
    diagnostics.phase = "child_validation";
    let head = port
        .log_head(&current, &current_row, session)
        .await
        .map_err(|error| log_error(error, ClaimDetail::Read))?;
    if let Some(head) = head {
        diagnostics.phase = "active_proof_carry";
        port.carry_log_proof(&head, &current, agent, session)
            .await
            .map_err(|error| log_error(error, ClaimDetail::Driver))?;
    }
    let envelope = P::envelope_filter(&current, &current_row).map_err(ClaimError::domain)?;
    let filter = child_claim_filter(envelope, agent, &current_row, P::adoption_marker(agent))
        .map_err(ClaimError::domain)?;
    let replacement = agent_replacement_fields(agent).map_err(ClaimError::domain)?;
    let mut fields = initial_worktree_claim::fields(agent, Some(&current_row), replacement)
        .map_err(ClaimError::domain)?;
    port.owner_fields(&agent.id, &mut fields)
        .map_err(ClaimError::domain)?;
    P::carry_integrity(&current_row, &current, agent, &mut fields).map_err(ClaimError::domain)?;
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

// formal: core — Compare the operation of the row with the one that its marker was parked for. | BSON Document | A missing or wrongly typed field counts as absent. | child_writer_claims::rules::inspection_is_held
pub fn has_numbered_inspection_hold(row: &Document, field: &str) -> bool {
    let (Ok(lease), Ok(marker)) = (row.get_document("op_lease"), row.get_document(field)) else {
        return false;
    };
    inspection_is_held(InspectionMarker {
        operation: lease.get_str("op_id").ok(),
        parked_operation: marker.get_str("operation").ok(),
        fence: lease.get_i64("op_fence").ok(),
        parked_fence: marker.get_i64("fence").ok(),
        confirmed: marker.get_bool("inspection_confirmed").unwrap_or(false),
    })
}

// formal: core — Read the Agent at the time of the commit and compare it with the claim. | MongoDB snapshot session and domain equality | A corrupt row stays an error. | child_writer_claims::rules::stored_agent_proves_claim
async fn reconcile<P: WriterClaimPort>(
    client: &Client,
    store: &CoreStore,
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
    let stored = document.as_ref().map(P::read_agent).transpose()?;
    Ok(stored_agent_proves_claim(
        stored.map(|stored| stored == *agent),
    ))
}
