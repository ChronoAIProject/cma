//! Persist immutable Agent Channel usage records through a caller-owned session.
use crate::rules::{
    audit::{field_matches, replay_fields_match},
    channel_usage::{
        binding_index_matches, channel_index_fields_match, event_index, history_query,
        retained_usage_pair, retained_usage_read, state_index, EventBinding, HistoryQuery,
    },
};
use cma_kit_mongo::record_bson;

mod reconciliation;
pub use reconciliation::{channel_commit_selector, require_channel_commit_state};
use layer2_core::{
    sandbox::{
        channel_usage::{ChannelUsageChange, ChannelUsageEvent, StoredAgentChannelUsage},
        store::{
            channel_usage_cursor, channel_usage_page, AgentChannelUsageSnapshot, Page, PageRequest,
            SandboxStoreError,
        },
    },
    AgentId,
};
use mongodb::{
    bson::{doc, Bson, Document},
    options::{IndexOptions, ReadConcern},
    ClientSession, Collection, IndexModel,
};

#[derive(Debug)]
pub enum UsageError {
    Driver(mongodb::error::Error),
    Domain(SandboxStoreError),
}

impl From<mongodb::error::Error> for UsageError {
    // formal: no decision — Carry the driver error into the session result.
    fn from(value: mongodb::error::Error) -> Self {
        Self::Driver(value)
    }
}

impl From<SandboxStoreError> for UsageError {
    // formal: no decision — Carry the domain error into the session result.
    fn from(value: SandboxStoreError) -> Self {
        Self::Domain(value)
    }
}

// formal: no decision — Carry the retained record corruption reason.
fn corrupt_reason(reason: &str) -> SandboxStoreError {
    SandboxStoreError::Corrupt(reason.into())
}

// formal: no decision — Construct the retained record corruption with its existing message.
fn corrupt() -> SandboxStoreError {
    corrupt_reason("channel usage document or index is inconsistent")
}

// formal: blocked — Encode a validated event and its index. | MongoDB BSON and the Layer 2 Serde aggregate | rules::channel_usage::event_index proves the complete indexed identity, signed revision and introduced-binding selection. | channel_usage_records::channel_usage_event_index_requires_exact_typed_fields
pub fn event_document(
    event: &ChannelUsageEvent,
    schema_version: i64,
) -> Result<Document, SandboxStoreError> {
    event.validate()?;
    let binding = match &event.change {
        ChannelUsageChange::Attach { binding } => EventBinding::Attach(&binding.binding_id),
        ChannelUsageChange::Replace { binding, .. } => EventBinding::Replace(&binding.binding_id),
        ChannelUsageChange::Use { .. } => EventBinding::Use,
        ChannelUsageChange::Detach { .. } => EventBinding::Detach,
    };
    let index = event_index(
        &event.operation_id,
        event.after.creation.agent_id.as_str(),
        schema_version,
        event.after.revision,
        binding,
    )
    .ok_or_else(corrupt)?;
    let mut document = doc! {
        "_id":index.id, "document_schema_version":index.schema,
        "agent_id":index.agent, "revision":index.revision,
        "digest":event.digest(), "record":record_bson(event).map_err(|_| corrupt())?,
    };
    if let Some(binding) = index.introduced_binding {
        document.insert("binding_id", binding);
    }
    Ok(document)
}

// formal: blocked — Decode the retained event and compare its index. | mongodb::bson::Document and Serde decoding | rules::channel_usage::channel_index_fields_match and binding_index_matches and rules::audit::replay_fields_match prove the typed fields, optional binding and ordered text comparison. | channel_usage_records::channel_usage_event_index_requires_exact_typed_fields
pub fn read_event(
    document: &Document,
    schema_version: i64,
    decode: fn(&Document) -> Result<ChannelUsageEvent, String>,
) -> Result<ChannelUsageEvent, SandboxStoreError> {
    let event: ChannelUsageEvent = decode(document).map_err(|_| corrupt())?;
    let expected = event_document(&event, schema_version)?;
    let observed = event_index_text(document);
    let retained = event_index_text(&expected);
    if !channel_index_fields_match(
        document.get_i64("document_schema_version").ok(),
        schema_version,
        document.get_i64("revision").ok(),
        expected.get_i64("revision").map_err(|_| corrupt())?,
        None,
        None,
    ) || !replay_fields_match(&observed, &retained)
        || !binding_index_matches(
            document.get("binding_id").map(Bson::as_str),
            expected.get_str("binding_id").ok(),
        )
    {
        return Err(corrupt());
    }
    Ok(event)
}

// formal: no decision — Project event index text in the fixed order used for comparison.
fn event_index_text(row: &Document) -> [Option<&str>; 3] {
    [
        row.get_str("_id").ok(),
        row.get_str("agent_id").ok(),
        row.get_str("digest").ok(),
    ]
}

