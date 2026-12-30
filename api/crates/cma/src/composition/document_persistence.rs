//! Bind the document persistence adapter to the host's transaction authority.
use crate::store::transaction_terminal::GuardedTerminal as _;
pub(crate) use cma_documents::mongo_store::{
    decode_record, deletion, MongoDocumentStore, ReclamationWorker, COLLECTION, QUOTA_COLLECTION,
};
use cma_documents::mongo_store::{quota_cli, CommitOutcome, MongoDocumentHooks, IO};
use layer2_core::SubjectId;
use mongodb::{
    bson::Document, error::Result, options::ClientOptions, Client, ClientSession, Collection,
    Database, IndexModel,
};
use std::sync::Arc;

struct DocumentHooks;

#[async_trait::async_trait]
impl MongoDocumentHooks for DocumentHooks {
    async fn start_transaction(&self, session: &mut ClientSession) -> Result<()> {
        crate::store::start_transaction(session).await
    }

    async fn commit_transaction(&self, session: &mut ClientSession) -> CommitOutcome {
        crate::store::commit_transaction(session).await
    }

    async fn abort_guarded(&self, session: &mut ClientSession) -> Result<()> {
        session.abort_guarded().await
    }

    async fn commit_guarded(&self, session: &mut ClientSession) -> Result<()> {
        session.commit_guarded().await
    }

    async fn open_barrier(&self, session: &mut ClientSession) -> Result<()> {
        crate::store::transaction_barrier::open(session).await
    }

    async fn fence_recipient(
        &self,
        database: &Database,
        recipient: &SubjectId,
        session: &mut ClientSession,
    ) -> Result<bool> {
        crate::store::account_deletions::fence_subject_in_session(database, recipient, session)
            .await
    }

    async fn startup_indexes(
        &self,
        collection: &Collection<Document>,
        indexes: Vec<IndexModel>,
    ) -> Result<()> {
        crate::store::schema::startup_indexes(collection, indexes).await
    }
}

pub(crate) fn document_store(database: Database) -> MongoDocumentStore {
    MongoDocumentStore::new(database, Arc::new(DocumentHooks))
}

pub(crate) async fn quota_command(
    arguments: &[String],
) -> std::result::Result<serde_json::Value, &'static str> {
    quota_cli::command(arguments, quota_database(), Arc::new(DocumentHooks)).await
}

async fn quota_database() -> std::result::Result<Database, &'static str> {
    let name = std::env::var("CHRONO_MONGODB_DATABASE").map_err(|_| "database is required")?;
    cma_documents::rules::quota_cli_database(&name)?;
    let uri = std::env::var("CHRONO_MONGODB_URI").map_err(|_| "database URI is required")?;
    let mode = cma_service_auth::mongodb_authority::MongoAuthorityMode::from_env(
        "CHRONO_MONGODB_AUTHORITY_MODE",
    )?;
    let mut options = ClientOptions::parse(uri)
        .await
        .map_err(|_| "database configuration")?;
    crate::store::transaction_barrier::bind(&mut options, &name);
    options.server_selection_timeout = Some(IO);
    options.connect_timeout = Some(IO);
    let database = Client::with_options(options)
        .map_err(|_| "database configuration")?
        .database(&name);
    crate::store::isolation::verify_with_authority(&database, mode)
        .await
        .map_err(|_| "Agent Manager authority required")?;
    Ok(database)
}
