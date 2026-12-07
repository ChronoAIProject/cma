//! Fetch initial read-only reservation inputs in one consistent transaction
//! snapshot without combining output rows into a single 16 MiB BSON document.

use layer2_core::sandbox::agent_io::{CommandLedgerError, CommandReservation};
use mongodb::bson::{doc, Document, RawDocumentBuf};
use mongodb::ClientSession;

use super::super::super::agent_log_segments::{
    self, ordinary::PrefetchedSource as PrefetchedLogSource,
};
use super::super::super::sandbox_mongo::MongoSandboxStore;
use super::super::{records, ApplyError};
use super::snapshot_stages::{lookup_segmented_evidence, sandbox_projection_stage};

const FIELDS: [&str; 18] = [
    "existing",
    "command_id_exists",
    "agent",
    "sandbox",
    "policy",
    "waiting",
    "order",
    "log_head",
    "log_projection",
    "log_corrupt_audit",
    "log_active_proof",
    "budget_settings",
    "log_unexpected_seal",
    "log_prev_seal",
    "log_creation",
    "log_outside_low",
    "log_outside_high",
    "log_tail_witness",
];
const TAIL_WITNESS_INDEX: usize = FIELDS.len() - 1;

pub(super) enum InitialRead {
    /// An already-admitted command matched `(scope, key_sha256)`.
    Existing(Document),
    /// Initial agent row plus optional single-round-trip snapshot fields.
    Loaded {
        agent_row: Document,
        prefetched: Option<Box<Prefetched>>,
    },
}

pub(super) struct Prefetched {
    pub(super) parent_row: Option<Document>,
    pub(super) policy_row: Option<Document>,
    pub(super) order_row: Option<Document>,
    pub(super) log_source: Option<PrefetchedLogSource>,
    pub(super) budget_settings_row: Option<Document>,
    pub(super) command_id_exists: bool,
    pub(super) waiting: u64,
}

pub(super) fn waiting_filter(agent_id: &str) -> Document {
    doc! {
        "agent_id": agent_id,
        "$or": [
            { "status": { "$in": ["queued", records::ADMITTED, records::PENDING_STARTUP] } },
            { "status": "waiting_action", "channel_admission.execution_hold": "worker_unavailable" },
            { "status": "waiting_action", "channel_control_admission.execution_hold": "worker_unavailable" },
        ],
    }
}

pub(super) async fn load_initial(
    store: &MongoSandboxStore,
    request: &CommandReservation,
    pending_startup: bool,
    session: &mut ClientSession,
) -> Result<InitialRead, ApplyError> {
    let agent_id = &request.envelope.agent_id;
    let fast_path = !pending_startup
        && request.envelope.external_event_key().is_none()
        && request.binding.is_none()
        && request.envelope.continuation.is_none();
    if fast_path {
        if let Some(read) = read_batched(store, request, session).await? {
            return Ok(read);
        }
    }
    if let Some(existing) = store
        .agent_commands
        .find_one(doc! { "scope": request.scope(), "key_sha256": &request.key_sha256 })
        .session(&mut *session)
        .await?
    {
        if pending_startup {
            super::super::startup::verify_startup_replay(store, agent_id, &existing, session)
                .await?;
        }
        return Ok(InitialRead::Existing(existing));
    }
    if let Some(key) = request.envelope.external_event_key() {
        if store
            .agent_commands
            .find_one(doc! { "external_event_key": key })
            .session(&mut *session)
            .await?
            .is_some()
        {
            return Err(CommandLedgerError::IdempotencyConflict.into());
        }
    }
    store.bindings.current_input(request, session).await?;
    let agent_row = store
        .agents
        .find_one(doc! { "_id": agent_id.as_str() })
        .session(&mut *session)
        .await?
        .ok_or(CommandLedgerError::NotFound)?;
    Ok(InitialRead::Loaded {
        agent_row,
        prefetched: None,
    })
}

