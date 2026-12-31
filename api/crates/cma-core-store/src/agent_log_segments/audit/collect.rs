//! Source stays in one read-only snapshot; evidence writes use short transactions.
use super::rules::{
    queued_consumption, queued_fact_current, queued_source_matches, renewal_due, seal_step,
    snapshot_follows, unit_bounds, unit_checkpoint, unit_complete, unit_row, LogPosition,
    QueuedFact, QueuedSource, SealStep, UnitBounds, UnitHead, UnitRow, UnitSeal,
};
use super::*;
use crate::agent_log_codec::read_entry;
use crate::agent_log_reader_rules::charge_segment_row;
use crate::agent_log_segments::{
    evidence::{identity, plan, read_evidence, EvidenceRecord},
    read_observation::ReadObservation,
    source_keys, Seal, TransactionLogError, SEGMENTS,
};
use layer2_core::sandbox::{AgentLogKind, QueuedMessageState};
use mongodb::{bson::RawDocumentBuf, options::ReadConcern};
use persistence::Batch;
use sha2::{Digest, Sha256};

// formal: core — Fold one physical unit from one snapshot and record its validated checkpoint. | MongoDB driver, BSON and layer2_core projection | Read every row on the snapshot session, stage bounded evidence and admit promotion only after the exact row count, size and aggregate. | agent_log_segments::audit::rules::unit_checkpoint
pub async fn run<P: ReadPort>(
    client: &Client,
    database: &Database,
    progress: &mut Progress,
    transaction: &impl PrepareTransaction,
) -> Result<(), SandboxStoreError> {
    let mut snapshot = client
        .start_session()
        .snapshot(true)
        .await
        .map_err(unavailable)?;
    let (agent, current) =
        progress::current::<P>(database, &progress.agent_id, &mut snapshot, true).await?;
    if !snapshot_follows(
        position(&current),
        position(&progress.captured_head),
        <Head as PartialEq>::eq,
    ) {
        return Err(corrupt());
    }
    source_keys::prove::<P>(database, None, &current, &mut snapshot, true, None, None)
        .await
        .map_err(|error| match error {
            TransactionLogError::Domain(error) => error,
            TransactionLogError::Driver(error) => unavailable(error),
        })?;
    // Completed units are immutable. Capture current metadata for the next
    // unprocessed unit so a newly sealed former tail is audited normally.
    progress.captured_agent = agent;
    progress.captured_head = current.clone();
    progress.through_seq = current.last_seq;
    progress.head_revision = current.revision;
    let generation = format!("audit-stage:{}", uuid::Uuid::new_v4().simple());
    progress.stage = Some(Stage::Collecting {
        generation: generation.clone(),
    });
    persistence::write(client, database, progress, &Batch::default(), transaction).await?;
    let staged = progress.head(&generation);
    let output = progress.head(&progress.result_generation);
    let (seal, unit) = bounds(database, progress, &mut snapshot).await?;
    let source = collection(database, "agent_log").clone_with_type::<RawDocumentBuf>();
    let mut telemetry = P::find(source.name());
    let mut rows = source
        .find(doc! {"agent_id":&progress.agent_id,"seq":{"$gte":unit.first,"$lte":unit.last}})
        .sort(doc! {"seq":1})
        .limit(MAX_ENTRIES + 1)
        // Source replies and evidence writes have independent bounds. Reading
        // more source rows per reply keeps command work bounded when one row
        // produces both semantic and output-index evidence. Mongo still caps
        // each reply; persistence retains its smaller row/byte transaction cap.
        .batch_size(512)
        .read_concern(ReadConcern::snapshot())
        .session(&mut snapshot)
        .await
        .map_err(unavailable)?;
    let mut next = unit.first;
    let mut bytes = 0_i64;
    let mut semantic = progress.completed.semantic.clone();
    let mut batch = Batch::default();
    let mut output_index = output::resume(database, progress, &staged, &output).await?;
    while let Some(raw) = telemetry
        .next_in_session(&mut rows, &mut snapshot)
        .await
        .map_err(unavailable)?
    {
        let entry = read_entry(&Document::try_from(&raw).map_err(|_| corrupt())?)?;
        let row = UnitRow {
            agent: entry.agent_id.as_str(),
            sequence: entry.seq,
            creation: matches!(entry.kind, AgentLogKind::Created { .. }),
        };
        if !unit_row(&progress.agent_id, row, next, unit.last) {
            return Err(corrupt());
        }
        let length = i64::try_from(raw.as_bytes().len()).map_err(|_| corrupt())?;
        bytes = charge_segment_row(bytes, length, MAX_BYTES).ok_or_else(corrupt)?;
        if let Some(seal) = &seal {
            digest::check_leaf(
                &seal.leaf_digests,
                next - unit.first,
                &digest::leaf(
                    &progress.agent_id,
                    &progress.incarnation,
                    next,
                    raw.as_bytes(),
                ),
            )?;
        }
        let queued = AgentLogProjectionState::queued_owner(&entry);
        if let Some(sequence) = queued {
            let fact = queued_fact(database, &staged, &output, &batch, sequence).await?;
            if !queued_consumption(sequence, fact, entry.seq) {
                return Err(corrupt());
            }
        }
        for change in semantic
            .observe(&progress.captured_agent, &entry, queued)
            .map_err(SandboxStoreError::Corrupt)?
        {
            let row = plan(&staged, change)?;
            stage(client, database, progress, &mut batch, &row, transaction).await?;
        }
        for row in output::observe(
            database,
            &staged,
            &output,
            &batch,
            &mut output_index,
            &entry,
        )
        .await?
        {
            stage(client, database, progress, &mut batch, &row, transaction).await?;
        }
        // Even a unit with no derived changes renews its fence in bounded steps.
        if renewal_due(unit.first, next, now(), progress.expires_at_ms) {
            persistence::write(client, database, progress, &batch, transaction).await?;
            batch = Batch::default();
        }
        next += 1;
    }
    if !unit_complete(next, bytes, unit) {
        return Err(corrupt());
    }
    if unit.tail {
        semantic
            .validate_aggregate(&progress.captured_agent)
            .map_err(SandboxStoreError::Corrupt)?;
        validate_queue(database, progress, &staged, &output, &batch, &mut snapshot).await?;
    }
    // No completed-prefix progress advances until every source row and all
    // aggregate/queue proofs passed. Only this durable phase permits promotion.
    let checked = unit_checkpoint(
        progress.completed.prefix(),
        unit,
        bytes,
        progress.through_seq,
        progress.captured_head.lifetime_bytes,
    )
    .ok_or_else(corrupt)?;
    progress.stage = Some(Stage::Promoting {
        generation,
        completed: Box::new(Checkpoint {
            next_ordinal: checked.next_ordinal,
            checked_entries: checked.entries,
            checked_bytes: checked.bytes,
            previous_seal: seal.map(|s| s.seal_digest),
            semantic,
        }),
        tail: unit.tail,
        cursor: None,
    });
    persistence::write(client, database, progress, &batch, transaction).await?;
    telemetry.complete();
    Ok(())
}

