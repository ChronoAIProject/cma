//! Confirm an immutable Channel event through a read-only snapshot.

use super::{read_event, ChannelUsageRecords, UsageError};
use crate::rules::channel_usage::{channel_commit_read, retained_revision_covers_commit};
use layer2_core::sandbox::{
    channel_usage::{AgentChannelUsageState, ChannelUsageEvent, ChannelUsageMutation},
    same_agent_creation_provenance,
    store::SandboxStoreError,
};
use mongodb::{
    bson::{Document, Timestamp},
    options::ReadConcern,
    Client,
};

// formal: no decision — Return the existing unavailable error for an unreadable commit.
fn unavailable() -> SandboxStoreError {
    SandboxStoreError::Unavailable("channel usage store is unavailable".into())
}

// formal: blocked — Render the exact BSON event selector. | mongodb::bson::Document | rules::channel_usage::channel_commit_read proves the BSON key and exact operation text. | channel_usage_records::channel_commit_selector_and_revision_floor_are_exact
pub fn channel_commit_selector(operation: &str) -> Document {
    let plan = channel_commit_read(operation);
    let mut selector = Document::new();
    selector.insert(plan.key, plan.operation);
    selector
}

impl ChannelUsageRecords<'_> {
    // formal: blocked — Read the captured commit and verify its retained history. | MongoDB ClientSession, snapshot Timestamp and collection reads | channel_commit_read selects the exact key; Layer 2 same_retained_event compares the receipt; retained_revision_covers_commit and same_agent_creation_provenance check the retained summary. | channel_usage_records::channel_commit_selector_and_revision_floor_are_exact
    pub async fn verify_channel_commit(
        &self,
        client: &Client,
        request: &ChannelUsageMutation,
        expected: ChannelUsageEvent,
        at: Timestamp,
        map_error: fn(UsageError) -> SandboxStoreError,
    ) -> Result<ChannelUsageEvent, SandboxStoreError> {
        let mut session = client
            .start_session()
            .snapshot(true)
            .snapshot_time(at)
            .await
            .map_err(|_| unavailable())?;
        let row = self
            .events
            .find_one(channel_commit_selector(&request.operation_id()))
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await
            .map_err(|_| unavailable())?
            .ok_or_else(unavailable)?;
        let actual = request.replay(read_event(&row, self.schema_version, self.decode_event)?)?;
        if !actual.same_retained_event(&expected) {
            return Err(SandboxStoreError::Conflict);
        }
        // A later event can advance the summary while acknowledgements are lost.
        // Validate retained history without replacing the captured request fence.
        let retained = self
            .read_retained_state(&request.creation.agent_id, &mut session, true)
            .await
            .map_err(map_error)?
            .ok_or_else(unavailable)?;
        require_channel_commit_state(&retained.state, &expected.after)?;
        Ok(expected)
    }
}

// formal: core — Compare both canonical creation records and require the retained revision to cover the committed event. | rules::channel_usage::retained_revision_covers_commit
pub fn require_channel_commit_state(
    retained: &AgentChannelUsageState,
    committed: &AgentChannelUsageState,
) -> Result<(), SandboxStoreError> {
    if !same_agent_creation_provenance(&retained.creation, &committed.creation)
        || !retained_revision_covers_commit(retained.revision, committed.revision)
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}
