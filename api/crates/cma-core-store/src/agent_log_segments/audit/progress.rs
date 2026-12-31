//! Claim an audit under one lease and fence, and resume only its exact stored progress.
use super::progress_rules::{
    audit_request, claim_step, progress_admitted, progress_integer_fields, promotion_admitted,
    stage_private, CapturedLog, ClaimStep, ProgressIdentity, PromotingUnit, StoredCheckpoint,
    StoredClaim, StoredProgress,
};
use super::*;
use crate::agent_access_requests::worker_rules::exactly_one_match;
use crate::agent_log_segments::{
    codec::require_int64,
    read_format,
    reads::metadata::head::{head_decision, HeadDecision, HeadIdentity},
};
use mongodb::options::ReadConcern;

// formal: core — Read the Agent and its current head on the caller's session. | MongoDB driver and BSON | Use the snapshot read concern only outside a transaction and require the exact incarnation, revision and last row. | agent_log_segments::reads::metadata::head::head_decision
pub(super) async fn current<P: ReadPort>(
    database: &Database,
    agent_id: &str,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<(Agent, Head), SandboxStoreError> {
    let agents = collection(database, "agents");
    let query = agents.find_one(doc! {"_id":agent_id});
    let query = if snapshot {
        query.read_concern(ReadConcern::snapshot())
    } else {
        query
    };
    let row = query
        .session(&mut *session)
        .await
        .map_err(unavailable)?
        .ok_or(SandboxStoreError::NotFound)?;
    let agent = P::read_agent(&row)?;
    let (incarnation, revision) = read_format(&row)?.ok_or_else(corrupt)?;
    let heads = collection(database, HEADS);
    let query = heads.find_one(doc! {"_id":agent_id});
    let query = if snapshot {
        query.read_concern(ReadConcern::snapshot())
    } else {
        query
    };
    let head = Head::read(
        query
            .session(session)
            .await
            .map_err(unavailable)?
            .ok_or_else(corrupt)?,
    )?;
    let expected = HeadIdentity {
        agent: agent_id,
        incarnation,
        revision,
        sequence: agent.conversation.last_seq,
    };
    let observed = HeadIdentity {
        agent: &head.agent_id,
        incarnation: &head.incarnation,
        revision: head.revision,
        sequence: head.last_seq,
    };
    match head_decision(
        expected,
        observed,
        head.active_count,
        head.active_bytes,
        None,
    ) {
        HeadDecision::Current => Ok((agent, head)),
        HeadDecision::Foreign | HeadDecision::Capacity => Err(corrupt()),
    }
}

// formal: core — Claim a bounded audit identity in one transaction. | MongoDB transaction | Refuse unbounded identifiers before opening a session, commit the claim and abort any refusal. | agent_log_segments::audit::progress_rules::audit_request
pub async fn claim<P: ReadPort>(
    client: &Client,
    database: &Database,
    agent_id: &str,
    audit_id: &str,
    cancel: bool,
    transaction: &impl PrepareTransaction,
) -> Result<Progress, SandboxStoreError> {
    if !audit_request(agent_id, audit_id) {
        return Err(SandboxStoreError::InvalidPage);
    }
    let mut session = client.start_session().await.map_err(unavailable)?;
    transaction.start(&mut session).await.map_err(unavailable)?;
    let result = claim_transaction::<P>(database, agent_id, audit_id, cancel, &mut session).await;
    match result {
        Ok(progress) => {
            commit(transaction, &mut session).await?;
            Ok(progress)
        }
        Err(error) => {
            transaction.abort(&mut session).await;
            Err(error)
        }
    }
}

// formal: core — Create the audit, or take over its expired lease under the next fence. | MongoDB driver, BSON and UUID | Return a settled audit unchanged and replace only the exact progress that was read. | agent_log_segments::audit::progress_rules::claim_step
async fn claim_transaction<P: ReadPort>(
    database: &Database,
    agent_id: &str,
    audit_id: &str,
    cancel: bool,
    session: &mut ClientSession,
) -> Result<Progress, SandboxStoreError> {
    let key = id(agent_id, audit_id);
    let audits = collection(database, AUDITS);
    let old = audits
        .find_one(doc! {"_id":&key})
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    let mut progress = if let Some(row) = old.as_ref() {
        read(row.clone(), agent_id, audit_id)?
    } else {
        let (agent, head) = current::<P>(database, agent_id, session, false).await?;
        Progress {
            id: key.clone(),
            format_version: 2,
            agent_id: agent_id.into(),
            incarnation: head.incarnation.clone(),
            audit_id: audit_id.into(),
            holder: String::new(),
            expires_at_ms: 0,
            fence: 0,
            step: 0,
            status: "running".into(),
            through_seq: head.last_seq,
            head_revision: head.revision,
            result_generation: format!("audit-result:{}", uuid::Uuid::new_v4().simple()),
            captured_head: head,
            captured_agent: agent,
            completed: Checkpoint {
                next_ordinal: 0,
                checked_entries: 0,
                checked_bytes: 0,
                previous_seal: None,
                semantic: Default::default(),
            },
            stage: None,
        }
    };
    let stored = StoredClaim {
        status: audit_status(&progress.status).ok_or_else(corrupt)?,
        expires: progress.expires_at_ms,
        fence: progress.fence,
        collecting: matches!(progress.stage, Some(Stage::Collecting { .. })),
    };
    let claim = match claim_step(stored, cancel, now()) {
        ClaimStep::Settled => return Ok(progress),
        ClaimStep::Held => return Err(SandboxStoreError::Conflict),
        ClaimStep::Exhausted => return Err(corrupt()),
        ClaimStep::Write(claim) => claim,
    };
    let expected_fence = progress.fence;
    let expected_step = progress.step;
    progress.fence = claim.fence;
    progress.holder = uuid::Uuid::new_v4().to_string();
    progress.expires_at_ms = claim.expires;
    // A partially collected unit is never promoted. Keep the completed prefix
    // and abandon only that unit's private generation after a crash/reclaim.
    if !claim.keep_stage {
        progress.stage = None;
    }
    if cancel {
        progress.status = "cancelled".into();
    }
    let row = progress.document()?;
    if old.is_some() {
        let mut filter =
            doc! {"_id":&key,"fence":expected_fence,"step":expected_step,"status":"running"};
        if let Some(at) = claim.expired_by {
            filter.insert("expires_at_ms", doc! {"$lte":at});
        }
        let claimed = audits
            .replace_one(filter, row)
            .session(session)
            .await
            .map_err(unavailable)?;
        if !exactly_one_match(claimed.matched_count) {
            return Err(SandboxStoreError::Conflict);
        }
    } else {
        audits
            .insert_one(row)
            .session(session)
            .await
            .map_err(unavailable)?;
    }
    Ok(progress)
}

// formal: core — Decode stored progress and admit only the exact, resumable audit of this Agent. | BSON and layer2_core Agent | Require the stored width of every position before decoding, then compare each copied coordinate with its captured source. | agent_log_segments::audit::progress_rules::progress_admitted
pub fn read(row: Document, agent: &str, audit: &str) -> Result<Progress, SandboxStoreError> {
    let size = bson::serialize_to_vec(&row).map_err(|_| corrupt())?.len();
    if !record_fits(StoredRecord::Progress, size) {
        return Err(corrupt());
    }
    let (record_fields, checkpoint_fields) = progress_integer_fields();
    require_int64(&row, record_fields)?;
    require_int64(
        row.get_document("completed").map_err(|_| corrupt())?,
        checkpoint_fields,
    )?;
    Head::read(
        row.get_document("captured_head")
            .map_err(|_| corrupt())?
            .clone(),
    )?;
    if let Ok(stage) = row.get_document("stage") {
        if stage
            .get_str("phase")
            .is_ok_and(|phase| phase == "promoting")
        {
            require_int64(
                stage.get_document("completed").map_err(|_| corrupt())?,
                checkpoint_fields,
            )?;
        }
    }
    let progress: Progress = bson::deserialize_from_document(row).map_err(|_| corrupt())?;
    progress.captured_head.validate()?;
    if !progress_admitted(
        StoredProgress {
            identity: ProgressIdentity {
                id: &progress.id,
                agent: &progress.agent_id,
                audit: &progress.audit_id,
                incarnation: &progress.incarnation,
            },
            format: progress.format_version,
            status: audit_status(&progress.status),
            staged: progress.stage.is_some(),
            through: progress.through_seq,
            revision: progress.head_revision,
            fence: progress.fence,
            step: progress.step,
            generation: &progress.result_generation,
        },
        ProgressIdentity {
            id: &id(agent, audit),
            agent,
            audit,
            incarnation: &digest::incarnation(&progress.captured_agent),
        },
        captured(&progress),
        stored_checkpoint(&progress.completed),
    ) {
        return Err(corrupt());
    }
    if let Some(stage) = &progress.stage {
        validate_stage(&progress, stage)?;
    }
    Ok(progress)
}

// formal: core — Admit a private stage, and a promoting unit only as the exact next one. | BSON-derived stage type | Compare its generation, checkpoint, tail and cursor with the stored progress. | agent_log_segments::audit::progress_rules::promotion_admitted
fn validate_stage(progress: &Progress, stage: &Stage) -> Result<(), SandboxStoreError> {
    let private = stage_private(
        stage.generation(),
        &progress.result_generation,
        &progress.captured_head.evidence_generation,
    );
    let admitted = match stage {
        Stage::Collecting { .. } => true,
        Stage::Promoting {
            completed,
            tail,
            cursor,
            ..
        } => promotion_admitted(
            PromotingUnit {
                completed: stored_checkpoint(completed),
                tail: *tail,
                cursor: cursor.as_deref(),
            },
            stored_checkpoint(&progress.completed),
            captured(progress),
            (MAX_ENTRIES, MAX_BYTES),
        ),
    };
    if private && admitted {
        Ok(())
    } else {
        Err(corrupt())
    }
}

// formal: no decision — Name the captured Agent and head positions of this progress.
fn captured(progress: &Progress) -> CapturedLog<'_> {
    CapturedLog {
        agent: progress.captured_agent.id.as_str(),
        agent_last: progress.captured_agent.conversation.last_seq,
        head_agent: &progress.captured_head.agent_id,
        incarnation: &progress.captured_head.incarnation,
        last: progress.captured_head.last_seq,
        revision: progress.captured_head.revision,
        ordinal: progress.captured_head.active_ordinal,
        lifetime: progress.captured_head.lifetime_bytes,
        generation: &progress.captured_head.evidence_generation,
    }
}

// formal: no decision — Name the stored positions of a checkpoint and of its semantic state.
fn stored_checkpoint(checkpoint: &Checkpoint) -> StoredCheckpoint {
    StoredCheckpoint {
        next_ordinal: checkpoint.next_ordinal,
        entries: checkpoint.checked_entries,
        bytes: checkpoint.checked_bytes,
        semantic: checkpoint.semantic.through_seq,
    }
}
