//! Read binding and conversation records through their retained MongoDB indexes.
use super::{binding_driver_error, require_unique_index};
use crate::{
    binding_documents::integer,
    rules::binding_fence_rules::{
        binding_page_limit, pending_binding_page_inputs, PendingBindingFilter,
        PendingBindingRecords,
    },
};
use layer2_core::{
    sandbox::{binding::store::conversation_storage_key_for, store::SandboxStoreError},
    AgentId,
};
use mongodb::{
    bson::{doc, Document},
    options::FindOptions,
    Collection, Cursor,
};

// Proof open — Bind the supplied record ID to the exact MongoDB primary-key read.
pub async fn binding_by_id(
    records: &Collection<Document>,
    id: &str,
) -> Result<Option<Document>, SandboxStoreError> {
    records
        .find_one(doc! {"_id": id})
        .await
        .map_err(binding_driver_error)
}

// Proof open — Bind the supplied identity and generation to the composite conversation key.
pub async fn conversation_by_id(
    conversations: &Collection<Document>,
    binding: &str,
    generation: u64,
    id: &str,
) -> Result<Option<Document>, SandboxStoreError> {
    let key = conversation_storage_key_for(binding, generation, id);
    conversations
        .find_one(doc! {"_id": key})
        .await
        .map_err(binding_driver_error)
}

// Proof open — Bind index verification and BSON generation conversion ahead of the scoped Agent lookup.
pub async fn conversation_for_agent(
    conversations: &Collection<Document>,
    associations_verified: bool,
    binding: &str,
    generation: u64,
    agent: &AgentId,
) -> Result<Option<Document>, SandboxStoreError> {
    require_unique_index(associations_verified)?;
    conversations
        .find_one(doc! {
            "binding_id": binding,
            "generation": integer(generation)?,
            "record.agent_id": agent.as_str(),
        })
        .await
        .map_err(binding_driver_error)
}

// Proof open — Bind the MongoDB query, exclusive cursor and order to the exact page inputs.
pub async fn conversation_page(
    conversations: &Collection<Document>,
    binding: &str,
    generation: u64,
    after: Option<&str>,
    limit: u16,
) -> Result<Cursor<Document>, SandboxStoreError> {
    let limit = binding_page_limit(limit).map_err(SandboxStoreError::InvalidTransaction)?;
    let mut query = doc! {"binding_id":binding, "generation":integer(generation)?};
    if let Some(after) = after {
        query.insert("conversation_id", doc! {"$gt":after});
    }
    conversations
        .find(query)
        .sort(doc! {"conversation_id":1})
        .limit(limit)
        .await
        .map_err(binding_driver_error)
}

/// A pending page derived from the same unpaged predicate used for the discovery probe.
pub struct PendingBindingPage<'a> {
    filter: Document,
    after: Option<&'a str>,
    limit: i64,
}

impl<'a> PendingBindingPage<'a> {
    // formal: blocked — Encode the selected pending predicate after validating the page. | mongodb::bson::doc! | rules::binding_fence_rules::pending_binding_page_inputs proves when to include recoverable failures and preserves the cursor and checked limit. | binding_documents::pending_binding_pages_preserve_probe_and_find_predicates
    pub fn new(
        records: PendingBindingRecords,
        after: Option<&'a str>,
        limit: u16,
    ) -> Result<Self, SandboxStoreError> {
        let (filter, after, limit) = pending_binding_page_inputs(records, after, limit)
            .map_err(SandboxStoreError::InvalidTransaction)?;
        let filter = match filter {
            PendingBindingFilter::PendingOrRecoverable => doc! {"$or": [
                {"pending": true},
                {"record.state.status": "failed", "record.work": "idle",
                 "record.previous": null, "record.existing_agent": null,
                 "record.profile.environment": {"$ne": null}},
            ]},
            PendingBindingFilter::PendingOnly => doc! {"pending": true},
        };
        Ok(Self {
            filter,
            after,
            limit,
        })
    }

    // formal: no decision — Borrow the retained unpaged predicate used by the discovery probe.
    pub fn probe_filter(&self) -> &Document {
        &self.filter
    }

    // formal: blocked — Encode the optional exclusive cursor and ascending order. | mongodb::bson::Document::insert and FindOptions | rules::binding_fence_rules::pending_binding_page_inputs proves the cursor and exact checked limit. This projects the cursor into the fixed BSON predicate and sends the checked limit unchanged. | binding_documents::pending_binding_pages_preserve_probe_and_find_predicates
    pub fn into_query(self) -> (Document, FindOptions) {
        let mut filter = self.filter;
        if let Some(after) = self.after {
            filter.insert("_id", doc! {"$gt": after});
        }
        let options = FindOptions::builder()
            .sort(doc! {"_id": 1})
            .limit(self.limit)
            .build();
        (filter, options)
    }

    // formal: no decision — Execute the prepared find and forward the binding driver error.
    pub async fn read(
        self,
        collection: &Collection<Document>,
    ) -> Result<Cursor<Document>, SandboxStoreError> {
        let (filter, options) = self.into_query();
        collection
            .find(filter)
            .with_options(options)
            .await
            .map_err(binding_driver_error)
    }
}
