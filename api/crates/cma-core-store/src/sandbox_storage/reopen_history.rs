//! Repeat receipts share the lifecycle event's atomic commit and retention.
use layer2_core::{
    sandbox::SandboxStoreError,
    sandbox::{
        RetainedReopenHistory, RetainedReopenReceipt, RetainedReopenReplay,
        RetainedSuspendedReopenReceipt, Sandbox, SandboxEvent, SandboxEventKind,
    },
};
use mongodb::{
    bson::{doc, Bson, Document},
    options::{FindOneOptions, Hint, IndexOptions, ReadConcern},
    ClientSession, Collection, IndexModel,
};
use serde::{Deserialize, Serialize};

use super::{
    event_records::{event_id, read_event},
    reopen_receipt,
};
use crate::sandbox_storage::record_bson;
use crate::sandbox_transactions::ApplyError;

pub struct ReopenHistoryStore<'a> {
    pub events: &'a Collection<Document>,
    pub resource_policies: &'a Collection<Document>,
    pub read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    pub read_suspended:
        fn(&Document) -> Result<Option<RetainedSuspendedReopenReceipt>, SandboxStoreError>,
    pub validate_suspended:
        fn(&RetainedSuspendedReopenReceipt, &Sandbox, u64) -> Result<(), SandboxStoreError>,
    pub require_personal: fn(Option<&Document>, &Sandbox) -> Result<(), SandboxStoreError>,
}

pub const SUSPENDED_FIELD: &str = "retained_suspended_reopen_receipt_v2";
pub const IDLE_EVENT_SEQ_FIELD: &str = "idle_reopen_event_seq";

pub mod rules;
use rules::{
    reopen_event_receipt_exact, reopen_event_sequence, reopen_history_event, reopen_history_fence,
    reopen_history_indexes, reopen_intermediate_receipt, reopen_last_sequence,
    reopen_later_idle_receipt, reopen_original_check, reopen_original_reader, reopen_replay_plan,
    reopen_replay_release, HistoryEvent, HistoryPosition, OriginalCheck, OriginalReader,
    ReceiptSource, ReplayRelease, ReplayRoute, StoredSequence, KEY, KEY_INDEX, RECEIPT, REVISION,
    REVISION_INDEX,
};

const EVENT_SEQ: &str = "lifecycle_event_seq";

