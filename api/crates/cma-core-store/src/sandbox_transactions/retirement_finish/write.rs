//! Write a retirement seal: with the parent in one ordered batch, or after the children
//! when an older debt has moved the fence of the parent in this transaction.

use cma_kit_mongo::unsigned;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{SandboxEvent, SandboxEventKind};
use layer2_core::SandboxId;
use mongodb::bson::{doc, serialize_to_bson, serialize_to_document, Bson, Document};
use mongodb::options::ReturnDocument;
use mongodb::ClientSession;

use super::rules::{
    later_first_event, later_parent_guard, merged_parent_guard, LastEvent, ParentGuard,
    SealedEvents,
};
use super::{DeferredParentWrite, RetirementFinishCalls, SealedDebts, SealedRetirement};
use crate::guarded::lifecycle_admission_filter;
use crate::operation_claims::folded_retirement::{completed_claim_document, FoldedClaim};
use crate::sandbox_storage::event_append::rules::event_sequence;
use crate::sandbox_storage::event_append::EventParentSchema;
use crate::sandbox_storage::event_records::event_document;
use crate::sandbox_transactions::retirement_seal::{RetirementOutcome, RetirementReceipt};
use crate::sandbox_transactions::retirement_writes::{
    RetirementWriteBatch, WriteCheck, WriteErrorClass,
};
use crate::sandbox_transactions::{conflict, corrupt, ApplyError};
use crate::work_schema::envelope;
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

const SEAL: &str = "retirement_seal";
const EXPECTED_DEBTS: &str = "retirement_expected_debt_groups";
const NO_EFFECT_PROOFS: &str = "retirement_no_effect_proofs";
const PARENT_SCHEMA: EventParentSchema = EventParentSchema {
    query: envelope::query,
    require: envelope::require,
};

/// What the parent stores as its seal.
pub(super) struct SealEvidence {
    seal: Document,
    debts: SealedDebts,
}

impl SealEvidence {
    // formal: blocked — Encode the receipt with the pause and the replacement that the retirement ended. | BSON | No choice here. Each part keeps its own field. | retirement_finish::a_waiting_parent_is_sealed_in_one_batch
    pub(super) fn new(
        receipt: &RetirementReceipt,
        pause: Option<Result<Document, ApplyError>>,
        replacement: Option<Result<Document, ApplyError>>,
        debts: SealedDebts,
    ) -> Result<Self, ApplyError> {
        let mut seal = doc! { "receipt": serialize_to_document(receipt).map_err(corrupt)? };
        if let Some(pause) = pause {
            seal.insert("preceding_pause", pause?);
        }
        if let Some(replacement) = replacement {
            seal.insert("preceding_replacement", replacement?);
        }
        Ok(Self { seal, debts })
    }

    // formal: blocked — Encode the seal, the expected debts and the proofs under their stored names. | BSON | No choice here. | retirement_finish::a_waiting_parent_is_sealed_in_one_batch
    fn into_fields(self) -> Result<Document, ApplyError> {
        let SealedDebts {
            expected,
            no_effect,
        } = self.debts;
        Ok(doc! {
            SEAL: self.seal,
            EXPECTED_DEBTS: serialize_to_document(&expected).map_err(corrupt)?,
            NO_EFFECT_PROOFS: serialize_to_bson(&no_effect).map_err(corrupt)?,
        })
    }
}

/// Everything that is left to write when the inventory is closed.
pub(super) struct SealWrites<'a, A> {
    pub receipt: RetirementReceipt,
    pub now: String,
    pub seal: SealEvidence,
    pub event_count: i64,
    pub events: SealedEvents<SandboxEventKind>,
    /// The Agents, then the Worktrees and Workspaces, then the debts.
    pub children: [RetirementWriteBatch; 3],
    pub settlement: A,
    pub usage: Option<Option<Document>>,
    pub claim: Option<&'a FoldedClaim<'a>>,
}

/// Create and retirement serialize on the row of the owner by raising its fence.
// formal: no decision — Raise the fence, and name the schema of a new row.
pub(in crate::sandbox_transactions) fn owner_lock() -> Document {
    doc! {
        "$inc": { "fence": 1_i64 },
        "$setOnInsert": { "document_schema_version": DOCUMENT_SCHEMA_VERSION },
    }
}

