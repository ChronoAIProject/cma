//! Opened feedback store and raw rows for the retained MongoDB fixtures.
use std::{
    ops::{Deref, DerefMut},
    sync::Arc,
};

use cma_core_store::message_feedback::{self as core, COLLECTION};
use layer2_core::sandbox::message_feedback::{
    FeedbackDetails, FeedbackReasonError, FeedbackReasonRequest, MessageFeedback,
    MessageFeedbackStore, MessageVote,
};
use layer2_core::{sandbox::AgentReadError, AgentId, StoreError, SubjectId};
use mongodb::{
    bson::{doc, Document},
    Database,
};
use serde::Deserialize;

use super::durability::majority_collection;

struct MongoMessageFeedbackStore {
    store: core::MongoMessageFeedbackStore,
    records: mongodb::Collection<Document>,
}

impl MongoMessageFeedbackStore {
    async fn open(database: &Database) -> Result<Self, StoreError> {
        super::mongo::schema_inventory::prepare_message_feedback(database).await?;
        Ok(Self {
            store: core::MongoMessageFeedbackStore::handles(database),
            records: majority_collection(database, COLLECTION),
        })
    }
}

impl Deref for MongoMessageFeedbackStore {
    type Target = core::MongoMessageFeedbackStore;

    fn deref(&self) -> &Self::Target {
        &self.store
    }
}

impl DerefMut for MongoMessageFeedbackStore {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.store
    }
}

fn identity(
    owner: &SubjectId,
    agent: &AgentId,
    sequence: u64,
) -> Result<String, layer2_core::profiles::ProfileError> {
    layer2_core::profiles::content_digest(&(owner, agent, sequence))
}

#[path = "message_feedback_tests.rs"]
mod tests;