// formal: core — Render the two checked indexes with the original receipt-only partial predicate. | sandbox_storage::reopen_history::rules::reopen_history_indexes
pub fn indexes() -> [IndexModel; 2] {
    reopen_history_indexes().map(|plan| {
        let [(sandbox, sandbox_order), (field, field_order)] = plan.keys;
        IndexModel::builder()
            .keys(doc! { sandbox: sandbox_order, field: field_order })
            .options(
                IndexOptions::builder()
                    .name(plan.name.to_owned())
                    .unique(plan.unique)
                    .partial_filter_expression(doc! { (plan.partial): { "$exists": true } })
                    .build(),
            )
            .build()
    })
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Receipt {
    Idle(RetainedReopenReceipt),
    Suspended(RetainedSuspendedReopenReceipt),
}

impl Receipt {
    // formal: core — Encode the retained receipt and the event sequence before the idle-only admission fence. | sandbox_storage::reopen_receipt::rules::reopen_numbered_suffix
    pub fn document(self, event_seq: u64) -> Result<Document, SandboxStoreError> {
        let mut document = record_bson(&self)
            .map_err(SandboxStoreError::Corrupt)
            .and_then(|value| value.as_document().cloned().ok_or_else(corrupt))?;
        let event_seq = i64::try_from(event_seq).map_err(|_| corrupt())?;
        document.insert(EVENT_SEQ, event_seq);
        if let Self::Idle(receipt) = &self {
            let fence = reopen_receipt::numbered_fence(receipt)
                .and_then(|fence| i64::try_from(fence).ok())
                .ok_or_else(corrupt)?;
            document.insert(reopen_receipt::ADMITTED_FENCE_FIELD, fence);
        }
        Ok(document)
    }
}

/// A receipt that passed its validation, with the source that wrote it.
#[doc(hidden)]
pub type SourcedReceipt = (ReceiptSource, RetainedReopenReplay);

#[doc(hidden)]
// formal: blocked — Name the source of a receipt with the evidence only that source carries. | Layer 2 reopening receipts | Decided by sandbox_storage::reopen_history::rules::reopen_history_fence. | stored_kinds::every_receipt_names_its_source
pub fn receipt_source(receipt: &Receipt) -> ReceiptSource {
    match receipt {
        Receipt::Idle(receipt) => ReceiptSource::Idle {
            numbered: reopen_receipt::numbered_fence(receipt),
        },
        Receipt::Suspended(receipt) => ReceiptSource::Suspended {
            event: receipt.event_seq,
        },
    }
}

#[doc(hidden)]
// formal: blocked — Keep the source beside the common replay fields. | Layer 2 reopening receipts | Decided by sandbox_storage::reopen_history::rules::reopen_replay_release. | stored_kinds::every_receipt_names_its_source
pub fn sourced(receipt: Receipt) -> SourcedReceipt {
    let source = receipt_source(&receipt);
    match receipt {
        Receipt::Idle(receipt) => (source, receipt.into()),
        Receipt::Suspended(receipt) => (source, receipt.into()),
    }
}

#[doc(hidden)]
// formal: blocked — Read one event sequence with its exact stored type. | BSON | Decided by sandbox_storage::reopen_history::rules::reopen_last_sequence and sandbox_storage::reopen_history::rules::reopen_original_check. | stored_kinds::every_stored_type_keeps_its_name
pub fn stored_sequence(document: &Document, field: &str) -> StoredSequence {
    match document.get(field) {
        None => StoredSequence::Absent,
        Some(Bson::Int64(value)) => StoredSequence::Long(*value),
        Some(_) => StoredSequence::Other,
    }
}

// formal: no decision — Construct the original corruption response.
fn corrupt() -> SandboxStoreError {
    SandboxStoreError::Corrupt("repeat retained recovery receipt is invalid".into())
}

// formal: core — Decode the versioned BSON receipt and qualify the original event and admission fence. | sandbox_storage::reopen_history::rules::reopen_history_event
fn event_receipt(
    store: &ReopenHistoryStore<'_>,
    row: &Document,
    parent: &Sandbox,
    last_seq: u64,
    idle_pointer: StoredSequence,
) -> Result<SourcedReceipt, SandboxStoreError> {
    let event = read_event(row)?;
    let mut envelope = row.get_document(RECEIPT).map_err(|_| corrupt())?.clone();
    let seq = reopen_event_sequence(stored_sequence(&envelope, EVENT_SEQ), event.seq)
        .ok_or_else(corrupt)?;
    envelope.remove(EVENT_SEQ);
    let admitted_fence = reopen_receipt::admitted_fence(&envelope)?;
    envelope.remove(reopen_receipt::ADMITTED_FENCE_FIELD);
    let receipt: Receipt =
        mongodb::bson::deserialize_from_document(envelope).map_err(|_| corrupt())?;
    if !reopen_history_fence(receipt_source(&receipt), seq, idle_pointer, admitted_fence) {
        return Err(corrupt());
    }
    match &receipt {
        Receipt::Idle(receipt) => {
            reopen_receipt::validate_receipt(receipt, parent, admitted_fence)?
        }
        Receipt::Suspended(receipt) => (store.validate_suspended)(receipt, parent, last_seq)?,
    }
    let (source, replay) = sourced(receipt);
    let transition = match &event.kind {
        SandboxEventKind::StatusChanged { from, to } => Some((from.as_str(), to.as_str())),
        _ => None,
    };
    if !reopen_history_event(
        HistoryEvent {
            sandbox: event.sandbox_id.as_str(),
            sequence: event.seq,
            appended_at: &event.appended_at,
            transition,
        },
        source,
        parent.id.as_str(),
        last_seq,
        &replay.accepted.accepted_at,
    ) {
        return Err(corrupt());
    }
    Ok((source, replay))
}

// formal: core — Read the historical pointer on the caller session and check the later receipt. | sandbox_storage::reopen_history::rules::reopen_original_check
pub async fn read_original(
    store: &ReopenHistoryStore<'_>,
    row: &Document,
    session: &mut ClientSession,
    read_concern: Option<ReadConcern>,
) -> Result<Option<RetainedReopenReceipt>, ApplyError> {
    let domain = ApplyError::Domain;
    let original = reopen_receipt::read_receipt(row, store.read_sandbox).map_err(domain)?;
    let Some(receipt) = original.as_ref() else {
        return Ok(None);
    };
    // Earlier numbered writes kept only the latest idle admission sequence.
    // An original can still be historical if that sequence belongs to a later repeat.
    let pointer = stored_sequence(row, IDLE_EVENT_SEQ_FIELD);
    let later = match reopen_original_check(reopen_receipt::numbered_fence(receipt), pointer) {
        OriginalCheck::Complete => return Ok(original),
        OriginalCheck::Later(seq) => seq,
        OriginalCheck::Invalid => return Err(domain(corrupt())),
    };
    let parent = (store.read_sandbox)(row).map_err(domain)?;
    let last_seq = last_event_seq(row).map_err(domain)?;
    let event = store
        .events
        .find_one(doc! { "_id": event_id(&parent.id, later) })
        .with_options(FindOneOptions::builder().read_concern(read_concern).build())
        .session(session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or_else(|| domain(corrupt()))?;
    let (source, repeat) =
        event_receipt(store, &event, &parent, last_seq, pointer).map_err(domain)?;
    if !reopen_later_idle_receipt(
        HistoryPosition {
            key: &receipt.key_sha256,
            expected: receipt.expected_revision,
            accepted: receipt.accepted.revision,
        },
        source,
        history_position(&repeat),
    ) {
        return Err(domain(corrupt()));
    }
    Ok(original)
}

// formal: no decision — Project the receipt key and revision coordinates.
fn history_position(receipt: &RetainedReopenReplay) -> HistoryPosition<'_> {
    HistoryPosition {
        key: &receipt.key_sha256,
        expected: receipt.expected_revision,
        accepted: receipt.accepted.revision,
    }
}

// formal: no decision — Project the coordinates of a receipt that may be absent.
fn sourced_position(receipt: &Option<SourcedReceipt>) -> Option<HistoryPosition<'_>> {
    receipt
        .as_ref()
        .map(|(_, receipt)| history_position(receipt))
}

