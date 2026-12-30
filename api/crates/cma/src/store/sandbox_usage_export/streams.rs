use super::super::sandbox_events::TransactionEventError;
use super::{records::Stream, *};
use cma_usage::usage_export::custody_records::{new_stream, stream_matches};
use layer2_core::sandbox_usage::{SandboxUsage, UsageEvent};
use mongodb::ClientSession;

impl CaptureStore {
    pub(super) async fn stream(
        &self,
        session: &mut ClientSession,
        state: &SandboxUsage,
        event: &UsageEvent,
    ) -> Result<(Stream, bool), TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        let existing = self
            .collection(STREAMS)
            .find_one(doc! {
                "namespace":&self.config.namespace, "sandbox_id":event.sandbox_id.as_str(),
                "created_at":records::number(state.created_at).map_err(Domain)?,
            })
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        if let Some(existing) = existing {
            let stream = Stream::read(&existing)
                .map_err(evidence_error)
                .map_err(Domain)?;
            if !stream_matches(&stream, &self.config.owner_issuer, state, event) {
                return Err(Domain(corrupt()));
            }
            return Ok((stream, false));
        }
        Ok((
            new_stream(
                &self.config.namespace,
                &self.config.owner_issuer,
                state,
                event,
            ),
            true,
        ))
    }
}
