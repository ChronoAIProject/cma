use super::super::sandbox_events::TransactionEventError;
use super::super::sandbox_mongo::{
    commit_transaction, is_duplicate_key, is_transient, start_transaction, CommitOutcome,
    TRANSACTION_ATTEMPTS,
};
use super::{
    payload,
    records::{encode, number, Captured, Stream},
    *,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_usage::usage_export::allocated_projection::{self, ProjectionStep};
use mongodb::ClientSession;

impl CaptureStore {
    pub(crate) async fn project_one(&self, id: &str, now: u64) -> Result<bool, SandboxStoreError> {
        for attempt in 0..TRANSACTION_ATTEMPTS {
            retry_delay(attempt).await;
            let mut session = self.client.start_session().await.map_err(unavailable)?;
            start_transaction(&mut session).await.map_err(unavailable)?;
            let projected = match self.project_in(&mut session, id, now).await {
                Ok(projected) => projected,
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    match error {
                        TransactionEventError::Driver(error)
                            if is_transient(&error) || is_duplicate_key(&error) =>
                        {
                            continue;
                        }
                        TransactionEventError::Driver(error) => return Err(unavailable(error)),
                        TransactionEventError::Domain(error) => return Err(error),
                    }
                }
            };
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => return Ok(projected),
                CommitOutcome::Retry(_) => continue,
                CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                    return Err(unavailable(error));
                }
            }
        }
        Err(SandboxStoreError::Conflict)
    }

    async fn project_in(
        &self,
        session: &mut ClientSession,
        id: &str,
        now: u64,
    ) -> Result<bool, TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        let Some(document) = self
            .collection(CAPTURES)
            .find_one(doc! {"_id":id})
            .session(&mut *session)
            .await
            .map_err(Driver)?
        else {
            return Ok(false);
        };
        let capture = read_capture(&document).map_err(Domain)?;
        if document
            .get_bool("complete")
            .map_err(|_| Domain(corrupt()))?
        {
            return Ok(false);
        }
        let mut stream = Stream::read(
            &self
                .collection(STREAMS)
                .find_one(doc! {"_id":&capture.stream_id})
                .session(&mut *session)
                .await
                .map_err(Driver)?
                .ok_or_else(|| Domain(corrupt()))?,
        )
        .map_err(evidence_error)
        .map_err(Domain)?;
        match allocated_projection::decide_projection(&stream, &capture)
            .map_err(evidence_error)
            .map_err(Domain)?
        {
            ProjectionStep::Hold(reason) => {
                self.collection(CAPTURES)
                    .update_one(
                        doc! {"_id":id,"complete":false},
                        doc! {"$set":{"projection_hold":reason}},
                    )
                    .session(&mut *session)
                    .await
                    .map_err(Driver)?;
                return Ok(false);
            }
            ProjectionStep::Wait => return Ok(false),
            ProjectionStep::Project => {}
        }
        let cursor = u64::try_from(
            document
                .get_i64("next_second")
                .map_err(|_| Domain(corrupt()))?,
        )
        .map_err(|_| Domain(corrupt()))?;
        let batch = layer2_core::sandbox_usage_evidence::project(&capture.source, cursor)
            .map_err(|_| Domain(corrupt()))?;
        let part = (cursor / 60 - capture.source.started_at / 60)
            / layer2_core::sandbox_usage_evidence::MAX_FACTS as u64;
        let ids = payload::Ids::for_window(&stream, &capture, part, &batch.facts);
        if stream.sequence == 0 {
            let event = payload::opening(&stream, &capture, &ids.opening, now)
                .map_err(evidence_error)
                .map_err(Domain)?;
            self.append(session, &mut stream, &capture, -1, &event)
                .await?;
        }
        let event = payload::usage(&stream, &capture, &batch.facts, &ids, part, now)
            .map_err(evidence_error)
            .map_err(Domain)?;
        let facts = batch.facts.iter().zip(&ids.facts).map(|(fact, fact_id)| {
            Ok(doc! {
                "_id":fact_id, "document_schema_version":1_i64,"stream_id":&stream.id,
                "owner":&stream.owner,"sandbox_id":&stream.sandbox_id,
                "source_id":id,"part":number(fact.part).map_err(Domain)?,
                "record":encode(fact).map_err(Domain)?,"source_digest":document.get_str("source_digest").map_err(|_| Domain(corrupt()))?,
            })
        }).collect::<Result<Vec<_>, TransactionEventError>>()?;
        if !facts.is_empty() {
            self.collection(EVIDENCE)
                .insert_many(facts)
                .session(&mut *session)
                .await
                .map_err(Driver)?;
        }
        self.append(
            session,
            &mut stream,
            &capture,
            number(part).map_err(Domain)?,
            &event,
        )
        .await?;
        if batch.complete {
            stream.projected_revision = Some(capture.source.revision);
        }
        let changed = self.collection(CAPTURES).update_one(doc! {"_id":id,"next_second":number(cursor).map_err(Domain)?,"complete":false},
            doc! {"$set":{"next_second":number(batch.next_second).map_err(Domain)?,"complete":batch.complete}})
            .session(&mut *session).await.map_err(Driver)?;
        if changed.matched_count != 1 {
            return Err(Domain(SandboxStoreError::Conflict));
        }
        let changed = self
            .collection(STREAMS)
            .replace_one(
                doc! {"_id":&stream.id},
                stream.document().map_err(evidence_error).map_err(Domain)?,
            )
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        if changed.matched_count != 1 {
            return Err(Domain(SandboxStoreError::Conflict));
        }
        self.fence_completeness_source(session, &stream).await?;
        Ok(true)
    }

    async fn append(
        &self,
        session: &mut ClientSession,
        stream: &mut Stream,
        capture: &Captured,
        part: i64,
        event: &serde_json::Value,
    ) -> Result<(), TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        let append = allocated_projection::prepare_append(stream, capture, part, event)
            .map_err(evidence_error)
            .map_err(Domain)?;
        self.collection(OUTBOX)
            .insert_one(append.document)
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        stream.sequence = append.sequence;
        stream.previous_digest = Some(append.digest);
        Ok(())
    }
}

pub(super) fn read_capture(document: &Document) -> Result<Captured, SandboxStoreError> {
    allocated_projection::read_capture(document).map_err(evidence_error)
}
