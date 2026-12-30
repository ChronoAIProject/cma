use cma_core_store::command_authorization_audit::{self as audit_store, AuditAppendError};
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::agent_io::{
    AgentCommandAuditStore, CommandAuthorizationAudit, CommandLedgerError,
};
use layer2_core::sandbox::store::{Page, PageRequest};
use mongodb::bson::{doc, Document};
use mongodb::{ClientSession, Collection, IndexModel};

use super::super::sandbox_mongo::{MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};
use super::ApplyError;

pub(in crate::store) fn document(
    audit: &CommandAuthorizationAudit,
) -> Result<Document, CommandLedgerError> {
    audit_store::document(audit, DOCUMENT_SCHEMA_VERSION)
}

pub(super) fn read(value: &Document) -> Result<CommandAuthorizationAudit, CommandLedgerError> {
    audit_store::read(value, DOCUMENT_SCHEMA_VERSION)
}

pub(in crate::store) async fn append(
    store: &MongoSandboxStore,
    audit: &CommandAuthorizationAudit,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    audit_store::append(
        &store.command_authorization_audits,
        audit,
        DOCUMENT_SCHEMA_VERSION,
        session,
    )
    .await
    .map_err(|error| match error {
        AuditAppendError::Invalid(error) => ApplyError::Domain(error),
        AuditAppendError::Driver(error) => ApplyError::Driver(error),
    })
}

pub(in crate::store) async fn ensure_indexes(
    collection: &Collection<Document>,
) -> Result<(), layer2_core::StoreError> {
    crate::store::schema::startup_indexes(
        collection,
        [IndexModel::builder()
            .keys(doc! { "command_id": 1, "_id": 1 })
            .build()],
    )
    .await
    .map(|_| ())
    .map_err(|_| {
        layer2_core::StoreError::Unavailable("create command authorization audit index".into())
    })
}

#[async_trait::async_trait]
impl AgentCommandAuditStore for MongoSandboxStore {
    async fn command_authorization_audits(
        &self,
        command_id: &AgentCommandId,
        page: &PageRequest,
    ) -> Result<Page<CommandAuthorizationAudit>, CommandLedgerError> {
        audit_store::page(
            &self.command_authorization_audits,
            command_id,
            page,
            DOCUMENT_SCHEMA_VERSION,
        )
        .await
    }
}