// formal: blocked — Validate and encode the retained state. | mongodb::bson::doc! and the Layer 2 Serde aggregate | rules::channel_usage::state_index proves the Agent identity, schema, positive revision and active tag. | channel_usage_records::channel_usage_state_requires_a_positive_bson_long
pub fn state_document(
    stored: &StoredAgentChannelUsage,
    schema_version: i64,
) -> Result<Document, SandboxStoreError> {
    stored.state.validate()?;
    let index = state_index(
        stored.state.creation.agent_id.as_str(),
        schema_version,
        stored.state.revision,
        !stored.state.active_bindings.is_empty(),
    )
    .ok_or_else(corrupt)?;
    Ok(doc! {
        "_id":index.agent, "document_schema_version":index.schema,
        "revision":index.revision, "active":index.active,
        "record":record_bson(stored).map_err(|_| corrupt())?,
    })
}

// formal: blocked — Decode the retained state and compare its index. | mongodb::bson::Document and Serde decoding | rules::channel_usage::state_index and channel_index_fields_match and rules::audit::field_matches prove the valid revision and exact index comparison. | channel_usage_records::channel_usage_state_requires_a_positive_bson_long
pub fn read_state(
    document: &Document,
    schema_version: i64,
    decode: fn(&Document) -> Result<StoredAgentChannelUsage, String>,
) -> Result<StoredAgentChannelUsage, SandboxStoreError> {
    let stored = decode(document).map_err(|_| corrupt())?;
    let expected = state_document(&stored, schema_version)?;
    if !channel_index_fields_match(
        document.get_i64("document_schema_version").ok(),
        schema_version,
        document.get_i64("revision").ok(),
        expected.get_i64("revision").map_err(|_| corrupt())?,
        document.get_bool("active").ok(),
        expected.get_bool("active").ok(),
    ) || !field_matches(document.get_str("_id").ok(), expected.get_str("_id").ok())
    {
        return Err(corrupt());
    }
    Ok(stored)
}

/// Validate the state and latest event read together for the requested Agent.
// formal: blocked — Compare the retained state with its latest event and requested identity. | Layer 2 ChannelUsageEvent contains Serde records and validates its content digest | rules::channel_usage::retained_usage_pair proves the paired, empty and partial cases. rules::audit::field_matches checks the exact Agent identity after the Layer 2 retained event validator. | channel_usage_records::channel_usage_readback_requires_both_records_and_the_requested_agent
pub fn retained_usage_state(
    stored: Option<StoredAgentChannelUsage>,
    latest: Option<ChannelUsageEvent>,
    id: &AgentId,
) -> Result<Option<StoredAgentChannelUsage>, SandboxStoreError> {
    match retained_usage_pair(stored, latest).map_err(corrupt_reason)? {
        Some((stored, latest)) => {
            stored.validate_latest(&latest)?;
            if !field_matches(
                Some(stored.state.creation.agent_id.as_str()),
                Some(id.as_str()),
            ) {
                return Err(corrupt());
            }
            Ok(Some(stored))
        }
        None => Ok(None),
    }
}

/// Agent Channel history and state collections from the application's MongoDB client.
pub struct ChannelUsageRecords<'a> {
    states: &'a Collection<Document>,
    events: &'a Collection<Document>,
    schema_version: i64,
    decode_state: fn(&Document) -> Result<StoredAgentChannelUsage, String>,
    decode_event: fn(&Document) -> Result<ChannelUsageEvent, String>,
}

impl<'a> ChannelUsageRecords<'a> {
    // formal: no decision — Retain the collection and schema handles from the application.
    pub fn new(
        states: &'a Collection<Document>,
        events: &'a Collection<Document>,
        schema_version: i64,
        decode_state: fn(&Document) -> Result<StoredAgentChannelUsage, String>,
        decode_event: fn(&Document) -> Result<ChannelUsageEvent, String>,
    ) -> Self {
        Self {
            states,
            events,
            schema_version,
            decode_state,
            decode_event,
        }
    }

    /// History belongs to its original Agent incarnation, even after removal.
    /// Reading it supplies no current resource access or dispatch authority.
    // formal: blocked — Read the state and latest event together. | mongodb::Collection, ClientSession and ReadConcern | rules::channel_usage::{retained_usage_read, retained_usage_pair} prove the shared Agent, snapshot policy, descending revision and required row pairing. rules::audit::field_matches checks the requested Agent identity. | channel_usage_records::channel_usage_readback_requires_both_records_and_the_requested_agent
    pub async fn read_retained_state(
        &self,
        id: &AgentId,
        session: &mut ClientSession,
        snapshot: bool,
    ) -> Result<Option<StoredAgentChannelUsage>, UsageError> {
        // Snapshot sessions add atClusterTime without overriding an inherited
        // majority level in the driver. Each read must select snapshot explicitly;
        // transaction callers leave their concern to start_transaction instead.
        let plan = retained_usage_read(id.as_str(), snapshot);
        let query = self.states.find_one(doc! {"_id":plan.agent});
        let query = if plan.snapshot {
            query.read_concern(ReadConcern::snapshot())
        } else {
            query
        };
        let stored = query
            .session(&mut *session)
            .await?
            .as_ref()
            .map(|row| read_state(row, self.schema_version, self.decode_state))
            .transpose()?;
        let query = self
            .events
            .find_one(doc! {"agent_id":plan.agent})
            .sort(doc! {"revision":plan.newest_first});
        let query = if plan.snapshot {
            query.read_concern(ReadConcern::snapshot())
        } else {
            query
        };
        let latest = query
            .session(session)
            .await?
            .as_ref()
            .map(|row| read_event(row, self.schema_version, self.decode_event))
            .transpose()?;
        Ok(retained_usage_state(stored, latest, id)?)
    }