// formal: no decision — Name the stored position of this head.
fn position(head: &Head) -> LogPosition<'_, Head> {
    LogPosition {
        incarnation: &head.incarnation,
        revision: head.revision,
        last: head.last_seq,
        ordinal: head.active_ordinal,
        head,
    }
}

// formal: core — Add one evidence row and persist the batch first when it is full. | MongoDB driver and BSON | Retry the same row once on an empty batch. | agent_log_segments::audit::rules::batch_push
async fn stage(
    client: &Client,
    database: &Database,
    progress: &mut Progress,
    batch: &mut Batch,
    row: &Document,
    transaction: &impl PrepareTransaction,
) -> Result<(), SandboxStoreError> {
    if !batch.push(row)? {
        persistence::write(client, database, progress, batch, transaction).await?;
        *batch = Batch::default();
        if !batch.push(row)? {
            return Err(corrupt());
        }
    }
    Ok(())
}

// formal: core — Read the next seal, or use the active tail, and admit it as the next unit. | MongoDB driver and BSON | Refuse any seal at or after the active ordinal, then join the unit to the checked prefix on the same snapshot. | agent_log_segments::audit::rules::seal_step
async fn bounds(
    database: &Database,
    progress: &Progress,
    session: &mut ClientSession,
) -> Result<(Option<Seal>, UnitBounds), SandboxStoreError> {
    let head = &progress.captured_head;
    let ordinal = progress.completed.next_ordinal;
    let seals = collection(database, SEGMENTS);
    let extra = seals.find_one(doc! {"agent_id":&head.agent_id,"incarnation":&head.incarnation,"ordinal":{"$gte":head.active_ordinal}})
        .projection(doc! {"_id":1}).read_concern(ReadConcern::snapshot()).session(&mut *session)
        .await.map_err(unavailable)?;
    let seal = match seal_step(extra.as_ref(), ordinal, head.active_ordinal) {
        SealStep::Refuse => return Err(corrupt()),
        SealStep::Tail => None,
        SealStep::Read => Some(Seal::read(seals.find_one(doc! {"agent_id":&head.agent_id,"incarnation":&head.incarnation,"ordinal":ordinal})
            .read_concern(ReadConcern::snapshot()).session(&mut *session).await.map_err(unavailable)?.ok_or_else(corrupt)?)?),
    };
    let unit = unit_bounds(
        progress.completed.prefix(),
        &progress.completed.previous_seal,
        UnitHead {
            agent: &head.agent_id,
            incarnation: &head.incarnation,
            ordinal: head.active_ordinal,
            first: head.active_start_seq,
            last: head.last_seq,
            bytes: head.active_bytes,
            previous: &head.previous_seal,
        },
        seal.as_ref().map(|seal| UnitSeal {
            agent: &seal.agent_id,
            incarnation: &seal.incarnation,
            ordinal: seal.ordinal,
            first: seal.start_seq,
            last: seal.end_seq,
            bytes: seal.encoded_bytes,
            prefix_bytes: seal.prefix_bytes,
            previous: &seal.previous_seal,
        }),
        MAX_ENTRIES,
        <Option<Binary> as PartialEq>::eq,
    )
    .ok_or_else(corrupt)?;
    Ok((seal, unit))
}

