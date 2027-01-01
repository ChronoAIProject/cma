use super::rules::{
    charge_page_row, preparation_guard, preparation_matched, scan_advance, scan_query,
    scan_row_in_range, scan_transition, PhaseStep,
};
use super::*;
use crate::{
    agent_log_segments::audit::rules::commit_confirmed,
    transaction_terminal::{
        publication::{commit_transaction, start_transaction},
        GuardedTerminal as _,
    },
};

const PAGE_ROWS: i64 = 64;

impl CoreStore {
    /// Advance the preparation of one answer by one page, in its own transaction.
    // formal: core — Report the new state only after a confirmed commit, and abort after a refusal. | MongoDB driver | An uncertain commit asks for the same preparation again. An unanswered abort is only logged. | agent_log_segments::audit::rules::commit_confirmed
    pub async fn prepare_legacy_answer(
        &self,
        port: &impl LegacyAnswerPort,
        agent_id: &str,
        seq: u64,
    ) -> Result<&'static str> {
        let seq = coordinate(seq)?;
        let agents = self.agents();
        let mut session = agents
            .client()
            .start_session()
            .await
            .map_err(|error| port.unavailable(error))?;
        start_transaction(&mut session)
            .await
            .map_err(|error| port.unavailable(error))?;
        match self
            .advance_legacy_answer(port, agent_id, seq, &mut session)
            .await
        {
            Ok(status) => {
                if commit_confirmed(&commit_transaction(&mut session).await) {
                    Ok(status)
                } else {
                    Err(SandboxStoreError::Unavailable(
                        "Retry the same preparation after an uncertain commit".into(),
                    ))
                }
            }
            Err(error) => {
                if session.abort_guarded().await.is_err() {
                    tracing::warn!("Legacy answer preparation abort was not acknowledged");
                }
                Err(error)
            }
        }
    }

    // formal: core — Use the proved answer window, preparation guard, matching, readiness and canonical text decisions around the original transaction. | legacy_answer::rules::answer_in_window
    async fn advance_legacy_answer(
        &self,
        port: &impl LegacyAnswerPort,
        agent_id: &str,
        seq: i64,
        session: &mut ClientSession,
    ) -> Result<&'static str> {
        let agents = self.agents();
        let agent = current(port, &agents, agent_id, session, false).await?;
        let proofs = self.legacy_answer_proofs();
        let database = proofs.client().database(&proofs.namespace().db);
        let head = coordinate(agent.conversation.last_seq)?;
        if !answer_in_window(i128::from(seq), i128::from(head)) {
            return Err(SandboxStoreError::NotFound);
        }
        enforce_account_gate(port, port.fence_subject(&database, &agent, session).await)?;

        let log = majority_collection(&database, "agent_log");
        let answer = point(port, &log, &agent, seq, session, false).await?;
        answer_content(&answer)?;
        let id = key(&agent, seq);
        let stored = proofs
            .find_one(doc! {"_id":&id})
            .session(&mut *session)
            .await
            .map_err(|error| port.unavailable(error))?;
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
        let (ready, status) = preparation_dispatch(&proof.phase);
        if let Some((start, end)) = ready {
            start.verify(&point(port, &log, &agent, start.seq, session, false).await?)?;
            end.verify(&point(port, &log, &agent, end.seq, session, false).await?)?;
            return Ok(status);
        }

        // Use the same aggregate write boundary as append and deletion. Each page
        // proves consecutive rows in one snapshot of the append-only legacy log.
        let guard = preparation_guard(agent_id, coordinate(agent.revision)?, head);
        let result = agents
            .update_one(
                doc! {"_id":guard.agent,"revision":guard.revision,"last_seq":guard.head,
                "document_schema_version":guard.schema,QUARANTINE_FIELD:{"$exists":guard.quarantine_exists}},
                doc! {"$set":{"last_seq":guard.head}},
            )
            .session(&mut *session)
            .await
            .map_err(|error| port.unavailable(error))?;
        if !preparation_matched(result.matched_count) {
            return Err(SandboxStoreError::Conflict);
        }
        proof.phase = scan_page(port, &log, &agent, proof.phase, seq, session).await?;
        let (_, status) = preparation_dispatch(&proof.phase);
        let row = bson::serialize_to_document(&proof).map_err(|_| corrupt())?;
        proofs
            .replace_one(doc! {"_id":id}, row)
            .upsert(true)
            .session(session)
            .await
            .map_err(|error| port.unavailable(error))?;
        tracing::debug!(status, "Legacy final-answer preparation advanced");
        Ok(status)
    }
}

// formal: core — Execute the proved scan query, page budget and canonical event transitions on the original MongoDB cursor. | legacy_answer::rules::scan_transition
async fn scan_page(
    port: &impl LegacyAnswerPort,
    log: &Collection<Document>,
    agent: &Agent,
    mut phase: Phase<Witness>,
    answer: i64,
    session: &mut ClientSession,
) -> Result<Phase<Witness>> {
    let head = coordinate(agent.conversation.last_seq)?;
    let query = scan_query(&phase, head).ok_or(SandboxStoreError::NotFound)?;
    if let Some(start) = query.verify_start {
        start.verify(&point(port, log, agent, start.seq, session, false).await?)?;
    }
    let filter = doc! {query.first_field:query.first_bound,query.second_field:query.second_bound};
    let direction = query.direction;
    let mut expected = query.expected;
    let mut cursor = log
        .clone_with_type::<bson::RawDocumentBuf>()
        .find(doc! {"agent_id":agent.id.as_str(),"seq":filter})
        .hint(Hint::Name("agent_log_sequence".into()))
        .sort(doc! {"seq":query.order})
        .limit(PAGE_ROWS)
        .batch_size(1)
        .session(&mut *session)
        .await
        .map_err(|error| port.unavailable(error))?;
    let mut bytes = 0_usize;
    for _ in 0..PAGE_ROWS {
        if !scan_row_in_range(expected, head) {
            return Err(SandboxStoreError::NotFound);
        }
        let row = cursor
            .next(&mut *session)
            .await
            .transpose()
            .map_err(|error| port.unavailable(error))?
            .ok_or(SandboxStoreError::SequenceConflict)?;
        let size = row.as_bytes().len();
        // An individual source row may exceed the page budget. MongoDB bounds
        // that row separately. Consume it alone so a retry can make progress.
        let Some(charged) = charge_page_row(bytes, size) else {
            break;
        };
        let row = entry(
            port,
            &Document::try_from(&row).map_err(|_| corrupt())?,
            agent,
            expected,
        )?;
        match scan_transition(phase, expected, row.seq, answer_event(&row.kind), answer) {
            PhaseStep::ReadStart { after } => {
                return Ok(Phase::Suffix {
                    start: Witness::new(&row)?,
                    after,
                });
            }
            PhaseStep::ReadEnd { start } => {
                return Ok(Phase::Ready {
                    start,
                    end: Witness::new(&row)?,
                });
            }
            PhaseStep::Continue(next) => phase = next,
            PhaseStep::Refuse => return Err(SandboxStoreError::NotFound),
            PhaseStep::Corrupt => return Err(corrupt()),
        }
        expected = scan_advance(expected, head, direction).ok_or(SandboxStoreError::NotFound)?;
        bytes = charged;
    }
    Ok(phase)
}
