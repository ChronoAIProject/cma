use super::super::sandbox_events::TransactionEventError;
use super::{
    outbox::MAX_EVENT_BYTES,
    payload,
    project::read_versioned_capture,
    records::{number, Captured, Stream},
    records_v2::Version,
    *,
};
use mongodb::ClientSession;
use serde_json::Value;

impl CaptureStore {
    pub(super) async fn skipped_source_refs(
        &self,
        session: &mut ClientSession,
        stream: &Stream,
        current: &Captured,
    ) -> Result<Vec<Value>, TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        let last = self
            .collection(OUTBOX)
            .find_one(doc! {
                "stream_id": &stream.id,
                "sequence": number(stream.sequence).map_err(Domain)?,
            })
            .session(&mut *session)
            .await
            .map_err(Driver)?
            .ok_or_else(|| Domain(corrupt()))?;
        let last = FrozenUsageEvent::read(&last).map_err(Domain)?;
        if stream.previous_digest.as_deref() != Some(last.digest.as_str()) {
            return Err(Domain(corrupt()));
        }
        let wire: Value = serde_json::from_slice(&last.payload).map_err(|_| Domain(corrupt()))?;
        let emitted = wire["source_refs"]
            .as_array()
            .and_then(|refs| refs.last())
            .and_then(|reference| reference["revision"].as_str())
            .and_then(|revision| revision.parse::<u64>().ok())
            .ok_or_else(|| Domain(corrupt()))?;
        let revision = current.source.revision;
        let distance = revision
            .checked_sub(emitted)
            .ok_or_else(|| Domain(corrupt()))?;
        if distance <= 1 {
            return Ok(Vec::new());
        }
        let mut expected = emitted + 1;
        let mut rows = self
            .collection(CAPTURES)
            .find(doc! {
                "stream_id": &stream.id,
                "revision": {
                    "$gte": number(expected).map_err(Domain)?,
                    "$lt": number(revision).map_err(Domain)?,
                },
            })
            .sort(doc! { "revision": 1 })
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        let mut refs = Vec::new();
        let mut bytes = 0;
        while let Some(row) = rows.next(&mut *session).await.transpose().map_err(Driver)? {
            let (skipped, version) = read_versioned_capture(&row).map_err(Domain)?;
            if !matches!(version, Version::V2(_))
                || row.get_bool("complete").ok() != Some(true)
                || skipped.source_gap
                || skipped.source.revision != expected
                || skipped.previous_revision != Some(expected - 1)
                || skipped.source.started_at != skipped.source.ended_at
                || skipped.source.ended_at != current.source.started_at
                || skipped.source.owner != current.source.owner
                || skipped.source.sandbox_id != current.source.sandbox_id
            {
                return Err(Domain(corrupt()));
            }
            let reference = payload::source_ref(&skipped.source, 0);
            bytes += serde_json::to_vec(&reference)
                .map_err(|_| Domain(corrupt()))?
                .len()
                + 1;
            if bytes > MAX_EVENT_BYTES {
                return Err(Domain(SandboxStoreError::Unavailable(
                    "allocated usage source references exceed the wire size limit".into(),
                )));
            }
            refs.push(reference);
            expected += 1;
        }
        if expected != revision {
            return Err(Domain(corrupt()));
        }
        Ok(refs)
    }
}