// formal: core — Read one fact from the open batch, then the staged and the audited generation. | MongoDB driver and BSON | Return the first stored row after validating it at the generation it was read from. | agent_log_segments::evidence::header::record_allowed
pub(super) async fn lookup(
    database: &Database,
    staged: &Head,
    output: &Head,
    batch: &Batch,
    kind: &str,
    key: &str,
) -> Result<Option<EvidenceRecord>, SandboxStoreError> {
    let id = identity(staged, kind, key);
    if let Some(row) = batch.get(&id) {
        return read_evidence(staged, kind, key, row.clone()).map(Some);
    }
    // Staging writes occur after the source snapshot was opened. These are
    // majority reads of this fenced generation, never reads of user source.
    for head in [staged, output] {
        if let Some(row) = collection(database, EVIDENCE)
            .find_one(doc! {"_id":identity(head,kind,key)})
            .await
            .map_err(unavailable)?
        {
            return read_evidence(head, kind, key, row).map(Some);
        }
    }
    Ok(None)
}

// formal: core — Read the stored positions of a queued message. | MongoDB driver and BSON | Treat another kind of fact as absent. | agent_log_segments::evidence::header::record_allowed
async fn queued_fact(
    database: &Database,
    staged: &Head,
    output: &Head,
    batch: &Batch,
    sequence: u64,
) -> Result<Option<QueuedFact>, SandboxStoreError> {
    let key = sequence.to_string();
    Ok(
        match lookup(database, staged, output, batch, "queued", &key).await? {
            Some(EvidenceRecord::Queued {
                sequence,
                consumed_by,
            }) => Some(QueuedFact {
                sequence,
                consumed_by,
            }),
            _ => None,
        },
    )
}

// formal: core — Compare every queued message with its fact and its retained owner message. | MongoDB driver, BSON and SHA-256 | Read each fact, then the original row on the source snapshot, and hash its exact content. | agent_log_segments::audit::rules::queued_source_matches
async fn validate_queue(
    database: &Database,
    progress: &Progress,
    staged: &Head,
    output: &Head,
    batch: &Batch,
    session: &mut ClientSession,
) -> Result<(), SandboxStoreError> {
    for queued in &progress.captured_agent.conversation.queued_messages {
        let fact = queued_fact(database, staged, output, batch, queued.sequence).await?;
        let waiting = queued.state == QueuedMessageState::Queued;
        if !queued_fact_current(queued.sequence, waiting, fact) {
            return Err(corrupt());
        }
        let row = collection(database, "agent_log")
            .find_one(doc! {"agent_id":&progress.agent_id,"seq":queued.sequence as i64})
            .read_concern(ReadConcern::snapshot())
            .session(&mut *session)
            .await
            .map_err(unavailable)?
            .ok_or_else(corrupt)?;
        let entry = read_entry(&row)?;
        let payload = match &entry.kind {
            AgentLogKind::OwnerMessage { content } => {
                Some(format!("{:x}", Sha256::digest(content.as_bytes())))
            }
            _ => None,
        };
        let source = QueuedSource {
            agent: entry.agent_id.as_str(),
            sequence: entry.seq,
            payload: payload.as_deref(),
        };
        if !queued_source_matches(
            &progress.agent_id,
            queued.sequence,
            &queued.payload_sha256,
            source,
        ) {
            return Err(corrupt());
        }
    }
    Ok(())
}
