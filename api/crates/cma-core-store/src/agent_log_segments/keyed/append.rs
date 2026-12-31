//! Append one entry under a durable claim. Admission and staging precede the publication
//! transaction; an unknown publication outcome never starts another append.
use cma_kit_mongo::transactions::is_transient;
use layer2_core::{
    ids::AgentId,
    sandbox::{
        store::{AgentLogPublicationIdentity, SandboxStoreError},
        Agent, AgentLogEntry, AgentLogKind,
    },
};
use mongodb::{
    bson::{doc, spec::BinarySubtype, Binary, Document},
    error::{Error, UNKNOWN_TRANSACTION_COMMIT_RESULT},
    options::ReadConcern,
    ClientSession,
};
use std::{future::Future, slice::from_ref};

use super::{
    after_unknown,
    claim::{ensure_clear, Claim},
    domain, driver, prepare,
    rules::admission_kind,
    Attempt,
};
use crate::{
    agent_log_segments::{
        capture::capture_transaction,
        publication::{result_digest, PublicationIdentity},
        read_format,
        read_observation::ReadPort,
        reads::certified::read_head,
        transaction_scope::{TransactionIdentity, TransactionScope},
        writer_admission::{Admission, AdmissionKind},
        writer_bootstrap::BootstrapPlan,
        writer_commit::{self, AggregateUpdate, PublicationInput, PublicationStore},
        writer_plan::{needs_normal_rollover, AppendCapacity},
        writer_readback::replay,
        TransactionLogError,
    },
    agent_log_storage::{
        appended_event::{
            appended_event,
            rules::{carries_checkpoint, enqueues_suggestions},
            EnqueueSuggestions,
        },
        legacy_proof::rules::agent_unchanged,
    },
    conversation_checkpoint_storage::carry_fields,
    conversation_terminal_text::rules::next_sequence,
    sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS,
    transaction_terminal::{
        publication::{commit_transaction_with_refusal, CommitOutcome, PrecommitRefusal},
        GuardedTerminal,
    },
};

#[doc(hidden)]
pub mod rules;
use rules::{
    commit_end, start_end, step_end, CommitEnd, DriverFault, Sent, StartEnd, Step, StepEnd,
    StepFault,
};

// formal: core — Accept only a complete request. | BSON | Encode the caller's digest without changing it. | agent_log_storage::publication_admission::rules::request_valid
fn requested(
    identity: &AgentLogPublicationIdentity,
) -> Result<PublicationIdentity, SandboxStoreError> {
    let operation = PublicationIdentity {
        key: identity.key.clone(),
        fingerprint: Binary {
            subtype: BinarySubtype::Generic,
            bytes: identity.fingerprint.to_vec(),
        },
        appended_at: identity.appended_at.clone(),
    };
    PublicationIdentity::validate(&operation)?;
    Ok(operation)
}

/// Append this entry once. The writer lock is taken after the request is checked and held to the end.
// formal: blocked — Repeat an attempt that kept nothing. | async MongoDB calls | rules::start_end, rules::step_end and rules::commit_end alone let another attempt start. | agent_log_keyed_publication::an_append_ends_when_its_attempts_are_used
pub async fn append<S: PublicationStore<Identity = TransactionIdentity>, G>(
    store: &S,
    writer: impl Future<Output = G>,
    id: &AgentId,
    identity: &AgentLogPublicationIdentity,
    kind: &AgentLogKind,
    enqueue: EnqueueSuggestions<S>,
) -> Result<AgentLogEntry, SandboxStoreError> {
    let operation = requested(identity)?;
    let _writer = writer.await;
    for _ in 0..TRANSACTION_ATTEMPTS {
        if let Some(entry) = attempt(store, id, &operation, kind, enqueue).await? {
            return Ok(entry);
        }
    }
    Err(SandboxStoreError::Unavailable(
        "keyed Agent log publication exhausted its known-abort retry budget".into(),
    ))
}