// formal: core — Decode the same Int64 and require a representable event sequence. | sandbox_storage::reopen_history::rules::reopen_last_sequence
fn last_event_seq(row: &Document) -> Result<u64, SandboxStoreError> {
    reopen_last_sequence(stored_sequence(row, "last_seq")).ok_or_else(corrupt)
}

// formal: core — Select the original, newest or indexed receipt and enforce the original policy callback. | sandbox_storage::reopen_history::rules::reopen_replay_plan
pub async fn read(
    store: &ReopenHistoryStore<'_>,
    row: &Document,
    key: Option<&str>,
    session: &mut ClientSession,
    read_concern: Option<ReadConcern>,
) -> Result<RetainedReopenHistory, ApplyError> {
    let domain = ApplyError::Domain;
    let options = FindOneOptions::builder()
        .read_concern(read_concern.clone())
        .build();
    let parent = (store.read_sandbox)(row).map_err(domain)?;
    let observed_parent = Some((parent.owner.clone(), parent.revision));
    let original = match reopen_original_reader(row.get(SUSPENDED_FIELD)) {
        OriginalReader::Suspended => (store.read_suspended)(row)
            .map_err(domain)?
            .map(Receipt::Suspended),
        OriginalReader::Idle => read_original(store, row, session, read_concern)
            .await?
            .map(Receipt::Idle),
    }
    .map(sourced);
    let last_seq = last_event_seq(row).map_err(domain)?;
    let idle_pointer = stored_sequence(row, IDLE_EVENT_SEQ_FIELD);
    let latest = store
        .events
        .find_one(doc! { "sandbox_id": parent.id.as_str(), RECEIPT: { "$exists": true } })
        .with_options(options.clone())
        .sort(doc! { REVISION: -1 })
        .hint(Hint::Name(REVISION_INDEX.into()))
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .map(|row| event_receipt(store, &row, &parent, last_seq, idle_pointer))
        .transpose()
        .map_err(domain)?;
    let plan = reopen_replay_plan(sourced_position(&original), sourced_position(&latest), key)
        .map_err(|_| domain(corrupt()))?;
    let latest_revision = plan.latest_revision;
    let matching = match plan.route {
        ReplayRoute::Original => original,
        ReplayRoute::Latest => latest,
        ReplayRoute::Indexed { key, after, before } => store
            .events
            .find_one(doc! {
                "sandbox_id": parent.id.as_str(), RECEIPT: { "$exists": true }, KEY: key,
            })
            .with_options(options.clone())
            .hint(Hint::Name(KEY_INDEX.into()))
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .map(|row| {
                let (source, receipt) =
                    event_receipt(store, &row, &parent, last_seq, idle_pointer)?;
                if !reopen_intermediate_receipt(key, history_position(&receipt), after, before) {
                    return Err(corrupt());
                }
                Ok((source, receipt))
            })
            .transpose()
            .map_err(domain)?,
        ReplayRoute::NoMatch => None,
    };
    let replay = match reopen_replay_release(matching) {
        ReplayRelease::Nothing => None,
        ReplayRelease::Ready(receipt) => Some(receipt),
        ReplayRelease::AfterPersonalPolicy(receipt) => {
            let policy = store
                .resource_policies
                .find_one(doc! { "_id": parent.id.as_str() })
                .with_options(options)
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?;
            (store.require_personal)(policy.as_ref(), &parent).map_err(domain)?;
            Some(receipt)
        }
    };
    Ok(RetainedReopenHistory {
        observed_parent,
        latest_revision,
        replay,
    })
}

// formal: core — Compare the stored receipt to the original BSON on the supplied snapshot session. | sandbox_storage::reopen_history::rules::reopen_event_receipt_exact
pub async fn matches_event_receipt(
    events: &Collection<Document>,
    event: &SandboxEvent,
    receipt: Receipt,
    session: &mut ClientSession,
) -> Result<bool, SandboxStoreError> {
    let row = events
        .find_one(doc! { "_id": event_id(&event.sandbox_id, event.seq) })
        .read_concern(ReadConcern::snapshot())
        .session(&mut *session)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let expected = receipt.document(event.seq)?;
    Ok(reopen_event_receipt_exact(
        row.as_ref().and_then(|row| row.get_document(RECEIPT).ok()),
        &expected,
        <Document as PartialEq>::eq,
    ))
}