async fn read_batched(
    store: &MongoSandboxStore,
    request: &CommandReservation,
    session: &mut ClientSession,
) -> Result<Option<InitialRead>, ApplyError> {
    let pipeline = build_pipeline(store, request);
    let mut cursor = store
        .sandboxes
        .aggregate(pipeline)
        .batch_size(FIELDS.len() as u32 + 1)
        .session(&mut *session)
        .await?;
    let mut documents = Vec::with_capacity(FIELDS.len() - 1);
    let mut tail_witness: Option<RawDocumentBuf> = None;
    let mut seen = 0_usize;
    while cursor.advance(&mut *session).await? {
        if seen == TAIL_WITNESS_INDEX {
            let raw = cursor.current();
            if !raw.is_empty() {
                tail_witness = Some(raw.to_owned());
            }
        } else {
            documents.push(cursor.deserialize_current()?);
        }
        seen += 1;
        if seen > FIELDS.len() {
            return Err(CommandLedgerError::Corrupt.into());
        }
    }
    if seen == 0 {
        return Ok(None);
    }
    let [existing, cmd_exists, agent_row, parent_row, policy_row, waiting_doc, order_row, log_head, log_projection, log_corrupt_audit, log_active_proof, budget_settings_row, log_unexpected_seal, log_prev_seal, log_creation, log_outside_low, log_outside_high]: [Document;
        17] = documents
        .try_into()
        .map_err(|_| CommandLedgerError::Corrupt)?;
    if seen != FIELDS.len() {
        return Err(CommandLedgerError::Corrupt.into());
    }
    if !existing.is_empty() {
        return Ok(Some(InitialRead::Existing(existing)));
    }
    if agent_row.is_empty() {
        return Err(CommandLedgerError::NotFound.into());
    }
    let waiting = if waiting_doc.is_empty() {
        0
    } else {
        waiting_doc
            .get("n")
            .and_then(records::integer)
            .and_then(|count| u64::try_from(count).ok())
            .ok_or(CommandLedgerError::Corrupt)?
    };
    let head_usable = !log_head.is_empty()
        && log_head.get_str("incarnation").is_ok()
        && log_head
            .get("active_ordinal")
            .and_then(records::integer)
            .is_some()
        && log_head
            .get("last_seq")
            .and_then(records::integer)
            .is_some();
    let active_proof = store
        .active_log_proofs
        .then(|| (!log_active_proof.is_empty()).then_some(log_active_proof));
    let prefetched_tail_witness = (store.active_log_proofs && head_usable).then_some(tail_witness);
    Ok(Some(InitialRead::Loaded {
        agent_row,
        prefetched: Some(Box::new(Prefetched {
            parent_row: (!parent_row.is_empty()).then_some(parent_row),
            policy_row: (!policy_row.is_empty()).then_some(policy_row),
            order_row: (!order_row.is_empty()).then_some(order_row),
            log_source: Some(PrefetchedLogSource {
                head: (!log_head.is_empty()).then_some(log_head),
                projection: (!log_projection.is_empty()).then_some(log_projection),
                corrupt_audit: (!log_corrupt_audit.is_empty()).then_some(log_corrupt_audit),
                active_proof,
                unexpected_seal: head_usable
                    .then(|| (!log_unexpected_seal.is_empty()).then_some(log_unexpected_seal)),
                prev_seal: head_usable
                    .then(|| (!log_prev_seal.is_empty()).then_some(log_prev_seal)),
                creation: head_usable.then(|| (!log_creation.is_empty()).then_some(log_creation)),
                outside: head_usable
                    .then(|| !log_outside_low.is_empty() || !log_outside_high.is_empty()),
                tail_witness: prefetched_tail_witness,
            }),
            budget_settings_row: (!budget_settings_row.is_empty()).then_some(budget_settings_row),
            command_id_exists: !cmd_exists.is_empty(),
            waiting,
        })),
    }))
}