/// No result means that nothing was kept and another attempt may start.
// formal: blocked — Run the steps of one attempt in their order. | async MongoDB calls | Every failed step names its own rule. Suggestions follow enqueues_suggestions. | agent_log_keyed_publication::an_append_ends_when_its_attempts_are_used
async fn attempt<S: PublicationStore<Identity = TransactionIdentity>>(
    store: &S,
    id: &AgentId,
    operation: &PublicationIdentity,
    kind: &AgentLogKind,
    enqueue: EnqueueSuggestions<S>,
) -> Result<Option<AgentLogEntry>, SandboxStoreError> {
    if let Some(entry) = replay(store, id, operation, kind).await? {
        return Ok(Some(entry));
    }
    ensure_clear(store, id).await?;
    let (current, entry, admission) = source(store, id, operation, kind).await?;
    let (admission, bootstrap) = prepare(store, &current, operation, admission).await?;
    let mut session = match store.client().start_session().await {
        Ok(session) => session,
        Err(error) => {
            return match start_end(driver_fault(&error), None) {
                StartEnd::Again => Ok(None),
                StartEnd::Refuse(refusal) => Err(refusal),
                StartEnd::Keep => Err(driver(error)),
            }
        }
    };
    // Starting may fence work and establish the transaction snapshot. The
    // independently durable marker must exist before that snapshot begins.
    let claimed = Claimed {
        store,
        operation,
        entry: &entry,
        claim: Claim::acquire(store, &current, operation, &entry).await?,
    };
    let mut scope = match TransactionScope::start(&mut session).await {
        Ok(scope) => scope,
        Err(error) => return claimed.failed_start(session, error).await.map(|()| None),
    };
    let written = async {
        claimed.claim.consume(store, &mut scope).await?;
        let (admission, bootstrap) = (admission.as_ref(), bootstrap.as_ref());
        claimed
            .publish(&mut scope, &current, admission, bootstrap)
            .await
    }
    .await;
    // All captured/prepared capabilities are consumed before raw-session
    // domain work. Any domain error still aborts the entire transaction.
    let session = scope.release();
    let attempted = match written {
        Ok(attempted) => attempted,
        Err(error) => return claimed.failed_publication(session, error).await,
    };
    if enqueues_suggestions(appended_event(&entry.kind)) {
        if let Err(error) = enqueue(store, &attempted.next, from_ref(&entry), session).await {
            return claimed.failed_enqueue(session, error).await.map(|()| None);
        }
    }
    claimed.commit(session, &attempted).await
}

/// The Agent of one snapshot, its next entry and the admission that its log needs.
// formal: core — Ask for an activation or a rollover, or for no admission. | MongoDB driver | Read the Agent and its head in one snapshot. The rollover names its own rule. | agent_log_segments::keyed::rules::admission_kind
#[doc(hidden)]
pub async fn source<S: PublicationStore>(
    store: &S,
    id: &AgentId,
    operation: &PublicationIdentity,
    kind: &AgentLogKind,
) -> Result<(Agent, AgentLogEntry, Option<AdmissionKind>), SandboxStoreError> {
    let mut snapshot = store
        .client()
        .start_session()
        .snapshot(true)
        .await
        .map_err(driver)?;
    let row = store
        .agents()
        .find_one(doc! {"_id":id.as_str()})
        .read_concern(ReadConcern::snapshot())
        .session(&mut snapshot)
        .await
        .map_err(driver)?
        .ok_or(SandboxStoreError::NotFound)?;
    let current = S::Reads::read_agent(&row)?;
    let entry = next_entry(&current, id, operation, kind)?;
    let rollover = if read_format(&row)?.is_some() {
        let head = read_head(store, &row, &mut snapshot, true)
            .await
            .map_err(domain)?;
        let turn = current.conversation.active_turn;
        Some(needs_normal_rollover(&head, from_ref(&entry), turn)?)
    } else {
        None
    };
    Ok((current, entry, admission_kind(rollover)))
}

// formal: core — Give the entry the position after the last one. | layer2_core AgentLogEntry | A full log is a sequence conflict. | conversation_terminal_text::rules::next_sequence
fn next_entry(
    current: &Agent,
    id: &AgentId,
    operation: &PublicationIdentity,
    kind: &AgentLogKind,
) -> Result<AgentLogEntry, SandboxStoreError> {
    Ok(AgentLogEntry {
        agent_id: id.clone(),
        seq: next_sequence(current.conversation.last_seq)
            .ok_or(SandboxStoreError::SequenceConflict)?,
        appended_at: operation.appended_at.clone(),
        kind: kind.clone(),
    })
}

