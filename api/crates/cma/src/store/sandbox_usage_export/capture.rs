use super::super::sandbox_events::TransactionEventError;
use super::*;
use cma_usage::usage_export::custody_records::capture_document;
use layer2_core::sandbox_usage::{SandboxUsage, UsageEvent};
use mongodb::ClientSession;

impl CaptureStore {
    pub(in crate::store) async fn record(
        &self,
        session: &mut ClientSession,
        state: &SandboxUsage,
        event: &UsageEvent,
        sandbox: &layer2_core::sandbox::Sandbox,
    ) -> Result<(), TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        layer2_core::sandbox_usage_evidence::project(event, event.started_at)
            .map_err(|_| Domain(corrupt()))?;
        let identity =
            doc! {"namespace":&self.config.namespace,"owner_issuer":&self.config.owner_issuer};
        let parent = self
            .collection("sandboxes")
            .update_one(
                doc! {
                    "_id":event.sandbox_id.as_str(), "owner":event.owner.as_str(),
                    "$or":[{"usage_capture_identity_v1":{"$exists":false}},
                        {"usage_capture_identity_v1":&identity}],
                },
                doc! {"$inc":{"usage_capture_fence_v1":1_i64},
                "$set":{"usage_capture_identity_v1":identity}},
            )
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        if parent.matched_count != 1 {
            return Err(Domain(corrupt()));
        }
        let (mut stream, fresh) = self.stream(session, state, event).await?;
        let capture = capture_document(&stream, fresh, state, event)
            .map_err(evidence_error)
            .map_err(Domain)?;
        self.collection(CAPTURES)
            .insert_one(capture)
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        stream.last_revision = event.revision;
        stream.last_ended_at = event.ended_at;
        stream.resource = records::resource_snapshot(sandbox);
        let document = stream.document().map_err(evidence_error).map_err(Domain)?;
        if fresh {
            self.collection(STREAMS)
                .insert_one(document)
                .session(&mut *session)
                .await
                .map_err(Driver)?;
        } else {
            let updated = self
                .collection(STREAMS)
                .replace_one(doc! {"_id":&stream.id}, document)
                .session(&mut *session)
                .await
                .map_err(Driver)?;
            if updated.matched_count != 1 {
                return Err(Domain(corrupt()));
            }
        }
        self.fence_completeness_source(session, &stream).await?;
        Ok(())
    }
}