/// The filter of the parent row that may take the seal.
#[doc(hidden)]
// formal: blocked — Encode the proved guard beside the guard of the admission. | BSON | Decided by sandbox_transactions::retirement_finish::rules::merged_parent_guard and sandbox_transactions::retirement_finish::rules::later_parent_guard. The kit adds the fence and the status. | retirement_finish::a_parent_filter_names_the_whole_guard
pub fn parent_filter(
    id: &SandboxId,
    guard: &ParentGuard,
    mut admission: Document,
) -> Result<Document, ApplyError> {
    let last_event = match guard.last_event {
        LastEvent::Exactly(last) => doc! { "$eq": last, "$type": ["int", "long"] },
        LastEvent::Between { least, most } => {
            doc! { "$type": ["int", "long"], "$gte": least, "$lte": most }
        }
    };
    admission.extend(doc! {
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "last_seq": last_event,
    });
    let predicate = envelope::query(admission);
    let status = guard.status.as_str();
    lifecycle_admission_filter(id.as_str(), guard.fence, status, predicate).map_err(Into::into)
}

/// Number the events from the first one, and encode a row for each.
// formal: core — Give every event the next unbroken number. | BSON | A number that does not fit is refused. | sandbox_storage::event_append::rules::event_sequence
fn numbered_events(
    sandbox: &SandboxId,
    first: u64,
    at: &str,
    kinds: Vec<SandboxEventKind>,
) -> Result<(Vec<SandboxEvent>, Vec<Document>), ApplyError> {
    let mut events = Vec::with_capacity(kinds.len());
    let mut rows = Vec::with_capacity(kinds.len());
    for (offset, kind) in kinds.into_iter().enumerate() {
        let event = SandboxEvent {
            sandbox_id: sandbox.clone(),
            seq: event_sequence(first, offset as u64).ok_or_else(no_number)?,
            appended_at: at.to_owned(),
            kind,
        };
        rows.push(event_document(&event).map_err(ApplyError::Domain)?);
        events.push(event);
    }
    Ok((events, rows))
}

// formal: no decision — Construct the refusal of an event without a number.
fn no_number() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::SequenceConflict)
}

impl CoreStore {
    /// Write the parent, its seal and every child in one ordered batch.
    ///
    /// The locks keep this order: owner admission, parent, Agents, Worktrees and Workspaces, debts,
    /// events, usage, unfinished commands, operation claim.
    // formal: blocked — Queue every write in the order of its locks, send them as one batch, then finish the budgets and the usage export. | MongoDB driver and async functions | Decided by sandbox_transactions::retirement_finish::rules::merged_parent_guard. The batch checks each of its writes. | retirement_finish::a_waiting_parent_is_sealed_in_one_batch
    pub(super) async fn seal_with_parent<S, I, A, B, U>(
        &self,
        store: &S,
        session: &mut ClientSession,
        mut parent: DeferredParentWrite,
        writes: SealWrites<'_, A>,
        calls: &RetirementFinishCalls<S, I, A, B, U>,
    ) -> Result<SealedRetirement, ApplyError> {
        let SealWrites {
            receipt,
            now,
            seal,
            event_count,
            events,
            children,
            mut settlement,
            usage,
            claim,
        } = writes;
        let (guard, first) = merged_parent_guard(
            parent.current_fence,
            parent.previous_status,
            parent.previous_seq,
            event_count,
        )
        .ok_or_else(conflict)?;
        parent.set_fields.extend(seal.into_fields()?);
        let filter = parent_filter(&receipt.sandbox_id, &guard, parent.admission_guard)?;
        let change = doc! {
            "$set": parent.set_fields,
            "$unset": parent.unset_fields,
            "$inc": { "last_seq": event_count },
        };
        let (events, rows) = numbered_events(&receipt.sandbox_id, first, &now, events.kinds)?;
        let sandbox = parent.retiring_sandbox;

        let mut batch = RetirementWriteBatch::with_capacity(20);
        batch.push_update_one(
            self.sandbox_admissions().namespace(),
            doc! { "_id": parent.owner.as_str() },
            owner_lock(),
            true,
            WriteCheck::None,
            WriteErrorClass::Default,
        );
        batch.push_update_one(
            self.sandboxes().namespace(),
            filter,
            change,
            false,
            WriteCheck::MatchedOne,
            WriteErrorClass::Default,
        );
        for child in children {
            batch.extend(child);
        }
        let event_rows = self.sandbox_events().namespace();
        for row in rows {
            batch.push_insert(event_rows.clone(), row, WriteErrorClass::SandboxEvent);
        }
        let usage =
            (calls.usage.queue)(store, session, (&sandbox, &events), usage, &mut batch).await?;
        let budgets =
            (calls.queue_settlement)(store, session, &mut settlement, &now, &mut batch).await?;
        let mut claim_outcome = None;
        if let Some(folded) = claim {
            let encoded = (folded.encode_outcome)(&sandbox).map_err(ApplyError::Domain)?;
            batch.push_insert(
                self.operation_documents().namespace(),
                completed_claim_document(folded.claim, encoded.clone())?,
                WriteErrorClass::OperationClaim,
            );
            claim_outcome = Some(encoded);
        }
        batch.execute(self.database().client(), session).await?;
        (calls.finish_settlement)(store, session, &settlement, &now, budgets).await?;
        if let Some(usage) = usage {
            (calls.usage.export)(store, session, &sandbox, usage).await?;
        }
        Ok(SealedRetirement {
            outcome: RetirementOutcome::Sealed(receipt),
            sandbox,
            claim_outcome,
        })
    }

