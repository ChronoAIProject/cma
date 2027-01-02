//! Bind Usage's retained readers to the existing Sandbox storage interface.
use super::{
    read_event, read_state, MongoSandboxStore, SandboxStoreError, SandboxUsage, UsageEvent,
};
use cma_usage::usage_snapshot_store::{UsagePage, UsageReadError, UsageReadSource};
use layer2_core::{
    sandbox::store::{Page, PageRequest},
    sandbox_usage_cursor::UsageSnapshot,
    sandbox_usage_service::{SandboxUsageStore, UsageSummary},
    SandboxId, SubjectId,
};
use mongodb::bson::Timestamp;

impl MongoSandboxStore {
    // formal: no decision — Supply the original state and event collections and their unchanged codecs.
    fn allocation_usage_reader(&self) -> UsageReadSource<'_, SandboxStoreError> {
        UsageReadSource {
            states: &self.sandbox_usage,
            events: &self.sandbox_usage_events,
            read_state,
            read_event,
            scalar_schema_filter: super::billing::current_document_schema,
        }
    }
}

#[async_trait::async_trait]
impl SandboxUsageStore for MongoSandboxStore {
    // formal: blocked — Call Usage's proved usage_state_lookup through the original MongoDB store. | usage_snapshot_refuses_a_missing_live_lookahead_row
    async fn usage(&self, id: &SandboxId) -> Result<Option<SandboxUsage>, SandboxStoreError> {
        self.allocation_usage_reader()
            .usage(id.as_str())
            .await
            .map_err(read_error)
    }

    // formal: blocked — Pass the actual owner, page limit and cursor to Usage's usage_page_admitted decision on MongoDB. | usage_snapshot_refuses_a_missing_live_lookahead_row
    async fn usage_page(
        &self,
        owner: Option<&SubjectId>,
        page: &PageRequest,
    ) -> Result<Page<SandboxUsage>, SandboxStoreError> {
        self.allocation_usage_reader()
            .usage_page(
                owner.map(SubjectId::as_str),
                page.limit,
                page.cursor.as_deref(),
            )
            .await
            .map(legacy_page)
            .map_err(read_error)
    }

    // formal: blocked — Forward the actual MongoDB snapshot and page to Usage's usage_custody rule. | usage_snapshot_refuses_a_missing_live_lookahead_row
    async fn usage_snapshot_page(
        &self,
        owner: Option<&SubjectId>,
        page: &PageRequest,
        snapshot: Option<UsageSnapshot>,
    ) -> Result<(Page<SandboxUsage>, UsageSnapshot), SandboxStoreError> {
        let (page, observed) = self
            .allocation_usage_reader()
            .usage_snapshot_page(
                owner.map(SubjectId::as_str),
                page.limit,
                page.cursor.as_deref(),
                snapshot.map(timestamp),
            )
            .await
            .map_err(read_error)?;
        Ok((legacy_page(page), legacy_snapshot(observed)))
    }

    // formal: blocked — Read the original MongoDB summary through Usage's usage_summary_schema and quantity decisions. | usage_summary_refuses_unsupported_rows_in_its_owner_scope
    async fn usage_summary(
        &self,
        owner: Option<&SubjectId>,
        as_of: u64,
    ) -> Result<UsageSummary, SandboxStoreError> {
        self.allocation_usage_reader()
            .usage_summary(owner.map(SubjectId::as_str), as_of)
            .await
            .map_err(read_error)
    }

    // formal: blocked — Read events for the actual Sandbox and checked usage_cursor_revision through MongoDB. | usage_snapshot_refuses_a_missing_live_lookahead_row
    async fn usage_events(
        &self,
        id: &SandboxId,
        page: &PageRequest,
    ) -> Result<Page<UsageEvent>, SandboxStoreError> {
        self.allocation_usage_reader()
            .usage_events(id.as_str(), page.limit, page.cursor.as_deref())
            .await
            .map(legacy_page)
            .map_err(read_error)
    }

    // formal: blocked — Call the original MongoDB event collection with the actual page and Usage's usage_custody requirement. | usage_snapshot_refuses_a_missing_live_lookahead_row
    async fn usage_snapshot_events(
        &self,
        id: &SandboxId,
        page: &PageRequest,
        snapshot: Option<UsageSnapshot>,
    ) -> Result<(Page<UsageEvent>, UsageSnapshot), SandboxStoreError> {
        let (page, observed) = self
            .allocation_usage_reader()
            .usage_snapshot_events(
                id.as_str(),
                page.limit,
                page.cursor.as_deref(),
                snapshot.map(timestamp),
            )
            .await
            .map_err(read_error)?;
        Ok((legacy_page(page), legacy_snapshot(observed)))
    }
}

// formal: no decision — Carry both original fields into the existing return type.
fn legacy_page<T>(page: UsagePage<T>) -> Page<T> {
    Page {
        items: page.items,
        next: page.next,
    }
}

// formal: no decision — Carry both original unsigned timestamp fields into the driver type.
fn timestamp(snapshot: UsageSnapshot) -> Timestamp {
    Timestamp {
        time: snapshot.time,
        increment: snapshot.increment,
    }
}

// formal: no decision — Carry the driver's time and increment back to the existing continuation type.
fn legacy_snapshot(snapshot: Timestamp) -> UsageSnapshot {
    UsageSnapshot {
        time: snapshot.time,
        increment: snapshot.increment,
    }
}

// formal: blocked — Render MongoDB errors and forward the distinct proved usage_snapshot_error and usage_custody refusals to the legacy interface. | usage_reader_preserves_legacy_errors
fn read_error(error: UsageReadError<SandboxStoreError>) -> SandboxStoreError {
    match error {
        UsageReadError::Driver(error) => SandboxStoreError::Unavailable(error.to_string()),
        UsageReadError::Decode(error) => error,
        UsageReadError::Corrupt(message) => SandboxStoreError::Corrupt(message),
        UsageReadError::Unavailable(message) => SandboxStoreError::Unavailable(message.into()),
        UsageReadError::InvalidPage => SandboxStoreError::InvalidPage,
    }
}

#[cfg(test)]
#[path = "reads_fixture.rs"]
mod tests;
