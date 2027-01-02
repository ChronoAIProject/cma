//! Usage state and event writes on the caller's original MongoDB session.
use crate::{
    sandbox_usage::{
        observe, observe_capture_checkpoint, observe_funded_checkpoint, rebaseline, timestamp,
        Observation, SandboxUsage, UsageEvent,
    },
    usage_record_codec::{event_document, read_state, state_document},
    usage_save_custody_rules::{usage_source_dispatch, UsageSourceDispatch},
    usage_store_rules::{
        usage_expected_source, usage_index_layout,
        usage_observation_action, usage_parent_matches, usage_prior, usage_replace_applied,
        usage_state_fence, UsageObservationAction, UsagePrior, UsageRecordMode, UsageStateFence,
    },
};
use cma_kit_mongo::signed;
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection, IndexModel,
};

pub enum UsageWriteError {
    Driver(mongodb::error::Error),
    Corrupt(String),
    IdentityMismatch,
    StateWriteMiss,
}

pub struct UsagePersistence<'a> {
    pub states: &'a Collection<Document>,
    pub events: &'a Collection<Document>,
    pub version: i64,
}

pub const USAGE_EVENTS: &str = "sandbox_usage_events";

// formal: core — Declare the proved state index in the MongoDB driver representation. | usage_store_rules::usage_index_layout
pub fn state_indexes() -> [IndexModel; 1] {
    let layout = usage_index_layout();
    [IndexModel::builder()
        .keys(
            layout
                .state
                .into_iter()
                .map(|field| (field.to_owned(), Bson::Int32(layout.direction)))
                .collect::<Document>(),
        )
        .build()]
}

// formal: core — Declare the proved ledger and delivery indexes in the original order. | usage_store_rules::usage_index_layout
pub fn event_indexes() -> [IndexModel; 3] {
    let layout = usage_index_layout();
    let index = |keys: &[&str]| {
        IndexModel::builder()
            .keys(
                keys.iter()
                    .map(|field| ((*field).to_owned(), Bson::Int32(layout.direction)))
                    .collect::<Document>(),
            )
            .build()
    };
    [
        index(&layout.ledger),
        index(&layout.owner),
        index(&layout.delivery),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct UsageSourceEvent<'a> {
    pub seq: u64,
    pub at: &'a str,
}

pub enum UsageStateWrite {
    Insert(Document),
    Replace {
        filter: Document,
        document: Document,
    },
}

impl UsagePersistence<'_> {
    // formal: core — Decode the retained state using the actual MongoDB session and bind its owner and creation time to the original Sandbox. | usage_store_rules::usage_parent_matches
    pub async fn load_previous_state(
        &self,
        session: &mut ClientSession,
        sandbox: &Observation<'_>,
        prefetched: Option<Option<Document>>,
    ) -> Result<Option<SandboxUsage>, UsageWriteError> {
        let current = match usage_prior(prefetched) {
            UsagePrior::Supplied(current) => current,
            UsagePrior::Read => self
                .states
                .find_one(doc! { "_id": sandbox.id.as_str() })
                .session(&mut *session)
                .await
                .map_err(UsageWriteError::Driver)?,
        };
        let previous = current
            .as_ref()
            .map(|row| read_state(row, self.version))
            .transpose()
            .map_err(UsageWriteError::Corrupt)?;
        if let Some(state) = &previous {
            let created_at = timestamp(&sandbox.created_at)
                .map_err(|error| UsageWriteError::Corrupt(error.to_string()))?;
            if !usage_parent_matches(
                (state.owner.as_str(), state.created_at),
                (sandbox.owner.as_str(), created_at),
            ) {
                return Err(UsageWriteError::IdentityMismatch);
            }
        }
        Ok(previous)
    }

    // formal: core — Select rebaseline for the actual diverged source, then persist state before its ledger event on the unchanged session. | usage_save_custody_rules::usage_source_dispatch
    pub async fn record(
        &self,
        session: &mut ClientSession,
        sandbox: &Observation<'_>,
        source_seq: u64,
        at: &str,
        expected_source: (u64, u64),
        mode: impl FnOnce() -> UsageRecordMode,
        prefetched: Option<Option<Document>>,
    ) -> Result<Option<(SandboxUsage, UsageEvent)>, UsageWriteError> {
        let before = self
            .load_previous_state(session, sandbox, prefetched)
            .await?;
        let previous = before.as_ref();
        let observation = observe_source(previous, sandbox, source_seq, at, expected_source, mode)?;
        let Some((state, event)) = observation else {
            return Ok(None);
        };
        let state_write =
            self.state_write(sandbox, previous.map(|state| state.revision), &state)?;
        self.apply_state_write(session, state_write).await?;
        self.events
            .insert_one(event_document(&event, self.version).map_err(UsageWriteError::Corrupt)?)
            .session(&mut *session)
            .await
            .map_err(UsageWriteError::Driver)?;
        Ok(Some((state, event)))
    }

    // formal: core — Reuse the event's actual sequence and the observed or supplied Sandbox revision before the ledger write. | usage_store_rules::usage_expected_source
    pub async fn record_lifecycle(
        &self,
        session: &mut ClientSession,
        sandbox: &Observation<'_>,
        event: UsageSourceEvent<'_>,
        expected_revision: Option<u64>,
        prefetched: Option<Option<Document>>,
    ) -> Result<Option<(SandboxUsage, UsageEvent)>, UsageWriteError> {
        let expected = usage_expected_source(event.seq, expected_revision, sandbox.revision);
        self.record(
            session,
            sandbox,
            event.seq,
            event.at,
            expected,
            || UsageRecordMode::Lifecycle,
            prefetched,
        )
        .await
    }

    // formal: core — Encode the successor before signing the prior revision and building its exact owner fence. | usage_store_rules::usage_state_fence
    pub(super) fn state_write(
        &self,
        sandbox: &Observation<'_>,
        prior: Option<u64>,
        state: &SandboxUsage,
    ) -> Result<UsageStateWrite, UsageWriteError> {
        let document = state_document(state, self.version).map_err(UsageWriteError::Corrupt)?;
        match usage_state_fence(sandbox.id.as_str(), sandbox.owner.as_str(), prior) {
            UsageStateFence::Insert => Ok(UsageStateWrite::Insert(document)),
            UsageStateFence::Replace {
                id,
                owner,
                revision,
            } => {
                let revision =
                    signed(revision, "usage revision").map_err(UsageWriteError::Corrupt)?;
                Ok(UsageStateWrite::Replace {
                    filter: doc! {"_id":id,"owner":owner,"revision":revision},
                    document,
                })
            }
        }
    }

    // formal: core — Accept exactly one applied replacement in the caller's original session. | usage_store_rules::usage_replace_applied
    pub(super) async fn apply_state_write(
        &self,
        session: &mut ClientSession,
        write: UsageStateWrite,
    ) -> Result<(), UsageWriteError> {
        match write {
            UsageStateWrite::Insert(document) => {
                self.states
                    .insert_one(document)
                    .session(&mut *session)
                    .await
                    .map_err(UsageWriteError::Driver)?;
            }
            UsageStateWrite::Replace { filter, document } => {
                let updated = self
                    .states
                    .replace_one(filter, document)
                    .session(&mut *session)
                    .await
                    .map_err(UsageWriteError::Driver)?;
                if !usage_replace_applied(updated.matched_count) {
                    return Err(UsageWriteError::StateWriteMiss);
                }
            }
        }
        Ok(())
    }
}

