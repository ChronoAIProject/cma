//! Read binding and conversation records through their retained MongoDB indexes.
use super::binding_driver_error;
use crate::rules::binding_bson_rules::{pending_binding_query, Field, Null, PendingBindingQuery};
use crate::rules::binding_fence_rules::{
    conversation_address, conversation_agent_filter, conversation_page_filter,
    ConversationFilterError, PendingBindingRecords,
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

// formal: no decision — Pass the supplied ID to MongoDB find_one as the fixed primary-key selector.
pub async fn binding_by_id(
    records: &Collection<Document>,
    id: &str,
) -> Result<Option<Document>, SandboxStoreError> {
    records
        .find_one(doc! {"_id": id})
        .await
        .map_err(binding_driver_error)
}

// formal: blocked — Read the exact child key. | MongoDB Collection::find_one and Layer 2 decimal formatting | rules::binding_fence_rules::conversation_address proves all three key inputs. | binding_documents::binding_conversation_document_preserves_exact_partition_identity
pub async fn conversation_by_id(
    conversations: &Collection<Document>,
    binding: &str,
    generation: u64,
    id: &str,
) -> Result<Option<Document>, SandboxStoreError> {
    let (binding, generation, id) = conversation_address(binding, generation, id);
    let key = conversation_storage_key_for(binding, generation, id);
    conversations
        .find_one(doc! {"_id": key})
        .await
        .map_err(binding_driver_error)
}

// formal: blocked — Read the scoped Agent association. | MongoDB Collection::find_one and BSON | rules::binding_fence_rules::conversation_agent_filter proves index refusal precedence and exact scope. | binding_documents::binding_conversation_reads_refuse_invalid_limits_before_generation
pub async fn conversation_for_agent(
    conversations: &Collection<Document>,
    associations_verified: bool,
    binding: &str,
    generation: u64,
    agent: &AgentId,
) -> Result<Option<Document>, SandboxStoreError> {
    let (binding, generation, agent) =
        conversation_agent_filter(associations_verified, binding, generation, agent.as_str())
            .map_err(filter_error)?;
    conversations
        .find_one(doc! {
            "binding_id": binding,
            "generation": generation,
            "record.agent_id": agent,
        })
        .await
        .map_err(binding_driver_error)
}

// formal: blocked — Read the next conversation page. | MongoDB Collection::find and BSON | rules::binding_fence_rules::conversation_page_filter proves the scope, cursor, limit and refusal precedence. | binding_documents::binding_conversation_reads_refuse_invalid_limits_before_generation
pub async fn conversation_page(
    conversations: &Collection<Document>,
    binding: &str,
    generation: u64,
    after: Option<&str>,
    limit: u16,
) -> Result<Cursor<Document>, SandboxStoreError> {
    let page = conversation_page_filter(binding, generation, after, limit).map_err(filter_error)?;
    let mut query = doc! {"binding_id":page.binding, "generation":page.generation};
    if let Some(after) = page.after {
        query.insert("conversation_id", doc! {"$gt":after});
    }
    conversations
        .find(query)
        .sort(doc! {"conversation_id":1})
        .limit(page.limit)
        .await
        .map_err(binding_driver_error)
}

// formal: no decision — Translate each prepared filter refusal to its existing public error.
fn filter_error(error: ConversationFilterError) -> SandboxStoreError {
    match error {
        ConversationFilterError::Index(reason) => SandboxStoreError::Unavailable(reason.into()),
        ConversationFilterError::Limit(reason) => SandboxStoreError::InvalidTransaction(reason),
        ConversationFilterError::Generation => {
            SandboxStoreError::Corrupt("binding version exceeds the BSON integer range".into())
        }
    }
}

impl From<Null> for mongodb::bson::Bson {
    // formal: no decision — Encode the typed null as BSON null.
    fn from(_: Null) -> Self {
        Self::Null
    }
}

/// A pending page derived from the same unpaged predicate used for the discovery probe.
pub struct PendingBindingPage<'a> {
    filter: Document,
    cursor: Option<Field<Field<&'a str>>>,
    sort: Field<i32>,
    limit: i64,
}

impl<'a> PendingBindingPage<'a> {
    // formal: blocked — Encode the plan as BSON. | mongodb::bson::doc! | pending_binding_query selects every predicate field, value, operator, cursor and sort. | binding_documents::pending_binding_pages_preserve_probe_and_find_predicates
    pub fn new(
        records: PendingBindingRecords,
        after: Option<&'a str>,
        limit: u16,
    ) -> Result<Self, SandboxStoreError> {
        let PendingBindingQuery {
            pending,
            recoverable,
            cursor,
            sort,
            limit,
        } = pending_binding_query(records, after, limit)
            .map_err(SandboxStoreError::InvalidTransaction)?;
        let pending = doc! {(pending.0): pending.1};
        let filter = match recoverable {
            Some(failed) => {
                let failure = doc! {
                    (failed.state.0): failed.state.1,
                    (failed.work.0): failed.work.1,
                    (failed.previous.0): failed.previous.1,
                    (failed.existing_agent.0): failed.existing_agent.1,
                    (failed.environment.0): {(failed.environment.1.0): failed.environment.1.1},
                };
                doc! {(failed.disjunction): [pending, failure]}
            }
            None => pending,
        };
        Ok(Self {
            filter,
            cursor,
            sort,
            limit,
        })
    }

    // formal: no decision — Borrow the retained unpaged predicate used by the discovery probe.
    pub fn probe_filter(&self) -> &Document {
        &self.filter
    }

    // formal: blocked — Encode the planned cursor and sort. | MongoDB Document and FindOptions | pending_binding_query selects the strict comparison, sort direction and limit. | binding_documents::pending_binding_pages_preserve_probe_and_find_predicates
    pub fn into_query(self) -> (Document, FindOptions) {
        let mut filter = self.filter;
        if let Some(Field(field, Field(operator, after))) = self.cursor {
            filter.insert(field, doc! {(operator): after});
        }
        let Field(field, direction) = self.sort;
        let options = FindOptions::builder()
            .sort(doc! {(field): direction})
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
