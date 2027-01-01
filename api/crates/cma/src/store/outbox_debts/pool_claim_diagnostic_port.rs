//! Bind the pool claim diagnostic to the original Mongo collections and cursors.

use cma_sandbox_ops::{
    outbox_pool_claim_diagnostic::{
        pending_claim_diagnostics, PoolClaimDiagnosticPort, PoolClaimDiagnosticQuery,
    },
    outbox_stored_fields::StoredFieldError,
};
use futures_util::TryStreamExt as _;
use mongodb::{bson::Document, Cursor};

use super::{fields, OutboxDebtStore, WriterError};

pub(crate) use cma_sandbox_ops::outbox_pool_claim_diagnostic::PoolClaimDiagnostic;

impl OutboxDebtStore {
    // formal: no decision — Pass the original store and requested pool to Sandbox Ops.
    pub(crate) async fn pending_claim_diagnostics(
        &self,
        pool_id: &str,
    ) -> Result<Vec<PoolClaimDiagnostic>, WriterError> {
        pending_claim_diagnostics(self, pool_id).await
    }
}

#[async_trait::async_trait]
impl PoolClaimDiagnosticPort for OutboxDebtStore {
    type Cursor = Cursor<Document>;
    type Error = WriterError;

    // formal: no decision — Preserve the existing outbox codec error mapping.
    fn stored_field_error(&self, error: StoredFieldError) -> Self::Error {
        fields::writer_error(error)
    }

    // formal: no decision — Execute the exact lease query against the original indexed collection.
    async fn leases(&self, query: PoolClaimDiagnosticQuery) -> Result<Self::Cursor, Self::Error> {
        Ok(self
            .pool_claim_leases
            .find(query.filter)
            .sort(mongodb::bson::doc! {"_id": 1})
            .projection(query.projection)
            .limit(query.limit)
            .max_time(query.max_time)
            .await?)
    }

    // formal: no decision — Execute the exact guard query against the original outbox collection.
    async fn guards(&self, query: PoolClaimDiagnosticQuery) -> Result<Self::Cursor, Self::Error> {
        Ok(self
            .rows
            .find(query.filter)
            .projection(query.projection)
            .limit(query.limit)
            .max_time(query.max_time)
            .await?)
    }

    // formal: no decision — Read the actual next Mongo cursor result with its original error.
    async fn next(&self, cursor: &mut Self::Cursor) -> Result<Option<Document>, Self::Error> {
        Ok(cursor.try_next().await?)
    }
}