// formal: core — Rebaseline the actual diverged prior state before evaluating the observation mode. | usage_save_custody_rules::usage_source_dispatch
pub(super) fn observe_source(
    previous: Option<&SandboxUsage>,
    sandbox: &Observation<'_>,
    source_seq: u64,
    at: &str,
    expected_source: (u64, u64),
    mode: impl FnOnce() -> UsageRecordMode,
) -> Result<Option<(SandboxUsage, UsageEvent)>, UsageWriteError> {
    let observation = match usage_source_dispatch(previous, expected_source) {
        UsageSourceDispatch::Rebaseline(previous) => rebaseline(previous, sandbox, source_seq, at),
        UsageSourceDispatch::ReadMode(previous) => match usage_observation_action(mode()) {
            UsageObservationAction::Funded => {
                observe_funded_checkpoint(previous, sandbox, source_seq, at)
            }
            UsageObservationAction::Capture => {
                observe_capture_checkpoint(previous, sandbox, source_seq, at)
            }
            UsageObservationAction::Standard { checkpoint } => {
                observe(previous, sandbox, source_seq, at, checkpoint)
            }
        },
    };
    observation.map_err(|error| UsageWriteError::Corrupt(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{sandbox_metrics::Status, sandbox_usage::UsageEventKind};
    use cma_types::{SandboxId, SubjectId};

    #[test]
    fn revision_only_divergence_rebaselines_without_reading_funded_mode() {
        let id = SandboxId("sbx_fixture".into());
        let owner = SubjectId::new("owner-fixture");
        let input = Observation {
            id: &id,
            owner: &owner,
            name: "fixture",
            status: Status::Active,
            created_at: "2023-11-14T22:13:20Z",
            revision: 7,
            has_runtime: true,
            cpu_millis: 250,
            memory_mib: 512,
            home: None,
        };
        let prior = observe(None, &input, 1, input.created_at, false).unwrap().unwrap().0;
        let mut mode_reads = 0;
        let observed = observe_source(
            Some(&prior), &input, 2, "2023-11-14T22:13:25Z", (prior.source_seq, 8),
            || {
                mode_reads += 1;
                UsageRecordMode::FundedCheckpoint
            },
        );
        let Ok(Some(observed)) = observed else {
            panic!("revision-only mismatch should produce a rebaseline");
        };
        assert_eq!(mode_reads, 0);
        assert_eq!(observed.0.source_seq, 2);
        assert_eq!(observed.0.source_revision, 7);
        assert_eq!(observed.1.kind, UsageEventKind::Baseline);
        let _ = observe_source(
            Some(&prior), &input, 2, "2023-11-14T22:13:25Z", (prior.source_seq, prior.source_revision),
            || {
                mode_reads += 1;
                UsageRecordMode::FundedCheckpoint
            },
        );
        assert_eq!(mode_reads, 1);
    }
}