/// One entry whose durable claim is stored. The claim is released only after a known abort.
#[doc(hidden)]
pub struct Claimed<'a, S> {
    pub store: &'a S,
    pub operation: &'a PublicationIdentity,
    pub entry: &'a AgentLogEntry,
    pub claim: Claim,
}

impl<S: PublicationStore<Identity = TransactionIdentity>> Claimed<'_, S> {
    /// A typed start refusal precedes consumption and publication; no commit or
    /// protected effect can have been sent. Unknown driver results still retain
    /// this exact durable claim.
    // formal: core — Release the claim of a transaction that never started. | MongoDB driver | Abort first. The driver supplies the labels and the typed refusal. | agent_log_segments::keyed::append::rules::start_end
    pub async fn failed_start(
        &self,
        mut session: ClientSession,
        error: Error,
    ) -> Result<(), SandboxStoreError> {
        let refusal = error.get_custom::<SandboxStoreError>().cloned();
        match start_end(driver_fault(&error), refusal) {
            StartEnd::Again => {
                let _ = session.abort_guarded().await;
                self.claim.release_known_abort(self.store).await?;
                drop(session);
                tokio::task::yield_now().await;
                Ok(())
            }
            StartEnd::Refuse(refusal) => {
                let _ = session.abort_guarded().await;
                self.claim.release_known_abort(self.store).await?;
                Err(refusal)
            }
            StartEnd::Keep => Err(driver(error)),
        }
    }

    // formal: core — Write only above the unchanged Agent of the claim. | MongoDB driver | Capture, plan and persist in the caller's transaction. They name their own rules. | agent_log_storage::legacy_proof::rules::agent_unchanged
    async fn publish(
        &self,
        scope: &mut TransactionScope<'_>,
        current: &Agent,
        admission: Option<&Admission>,
        bootstrap: Option<&BootstrapPlan>,
    ) -> Result<Attempt, TransactionLogError> {
        let filter = doc! {"_id":current.id.as_str()};
        let row = scope
            .find_one(self.store.agents(), filter.clone())
            .await
            .map_err(TransactionLogError::Driver)?
            .ok_or(SandboxStoreError::NotFound)?;
        let stored = S::Reads::read_agent(&row)?;
        if !agent_unchanged(&stored, current, <Agent as PartialEq>::eq) {
            return Err(SandboxStoreError::Conflict.into());
        }
        let captured = capture_transaction(self.store, current, scope).await?;
        let mut next = current.clone();
        next.conversation.last_seq = self.entry.seq;
        let plan = writer_commit::prepare(
            self.store,
            scope,
            &captured,
            PublicationInput {
                operation: self.operation,
                current,
                next: &next,
                logs: from_ref(self.entry),
                capacity: AppendCapacity::Normal,
                result_digest: result_digest(self.entry)?,
            },
            bootstrap,
            admission,
        )
        .await?;
        let fields = self.fields(&row, current, &next)?;
        let update = AggregateUpdate { filter, fields };
        let publication = writer_commit::persist(self.store, scope, plan, update).await?;
        Ok(Attempt { next, publication })
    }

    // formal: core — Carry the message checkpoint with every event but a reply. | BSON encoding of a Layer 2 Agent | The checkpoint names its own rule. | agent_log_storage::appended_event::rules::carries_checkpoint
    fn fields(
        &self,
        row: &Document,
        current: &Agent,
        next: &Agent,
    ) -> Result<Document, SandboxStoreError> {
        let mut fields = S::replacement_fields(next)?;
        if carries_checkpoint(appended_event(&self.entry.kind)) {
            carry_fields(row, current, next, &mut fields)?;
        }
        Ok(fields)
    }

    /// An entry that another request of the same identity stored answers this one.
    // formal: core — Keep the claim of an unknown result and release every other one. | MongoDB driver | An acknowledged abort comes first. No result lets another attempt start. | agent_log_segments::keyed::append::rules::step_end
    pub async fn failed_publication(
        &self,
        session: &mut ClientSession,
        error: TransactionLogError,
    ) -> Result<Option<AgentLogEntry>, SandboxStoreError> {
        let end = step_end(Step::Publish, step_fault(&error));
        if matches!(end, StepEnd::Keep) {
            let _ = session.abort_guarded().await;
            return Err(domain(error));
        }
        session.abort_guarded().await.map_err(driver)?;
        self.claim.release_known_abort(self.store).await?;
        let AgentLogEntry { agent_id, kind, .. } = self.entry;
        if let Some(entry) = replay(self.store, agent_id, self.operation, kind).await? {
            return Ok(Some(entry));
        }
        if matches!(end, StepEnd::Again) {
            tokio::task::yield_now().await;
            return Ok(None);
        }
        Err(domain(error))
    }

    // formal: core — Keep the claim of an unknown result and release every other one. | MongoDB driver | No commit was sent, so the abort is known. | agent_log_segments::keyed::append::rules::step_end
    pub async fn failed_enqueue(
        &self,
        session: &mut ClientSession,
        error: TransactionLogError,
    ) -> Result<(), SandboxStoreError> {
        let _ = session.abort_guarded().await;
        let end = step_end(Step::Enqueue, step_fault(&error));
        if matches!(end, StepEnd::Keep) {
            return Err(domain(error));
        }
        self.claim.release_known_abort(self.store).await?;
        if matches!(end, StepEnd::Again) {
            tokio::task::yield_now().await;
            return Ok(());
        }
        Err(domain(error))
    }

    /// No result means that the commit is known to be aborted.
    // formal: core — Answer a stored commit, read an unknown one back and release only a known abort. | MongoDB driver | The read-back names its own rule, settle. | agent_log_segments::keyed::append::rules::commit_end
    pub async fn commit(
        &self,
        session: &mut ClientSession,
        attempted: &Attempt,
    ) -> Result<Option<AgentLogEntry>, SandboxStoreError> {
        let (store, entry) = (self.store, self.entry);
        match commit_end(sent(commit_transaction_with_refusal(session).await)) {
            CommitEnd::Stored => Ok(Some(entry.clone())),
            CommitEnd::Again => {
                // TransientTransactionError positively establishes KnownAbort.
                let _ = session.abort_guarded().await;
                self.claim.release_known_abort(store).await?;
                Ok(None)
            }
            CommitEnd::ReadBack => {
                let at = session.operation_time();
                after_unknown(store, self.operation, entry, attempted, at)
                    .await
                    .map(Some)
            }
            CommitEnd::Refuse(refusal) => {
                self.claim.release_known_abort(store).await?;
                Err(refusal)
            }
            CommitEnd::Keep(error) => Err(driver(error)),
        }
    }
}