    // formal: blocked — Read the page and its optional predecessor on the caller’s session. | mongodb::Collection, ClientSession and Cursor | rules::channel_usage::history_query proves the selected Agent, cursor, predecessor, ascending order and exact one-row lookahead. | channel_usage_records::channel_usage_history_page_pins_predecessor_and_lookahead
    pub async fn read_history(
        &self,
        snapshot: &AgentChannelUsageSnapshot,
        page: &PageRequest,
        session: &mut ClientSession,
    ) -> Result<Page<ChannelUsageEvent>, UsageError> {
        let query = usage_history_query(&snapshot.state.creation.agent_id, page)?;
        let (preceding, filter, limit) = render_history_documents(query);
        let preceding = match preceding {
            None => None,
            Some(filter) => self
                .events
                .find_one(filter)
                .session(&mut *session)
                .await?
                .as_ref()
                .map(|row| read_event(row, self.schema_version, self.decode_event))
                .transpose()?,
        };
        let mut rows = self
            .events
            .find(filter)
            .sort(doc! {"revision":query.oldest_first})
            .limit(limit)
            .session(&mut *session)
            .await?;
        let mut events = Vec::new();
        while rows.advance(&mut *session).await? {
            events.push(read_event(
                &rows.deserialize_current()?,
                self.schema_version,
                self.decode_event,
            )?);
        }
        Ok(channel_usage_page(
            snapshot,
            page,
            preceding.as_ref(),
            events,
        )?)
    }
}

/// Build the exact predecessor and ascending page filters used by Channel history.
// formal: blocked — Render the exclusive revision filter and optional predecessor to BSON. | mongodb::bson::doc! | Layer 2 channel_history_cursor proves the exact optional revision and page bound; rules::channel_usage::history_query proves the scope, exclusive revisions, predecessor and lookahead. | channel_usage_records::channel_usage_history_page_pins_predecessor_and_lookahead
pub fn history_documents(
    id: &AgentId,
    page: &PageRequest,
) -> Result<(Option<Document>, Document, i64), SandboxStoreError> {
    usage_history_query(id, page).map(render_history_documents)
}

// formal: core — Decode the unchanged page with Layer 2's proved channel_history_cursor, then use its revision with the submitted Agent and limit. Map a refused query to InvalidPage. | rules::channel_usage::history_query
fn usage_history_query<'a>(
    id: &'a AgentId,
    page: &PageRequest,
) -> Result<HistoryQuery<'a>, SandboxStoreError> {
    let cursor = channel_usage_cursor(page)?;
    history_query(id.as_str(), cursor, page.limit).ok_or(SandboxStoreError::InvalidPage)
}

// formal: blocked — Render the prepared selector plan. | mongodb::bson::doc! | rules::channel_usage::history_query proves when a predecessor filter exists and its exact revision. | channel_usage_records::channel_usage_history_page_pins_predecessor_and_lookahead
fn render_history_documents(query: HistoryQuery<'_>) -> (Option<Document>, Document, i64) {
    (
        query
            .predecessor
            .map(|revision| doc! {"agent_id":query.agent,"revision":revision}),
        doc! {"agent_id":query.agent,"revision":{"$gt":query.after}},
        query.limit,
    )
}

// formal: no decision — Supply the three fixed Channel history index definitions to startup.
pub fn event_indexes() -> [IndexModel; 3] {
    [
        // Historical-only DrainOriginal use has no synthetic Attach event.
        // This index resolves its exact reference for a later explicit reset.
        IndexModel::builder()
            .keys(doc! {"record.predecessor.binding_id":1})
            .build(),
        IndexModel::builder()
            .keys(doc! {"agent_id":1,"revision":1})
            .options(IndexOptions::builder().unique(true).build())
            .build(),
        IndexModel::builder()
            .keys(doc! {"binding_id":1})
            .options(
                IndexOptions::builder()
                    .unique(true)
                    .partial_filter_expression(doc! {"binding_id":{"$type":"string"}})
                    .build(),
            )
            .build(),
    ]
}
