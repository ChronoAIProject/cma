//! Fold lifecycle observations and write their exact retained ledger batch.
use mongodb::ClientSession;

use crate::{
    sandbox_usage::{Observation, SandboxUsage, UsageEvent},
    usage_lifecycle_fold::usage_lifecycle_fold,
    usage_record_codec::event_document,
    usage_store_rules::{usage_batch_write, UsageBatchWrite},
};

use super::usage_persistence::{
    UsagePersistence, UsageSourceEvent, UsageStateWrite, UsageWriteError,
};
use mongodb::bson::Document;

pub struct PlannedUsageWrites {
    pub state_write: UsageStateWrite,
    pub event_docs: Vec<Document>,
    pub emitted: Vec<(SandboxUsage, UsageEvent)>,
}

impl UsagePersistence<'_> {
    // formal: core — Fold every original event before using the final emitted state and ordered BSON records. | crate::usage_lifecycle_fold::usage_lifecycle_fold
    pub async fn plan_lifecycle_events<'event>(
        &self,
        session: &mut ClientSession,
        sandbox: &Observation<'_>,
        events: impl ExactSizeIterator<Item = UsageSourceEvent<'event>> + Send,
        expected_revision: Option<u64>,
        prefetched: Option<Option<Document>>,
    ) -> Result<Option<PlannedUsageWrites>, UsageWriteError> {
        if matches!(usage_batch_write(events.len()), UsageBatchWrite::None) {
            return Ok(None);
        }
        let initial = self
            .load_previous_state(session, sandbox, prefetched)
            .await?;
        let prior_revision = initial.as_ref().map(|state| state.revision);
        let frames = events.collect::<Vec<_>>();
        let emitted = usage_lifecycle_fold(initial, sandbox, &frames, expected_revision)
            .map_err(|error| UsageWriteError::Corrupt(error.to_string()))?;
        let Some((final_state, _)) = emitted.last() else {
            return Ok(None);
        };
        let state_write = self.state_write(sandbox, prior_revision, final_state)?;
        let event_docs = emitted
            .iter()
            .map(|(_, event)| event_document(event, self.version))
            .collect::<Result<Vec<_>, _>>()
            .map_err(UsageWriteError::Corrupt)?;
        Ok(Some(PlannedUsageWrites {
            state_write,
            event_docs,
            emitted,
        }))
    }

    // formal: core — Commit the fenced state first and the exact single or ordered multi-event insert second on the original MongoDB session. | usage_batch_write
    pub async fn record_lifecycle_events<'event>(
        &self,
        session: &mut ClientSession,
        sandbox: &Observation<'_>,
        events: impl ExactSizeIterator<Item = UsageSourceEvent<'event>> + Send,
        expected_revision: Option<u64>,
        prefetched: Option<Option<Document>>,
    ) -> Result<Vec<(SandboxUsage, UsageEvent)>, UsageWriteError> {
        let Some(mut planned) = self
            .plan_lifecycle_events(session, sandbox, events, expected_revision, prefetched)
            .await?
        else {
            return Ok(Vec::new());
        };
        self.apply_state_write(session, planned.state_write).await?;
        match usage_batch_write(planned.event_docs.len()) {
            UsageBatchWrite::Single => {
                self.events
                    .insert_one(planned.event_docs.pop().expect("single usage event"))
                    .session(&mut *session)
                    .await
                    .map_err(UsageWriteError::Driver)?;
            }
            UsageBatchWrite::Multiple { ordered } => {
                self.events
                    .insert_many(planned.event_docs)
                    .ordered(ordered)
                    .session(&mut *session)
                    .await
                    .map_err(UsageWriteError::Driver)?;
            }
            UsageBatchWrite::None => {}
        }
        Ok(planned.emitted)
    }
}