// formal: blocked — Read the two labels that tell what became of a transaction. | MongoDB driver error | Decided by start_end and step_end from this view. | agent_log_keyed_publication::a_fault_keeps_its_labels
#[doc(hidden)]
pub fn driver_fault(error: &Error) -> DriverFault {
    DriverFault {
        unknown: error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT),
        transient: is_transient(error),
    }
}

// formal: blocked — Tell a conflict from another refusal and from a driver error. | layer2_core SandboxStoreError and MongoDB driver error | Decided by step_end from this view. | agent_log_keyed_publication::a_fault_keeps_its_labels
#[doc(hidden)]
pub fn step_fault(error: &TransactionLogError) -> StepFault {
    match error {
        TransactionLogError::Domain(SandboxStoreError::Conflict) => StepFault::Conflict,
        TransactionLogError::Domain(_) => StepFault::Refused,
        TransactionLogError::Driver(error) => StepFault::Driver(driver_fault(error)),
    }
}

// formal: blocked — Name each answer of the commit and its refusals before it. | Terminal enums of driver and domain errors | Decided by commit_end from this view. | agent_log_keyed_publication::a_commit_keeps_its_answer
#[doc(hidden)]
pub fn sent(commit: Result<CommitOutcome, PrecommitRefusal>) -> Sent<SandboxStoreError, Error> {
    match commit {
        Ok(outcome) => Sent::Answered(outcome),
        Err(PrecommitRefusal::Aborted(refusal)) => Sent::Aborted(refusal),
        Err(PrecommitRefusal::AbortUnacknowledged(error)) => Sent::Unacknowledged(error),
    }
}