    /// Write the children first, then the seal of a parent that is retiring already.
    // formal: blocked — Write the children and end their commands, then seal the guarded parent and append its events. | MongoDB driver and async functions | Decided by sandbox_transactions::retirement_finish::rules::later_parent_guard and sandbox_transactions::retirement_finish::rules::later_first_event. A parent that does not match is a conflict. | retirement_finish::a_parent_that_retires_already_is_sealed_after_its_children
    pub(super) async fn seal_after_children<S, I, A, B, U>(
        &self,
        store: &S,
        session: &mut ClientSession,
        writes: SealWrites<'_, A>,
        calls: &RetirementFinishCalls<S, I, A, B, U>,
    ) -> Result<SealedRetirement, ApplyError> {
        let SealWrites {
            receipt,
            now,
            seal,
            event_count,
            events,
            children,
            mut settlement,
            usage,
            claim,
        } = writes;
        let client = self.database().client();
        let mut batch = RetirementWriteBatch::default();
        for child in children {
            batch.extend(child);
        }
        batch.execute(client, session).await?;
        let mut commands = RetirementWriteBatch::default();
        let budgets =
            (calls.queue_settlement)(store, session, &mut settlement, &now, &mut commands).await?;
        commands.execute(client, session).await?;
        (calls.finish_settlement)(store, session, &settlement, &now, budgets).await?;

        let guard = later_parent_guard(receipt.op_fence, event_count).ok_or_else(conflict)?;
        let filter = parent_filter(&receipt.sandbox_id, &guard, Document::new())?;
        let change = doc! {
            "$set": seal.into_fields()?,
            "$inc": { "last_seq": event_count },
        };
        let sealed = self
            .sandboxes()
            .find_one_and_update(filter, change)
            .return_document(ReturnDocument::After)
            .comment(Bson::from("lifecycle.transition"))
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .ok_or_else(conflict)?;
        let last = sealed.get_i64("last_seq").map_err(corrupt)?;
        let last = unsigned(last, "sandbox event sequence").map_err(corrupt)?;
        let first = later_first_event(last, events.children as u64).ok_or_else(no_number)?;
        let events = self
            .append_sandbox_events_after_update(
                session,
                &sealed,
                &receipt.sandbox_id,
                first,
                &now,
                events.kinds,
                PARENT_SCHEMA,
            )
            .await?;
        let sandbox = (calls.usage.append)(store, session, (&sealed, &events), usage).await?;
        let mut claim_outcome = None;
        if let Some(folded) = claim {
            let encoded = (folded.encode_outcome)(&sandbox).map_err(ApplyError::Domain)?;
            self.insert_completed_claim(session, folded.claim, encoded.clone())
                .await?;
            claim_outcome = Some(encoded);
        }
        Ok(SealedRetirement {
            outcome: RetirementOutcome::Sealed(receipt),
            sandbox,
            claim_outcome,
        })
    }
}