fn build_pipeline(store: &MongoSandboxStore, request: &CommandReservation) -> Vec<Document> {
    let agent_id = request.envelope.agent_id.as_str();
    let mut pipeline = vec![
        doc! { "$match": { "_id": request.parent.sandbox_id.as_str() } },
        sandbox_projection_stage(),
        doc! { "$replaceWith": { "sandbox": "$$ROOT" } },
    ];
    lookup_first(
        &mut pipeline,
        store.agent_commands.name(),
        vec![
            doc! { "$match": { "scope": request.scope(), "key_sha256": &request.key_sha256 } },
            doc! { "$limit": 1_i64 },
        ],
        "existing",
    );
    lookup_first(
        &mut pipeline,
        store.agent_commands.name(),
        vec![
            doc! { "$match": { "_id": request.envelope.command_id.as_str() } },
            doc! { "$project": { "_id": 1 } },
            doc! { "$limit": 1_i64 },
        ],
        "command_id_exists",
    );
    lookup_first(
        &mut pipeline,
        store.agents.name(),
        vec![
            doc! { "$match": { "_id": agent_id } },
            doc! { "$limit": 1_i64 },
        ],
        "agent",
    );
    pipeline.push(doc! { "$lookup": {
        "from": store.resource_policies.name(),
        "localField": "sandbox._id",
        "foreignField": "_id",
        "pipeline": [{ "$limit": 1_i64 }],
        "as": "policy",
    }});
    flatten_first(&mut pipeline, "policy");
    lookup_first(
        &mut pipeline,
        store.agent_commands.name(),
        vec![
            doc! { "$match": waiting_filter(agent_id) },
            doc! { "$limit": i64::from(request.queue_capacity.max(1)) },
            doc! { "$count": "n" },
        ],
        "waiting",
    );
    lookup_first(
        &mut pipeline,
        store.agent_command_orders.name(),
        vec![
            doc! { "$match": { "_id": agent_id } },
            doc! { "$limit": 1_i64 },
        ],
        "order",
    );
    lookup_first(
        &mut pipeline,
        agent_log_segments::HEADS,
        vec![
            doc! { "$match": { "_id": agent_id } },
            doc! { "$limit": 1_i64 },
        ],
        "log_head",
    );
    lookup_first(
        &mut pipeline,
        agent_log_segments::PROJECTIONS,
        vec![
            doc! { "$match": { "_id": agent_id } },
            doc! { "$limit": 1_i64 },
        ],
        "log_projection",
    );
    lookup_first(
        &mut pipeline,
        agent_log_segments::AUDITS,
        vec![
            doc! { "$match": { "agent_id": agent_id, "status": "corrupt" } },
            doc! { "$project": { "_id": 1, "incarnation": 1 } },
            doc! { "$limit": 1_i64 },
        ],
        "log_corrupt_audit",
    );
    if store.active_log_proofs {
        lookup_first(
            &mut pipeline,
            agent_log_segments::active_proof::COLLECTION,
            vec![
                doc! { "$match": { "_id": agent_id } },
                doc! { "$limit": 1_i64 },
            ],
            "log_active_proof",
        );
    }
    lookup_segmented_evidence(&mut pipeline, store.active_log_proofs, agent_id);
    if matches!(
        request.envelope.command,
        layer2_core::sandbox::agent_io::AgentCommand::Message { .. }
    ) {
        lookup_first(
            &mut pipeline,
            store.budget_settings.name(),
            vec![
                doc! { "$match": { "_id": "platform" } },
                doc! { "$limit": 1_i64 },
            ],
            "budget_settings",
        );
    }
    let records: Vec<Document> = FIELDS
        .iter()
        .map(|field| doc! { "$ifNull": [format!("${field}"), {}] })
        .collect();
    pipeline.extend([
        doc! { "$project": { "_id": 0, "records": records } },
        doc! { "$unwind": "$records" },
        doc! { "$replaceWith": "$records" },
    ]);
    pipeline
}

fn lookup_first(pipeline: &mut Vec<Document>, from: &str, subpipeline: Vec<Document>, field: &str) {
    pipeline.push(doc! { "$lookup": {
        "from": from,
        "pipeline": subpipeline,
        "as": field,
    }});
    flatten_first(pipeline, field);
}

fn flatten_first(pipeline: &mut Vec<Document>, field: &str) {
    let mut set = Document::new();
    set.insert(
        field,
        doc! { "$ifNull": [{ "$arrayElemAt": [format!("${field}"), 0] }, {}] },
    );
    pipeline.push(doc! { "$set": set });
}
