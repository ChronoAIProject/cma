use super::*;
use crate::store::{
    account_deletions,
    sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome},
    transaction_terminal::GuardedTerminal as _,
};
use mongodb::Client;

const PAGE_ROWS: i64 = 64;
const PAGE_BYTES: usize = 4 * 1024 * 1024;

pub(in crate::store) async fn advance(
    client: &Client,
    database: &Database,
    agent_id: &str,
    seq: u64,
) -> Result<&'static str> {
    let seq = coordinate(seq)?;
    let mut session = client.start_session().await.map_err(unavailable)?;
    start_transaction(&mut session).await.map_err(unavailable)?;
    match advance_in_session(database, agent_id, seq, &mut session).await {
        Ok(status) => match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Ok(status),
            _ => Err(SandboxStoreError::Unavailable(
                "Retry the same preparation after an uncertain commit".into(),
            )),
        },
        Err(error) => {
            if session.abort_guarded().await.is_err() {
                tracing::warn!("Legacy answer preparation abort was not acknowledged");
            }
            Err(error)
        }
    }
}

async fn advance_in_session(
    database: &Database,
    agent_id: &str,
    seq: i64,
    session: &mut ClientSession,
) -> Result<&'static str> {
    let agents = majority_collection(database, "agents");
    let agent = current(&agents, agent_id, session, false).await?;
    let head = coordinate(agent.conversation.last_seq)?;
    if seq < 2 || seq >= head {
        return Err(SandboxStoreError::NotFound);
    }
    if account_deletions::fence_subject_in_session(database, &agent.owner, session)
        .await
        .map_err(unavailable)?
    {
        return Err(SandboxStoreError::AccountDeletionInProgress);
    }

    let log = majority_collection(database, "agent_log");
    let answer = point(&log, &agent, seq, session, false).await?;
    answer_content(&answer)?;
    let id = key(&agent, seq);
    let proofs = proofs(database);
    let stored = proofs
        .find_one(doc! {"_id":&id})
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    let mut proof = match stored {
        Some(row) => Proof::decode(row, &agent, seq)?,
        None => Proof {
            id: id.clone(),
            owner: agent.owner.as_str().to_owned(),
            answer: Witness::new(&answer)?,
            phase: Phase::Prefix { before: seq },
        },
    };
    proof.answer.verify(&answer)?;
    if let Phase::Ready { start, end } = &proof.phase {
        start.verify(&point(&log, &agent, start.seq, session, false).await?)?;
        end.verify(&point(&log, &agent, end.seq, session, false).await?)?;
        return Ok("ready");
    }

    // Use the same aggregate write boundary as append and deletion. Each page
    // proves consecutive rows in one snapshot of the append-only legacy log.
    if agents
        .update_one(
            doc! {"_id":agent_id,"revision":coordinate(agent.revision)?,"last_seq":head,
            "document_schema_version":1_i64,QUARANTINE_FIELD:{"$exists":false}},
            doc! {"$set":{"last_seq":head}},
        )
        .session(&mut *session)
        .await
        .map_err(unavailable)?
        .matched_count
        != 1
    {
        return Err(SandboxStoreError::Conflict);
    }
    proof.phase = scan_page(&log, &agent, proof.phase, seq, session).await?;
    let status = if matches!(proof.phase, Phase::Ready { .. }) {
        "ready"
    } else {
        "preparing"
    };
    let row = bson::serialize_to_document(&proof).map_err(|_| corrupt())?;
    proofs
        .replace_one(doc! {"_id":id}, row)
        .upsert(true)
        .session(session)
        .await
        .map_err(unavailable)?;
    tracing::debug!(status, "Legacy final-answer preparation advanced");
    Ok(status)
}

async fn scan_page(
    log: &Collection<Document>,
    agent: &Agent,
    mut phase: Phase,
    answer: i64,
    session: &mut ClientSession,
) -> Result<Phase> {
    let head = coordinate(agent.conversation.last_seq)?;
    let (filter, direction, mut expected) = match &phase {
        Phase::Prefix { before } => (doc! {"$lt":before,"$gt":0_i64}, -1, before - 1),
        Phase::Suffix { start, after } if *after < head => {
            start.verify(&point(log, agent, start.seq, session, false).await?)?;
            (doc! {"$gt":after,"$lte":head}, 1, after + 1)
        }
        _ => return Err(SandboxStoreError::NotFound),
    };
    let mut cursor = log
        .clone_with_type::<bson::RawDocumentBuf>()
        .find(doc! {"agent_id":agent.id.as_str(),"seq":filter})
        .hint(Hint::Name("agent_log_sequence".into()))
        .sort(doc! {"seq":direction})
        .limit(PAGE_ROWS)
        .batch_size(1)
        .session(&mut *session)
        .await
        .map_err(unavailable)?;
    let mut bytes = 0_usize;
    for _ in 0..PAGE_ROWS {
        if expected <= 0 || expected > head {
            return Err(SandboxStoreError::NotFound);
        }
        let row = cursor
            .next(&mut *session)
            .await
            .transpose()
            .map_err(unavailable)?
            .ok_or(SandboxStoreError::SequenceConflict)?;
        let size = row.as_bytes().len();
        // An individual source row may exceed the page budget. MongoDB bounds
        // that row separately. Consume it alone so a retry can make progress.
        if bytes > 0 && bytes.saturating_add(size) > PAGE_BYTES {
            break;
        }
        let row = entry(
            &Document::try_from(&row).map_err(|_| corrupt())?,
            agent,
            expected,
        )?;
        match &mut phase {
            Phase::Prefix { before } => {
                if matches!(row.kind, AgentLogKind::TurnStarted { turn_sequence, .. } if turn_sequence == row.seq)
                {
                    return Ok(Phase::Suffix {
                        start: Witness::new(&row)?,
                        after: answer,
                    });
                }
                *before = expected;
            }
            Phase::Suffix { start, after } => {
                if row.kind
                    == (AgentLogKind::TurnCompleted {
                        turn_sequence: start.seq as u64,
                    })
                {
                    return Ok(Phase::Ready {
                        start: start.clone(),
                        end: Witness::new(&row)?,
                    });
                }
                if matches!(
                    row.kind,
                    AgentLogKind::AgentMessage { .. } | AgentLogKind::OwnerMessage { .. }
                ) {
                    return Err(SandboxStoreError::NotFound);
                }
                *after = expected;
            }
            Phase::Ready { .. } => return Err(corrupt()),
        }
        if breaks_answer_turn(&row.kind) {
            return Err(SandboxStoreError::NotFound);
        }
        if direction == 1 && expected == head {
            return Err(SandboxStoreError::NotFound);
        }
        expected += i64::from(direction);
        bytes += size;
    }
    Ok(phase)
}
